package io.github.bensalk.cipherdesk

import android.content.Context
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.security.keystore.UserNotAuthenticatedException
import android.util.Base64
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricManager.Authenticators
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import java.security.KeyStore
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Saved passwords on Android (S4, S5, S11).
 *
 * - Each password is encrypted with AES-256-GCM using a key that lives in the
 *   Android Keystore (hardware-backed where available) and never leaves it.
 * - The key can only be used for a limited time after the user confirms with
 *   fingerprint, face or the device screen lock (S5): 30 seconds, or longer if
 *   the user chose that in Settings ([setAskAgain]). Android itself enforces
 *   it, and a restart of the device always ends it.
 * - Ciphertext is kept in private app storage, which is excluded from backup
 *   and device transfer (S11). Without a screen lock no key can be created and
 *   nothing is saved (I8).
 * - If new biometrics are enrolled, Android invalidates the key; all saved
 *   passwords are then deleted and must be typed again.
 */
class PasswordVault(private val activity: FragmentActivity) {
    companion object {
        private const val KEYSTORE = "AndroidKeyStore"
        private const val KEY_ALIAS = "rdpv_vault_v1"
        private const val PREFS = "rdpv_vault"
        private const val ASK_AGAIN = "ask-again-seconds"
        private const val AUTH_SECONDS = 30

        /** After how many seconds a saved password may ask again. */
        private val CHOICES = listOf(AUTH_SECONDS, 15 * 60, 60 * 60, 8 * 60 * 60)
        private const val GCM_TAG_BITS = 128
        private val ID_PATTERN = Regex("^[A-Za-z0-9_-]{1,64}$")
    }

    /** Result codes shared with Dart (see lib/platform/password_vault.dart). */
    object Code {
        const val OK = "ok"
        const val NOT_FOUND = "notFound"
        const val UNAVAILABLE = "unavailable"
        const val LOCKED = "locked"
        const val INVALID_ID = "invalidId"
    }

    private val prefs = activity.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    private fun entryName(id: String) = "connection-$id"

    /** How long a confirmation lasts now. */
    fun askAgain(): Int = prefs.getInt(ASK_AGAIN, AUTH_SECONDS).takeIf { it in CHOICES } ?: AUTH_SECONDS

    /** Whether this device can confirm with a fingerprint or a secure face unlock. */
    fun hasBiometrics(): Boolean =
        BiometricManager.from(activity).canAuthenticate(Authenticators.BIOMETRIC_STRONG) ==
            BiometricManager.BIOMETRIC_SUCCESS

    /**
     * Changes how long a confirmation lasts. That is part of the key, so the
     * saved passwords move to a new key; the user confirms that first.
     */
    fun setAskAgain(seconds: Int, done: (String) -> Unit) {
        if (seconds !in CHOICES) return done(Code.UNAVAILABLE)
        if (seconds == askAgain()) return done(Code.OK)
        val saved = prefs.all.keys.filter { it.startsWith("connection-") }
        if (saved.isEmpty()) {
            prefs.edit().putInt(ASK_AGAIN, seconds).commit()
            return done(Code.OK)
        }
        val before = askAgain()
        withAuthenticatedKey("Change when to ask", done) { key ->
            val newKey = getOrCreateKey(seconds) ?: return@withAuthenticatedKey Code.UNAVAILABLE
            val edit = prefs.edit().putInt(ASK_AGAIN, seconds)
            for (name in saved) {
                val password = try {
                    prefs.getString(name, null)?.let { decrypt(key, it) }
                } catch (e: AEADBadTagException) {
                    null // Damaged: it could not be used any more either.
                }
                if (password == null) edit.remove(name) else edit.putString(name, encrypt(newKey, password))
            }
            // All or nothing: the old key goes only when everything is saved.
            if (!edit.commit()) return@withAuthenticatedKey Code.UNAVAILABLE
            deleteKey(before)
            Code.OK
        }
    }

