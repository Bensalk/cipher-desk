package io.github.bensalk.cipherdesk

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ContentValues
import android.content.Intent
import android.net.Uri
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import android.webkit.MimeTypeMap
import java.io.File
import java.io.IOException
import java.util.concurrent.Executors

/**
 * Files copied from the remote computer. They arrive in the app's private
 * folder, which nobody can open on the device; a finished one moves on to
 * "Download/Cipher Desk". Needs no permission: an app may always add files
 * of its own there. Android itself never overwrites one with the same name
 * ("report (1).pdf").
 */
class ReceivedFiles(private val activity: Activity) {
    /** One file at a time, away from the screen's thread. */
    private val worker = Executors.newSingleThreadExecutor()
    private val main = Handler(Looper.getMainLooper())

    fun close() = worker.shutdown()

    /** Answers with the file's new address, name and type; null: it stays where it is. */
    fun save(path: String, answer: (Map<String, String>?) -> Unit) {
        worker.execute {
            val saved = try {
                move(File(path))
            } catch (e: IOException) {
                null
            } catch (e: SecurityException) {
                null
            } catch (e: IllegalStateException) {
                null
            } catch (e: IllegalArgumentException) {
                null
            }
            main.post { answer(saved) }
        }
    }

    private fun move(file: File): Map<String, String>? {
        // Only what arrived from the remote computer, never the app's other files.
        val received = File(activity.filesDir, "Received").canonicalFile
        val source = file.canonicalFile
        if (!source.startsWith(received) || !source.isFile) return null
        // (Read now: the next copy from the remote computer empties the folder.)
        val size = source.length()
        val folder = source.parentFile?.relativeTo(received)?.path.orEmpty()
        val type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(source.extension.lowercase())
            ?: "application/octet-stream"
        val resolver = activity.contentResolver
        val values = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, source.name)
            put(MediaStore.MediaColumns.MIME_TYPE, type)
            put(
                MediaStore.MediaColumns.RELATIVE_PATH,
                listOf(Environment.DIRECTORY_DOWNLOADS, "Cipher Desk", folder)
                    .filter { it.isNotEmpty() }.joinToString("/"),
            )
            // Other apps see it only when it is complete.
            put(MediaStore.MediaColumns.IS_PENDING, 1)
        }
        val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values) ?: return null
        var done = false
        try {
            val copied = resolver.openOutputStream(uri)?.use { out ->
                source.inputStream().use { it.copyTo(out, 1 shl 20) }
            }
            if (copied == size) {
                val ready = ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }
                done = resolver.update(uri, ready, null, null) == 1
            }
        } finally {
            if (!done) resolver.delete(uri, null, null)
        }
        if (!done) return null
        source.delete()
        val name = resolver.query(uri, arrayOf(MediaStore.MediaColumns.DISPLAY_NAME), null, null, null)
            ?.use { if (it.moveToFirst()) it.getString(0) else null }
        return mapOf("uri" to uri.toString(), "name" to (name ?: source.name), "type" to type)
    }

    /** Opens a saved file with the app the person chooses; false: no app can, or it is gone. */
    fun open(uri: String, type: String): Boolean {
        val address = ours(uri)?.takeIf(::exists) ?: return false
        return start(
            Intent(Intent.ACTION_VIEW).setDataAndType(address, type)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION),
        )
    }

    /** Android's share sheet for saved files. */
    fun share(uris: List<String>, types: List<String>): Boolean {
        val addresses = uris.mapNotNull(::ours).filter(::exists)
        if (addresses.isEmpty() || addresses.size != uris.size) return false
        val send = if (addresses.size == 1) {
            Intent(Intent.ACTION_SEND).putExtra(Intent.EXTRA_STREAM, addresses.first())
        } else {
            Intent(Intent.ACTION_SEND_MULTIPLE)
                .putParcelableArrayListExtra(Intent.EXTRA_STREAM, ArrayList(addresses))
        }
        send.type = types.distinct().singleOrNull() ?: "*/*"
        send.clipData = ClipData.newRawUri(null, addresses.first()).apply {
            addresses.drop(1).forEach { addItem(ClipData.Item(it)) }
        }
        send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        return start(Intent.createChooser(send, null))
    }

    /** Only addresses [save] gave out. */
    private fun ours(uri: String): Uri? =
        Uri.parse(uri).takeIf { it.scheme == "content" && it.authority == MediaStore.AUTHORITY }

    /** Whether the file is still there: the person may have deleted it since. */
    private fun exists(address: Uri): Boolean = try {
        activity.contentResolver
            .query(address, arrayOf(MediaStore.MediaColumns._ID), null, null, null)
            ?.use { it.moveToFirst() } ?: false
    } catch (e: SecurityException) {
        false
    } catch (e: IllegalArgumentException) {
        false
    }

    private fun start(intent: Intent): Boolean = try {
        activity.startActivity(intent)
        true
    } catch (e: ActivityNotFoundException) {
        false
    } catch (e: SecurityException) {
        false
    }
}