    private fun encrypt(key: SecretKey, password: String): String {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key)
        val ct = cipher.doFinal(password.toByteArray(Charsets.UTF_8))
        return Base64.encodeToString(cipher.iv + ct, Base64.NO_WRAP)
    }

    /** Null: not something this vault saved. */
    private fun decrypt(key: SecretKey, stored: String): String? {
        val blob = Base64.decode(stored, Base64.NO_WRAP)
        if (blob.size <= 12) return null
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(GCM_TAG_BITS, blob, 0, 12))
        return String(cipher.doFinal(blob, 12, blob.size - 12), Charsets.UTF_8)
    }

    fun exists(id: String): String {
        if (!ID_PATTERN.matches(id)) return Code.INVALID_ID
        return if (prefs.contains(entryName(id))) Code.OK else Code.NOT_FOUND
    }

    fun delete(id: String): String {
        if (!ID_PATTERN.matches(id)) return Code.INVALID_ID
        prefs.edit().remove(entryName(id)).commit()
        return Code.OK
    }

    /** Encrypts and saves; asks the user to confirm if needed. */
    fun save(id: String, password: String, done: (String) -> Unit) {
        if (!ID_PATTERN.matches(id)) return done(Code.INVALID_ID)
        if (password.isEmpty()) return done(Code.NOT_FOUND)
        withAuthenticatedKey("Save password", done) { key ->
            prefs.edit().putString(entryName(id), encrypt(key, password)).commit()
            Code.OK
        }
    }

    /** Asks the user to confirm, then decrypts. Calls back with (code, password?). */
    fun load(id: String, done: (String, String?) -> Unit) {
        if (!ID_PATTERN.matches(id)) return done(Code.INVALID_ID, null)
        val stored = prefs.getString(entryName(id), null) ?: return done(Code.NOT_FOUND, null)
        var result: String? = null
        withAuthenticatedKey("Use saved password", { code -> done(code, result) }) { key ->
            result = decrypt(key, stored)
            if (result == null) Code.NOT_FOUND else Code.OK
        }
    }

    /**
     * Runs [op] with the vault key. If the user has not confirmed recently,
     * shows the system prompt first and retries once.
     */
    private fun withAuthenticatedKey(title: String, done: (String) -> Unit, op: (SecretKey) -> String) {
        val key = try {
            getOrCreateKey(askAgain())
        } catch (e: Exception) {
            // Typically: no secure screen lock set up on this device.
            return done(Code.UNAVAILABLE)
        } ?: return done(Code.UNAVAILABLE)

        fun attempt(): String? = try {
            op(key)
        } catch (e: UserNotAuthenticatedException) {
            null
        } catch (e: KeyPermanentlyInvalidatedException) {
            resetAll()
            Code.UNAVAILABLE
        } catch (e: Exception) {
            Code.UNAVAILABLE
        }

        val first = attempt()
        if (first != null) return done(first)
        prompt(title) { confirmed ->
            if (!confirmed) done(Code.LOCKED) else done(attempt() ?: Code.LOCKED)
        }
    }

    private fun prompt(title: String, result: (Boolean) -> Unit) {
        val allowed = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            Authenticators.BIOMETRIC_STRONG or Authenticators.DEVICE_CREDENTIAL
        } else {
            // Android 10: strong biometrics cannot be combined with the screen lock.
            Authenticators.BIOMETRIC_WEAK or Authenticators.DEVICE_CREDENTIAL
        }
        val info = BiometricPrompt.PromptInfo.Builder()
            .setTitle(title)
            .setSubtitle("Confirm it's you")
            .setAllowedAuthenticators(allowed)
            .build()
        val callback = object : BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationSucceeded(r: BiometricPrompt.AuthenticationResult) = result(true)
            override fun onAuthenticationError(code: Int, msg: CharSequence) = result(false)
        }
        BiometricPrompt(activity, ContextCompat.getMainExecutor(activity), callback).authenticate(info)
    }

    /** Each choice has its own key; the first one is that of older versions. */
    private fun keyName(seconds: Int) = if (seconds == AUTH_SECONDS) KEY_ALIAS else "${KEY_ALIAS}_$seconds"

    private fun getOrCreateKey(seconds: Int): SecretKey? {
        val ks = KeyStore.getInstance(KEYSTORE).apply { load(null) }
        (ks.getKey(keyName(seconds), null) as? SecretKey)?.let { return it }
        val builder = KeyGenParameterSpec.Builder(
            keyName(seconds),
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setUserAuthenticationRequired(true)
            .setInvalidatedByBiometricEnrollment(true)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            builder.setUserAuthenticationParameters(
                seconds,
                KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL,
            )
        } else {
            @Suppress("DEPRECATION")
            builder.setUserAuthenticationValidityDurationSeconds(seconds)
        }
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE)
        gen.init(builder.build())
        return gen.generateKey()
    }

    /** The key was invalidated: delete it and every password encrypted with it. */
    private fun resetAll() {
        CHOICES.forEach(::deleteKey)
        val askAgain = askAgain()
        prefs.edit().clear().putInt(ASK_AGAIN, askAgain).commit()
    }

    private fun deleteKey(seconds: Int) {
        try {
            KeyStore.getInstance(KEYSTORE).apply { load(null) }.deleteEntry(keyName(seconds))
        } catch (_: Exception) {
        }
    }
}
