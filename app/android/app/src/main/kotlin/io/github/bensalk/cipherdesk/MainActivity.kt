package io.github.bensalk.cipherdesk

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.wifi.WifiInfo
import android.os.Build
import android.os.Bundle
import android.os.PersistableBundle
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import android.view.Display
import android.view.InputDevice
import android.view.MotionEvent
import android.view.PointerIcon
import android.view.Surface
import android.view.SurfaceView
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import io.flutter.embedding.android.FlutterView
import io.flutter.embedding.android.FlutterFragmentActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.nio.ByteBuffer
import kotlin.math.roundToInt

// FlutterFragmentActivity (not FlutterActivity) is required by the system
// biometric prompt used by the password vault.
class MainActivity : FlutterFragmentActivity() {
    private lateinit var vault: PasswordVault
    private var receivedFiles: ReceivedFiles? = null

    /**
     * Watching a video or reading is no touch: the screen stays on from
     * connecting until the session ends, while the app is in front.
     */
    private var keepScreenOn = false
    private var statusBarHidden = false
    private var lastInputAt = 0L

    /** A session is open: mouse movements are wanted at once. */
    private var inSession = false
    private var mouseAtOnce = false

    /** The screen runs at its full speed while a mouse moves (see [fullSpeed]). */
    private var fullSpeedOn = false
    private var mouseMovedAt = 0L
    private var touching = false

    /**
     * The speed asked for: the fastest, or a steady one ([STEADY_HZ]) once the
     * device did not follow. Some allow their fastest only when a setting says
     * so, and then don't speed up at all.
     */
    private var askedSteady = false
    private var screenSpeedTold = ""
    private var pointerChannel: MethodChannel? = null
    private val handler = Handler(Looper.getMainLooper())
    private val watchMouse = object : Runnable {
        override fun run() {
            if (SystemClock.uptimeMillis() - mouseMovedAt > MOUSE_RESTS_MS) {
                tellScreenSpeed()
                fullSpeed(false)
            } else {
                steadyIfSlow()
                tellScreenSpeed()
                handler.postDelayed(this, 1000)
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // S10: block screenshots, screen recording and the recent-apps thumbnail by default.
        setSecure(true)
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        val messenger = flutterEngine.dartExecutor.binaryMessenger
        vault = PasswordVault(this)

        // Lets the Settings screen turn screenshot blocking on or off.
        MethodChannel(messenger, "rdpv/secure_window").setMethodCallHandler { call, result ->
            when (call.method) {
                "setSecure" -> {
                    val enabled = call.arguments as? Boolean
                    if (enabled == null) {
                        result.error("bad_args", "Expected a boolean", null)
                    } else {
                        setSecure(enabled)
                        result.success(null)
                    }
                }
                else -> result.notImplemented()
            }
        }

        // The status bar can stay hidden while the app is open.
        MethodChannel(messenger, "rdpv/window").setMethodCallHandler { call, result ->
            if (call.method != "hideStatusBar") return@setMethodCallHandler result.notImplemented()
            statusBarHidden = call.arguments == true
            applyStatusBar()
            result.success(null)
        }

        // Text copied on the remote computer, marked sensitive (S6).
        MethodChannel(messenger, "rdpv/clipboard").setMethodCallHandler { call, result ->
            if (call.method != "setSensitiveText") return@setMethodCallHandler result.notImplemented()
            val text = call.arguments as? String
                ?: return@setMethodCallHandler result.error("bad_args", "Expected text", null)
            val clip = ClipData.newPlainText("Remote computer", text)
            val extras = PersistableBundle()
            val key = if (Build.VERSION.SDK_INT >= 33) {
                ClipDescription.EXTRA_IS_SENSITIVE
            } else {
                "android.content.extra.IS_SENSITIVE"
            }
            extras.putBoolean(key, true)
            clip.description.extras = extras
            val cm = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
            cm.setPrimaryClip(clip)
            result.success(null)
        }

        // The mouse pointer in the shape of the remote computer's.
        val pointer = MethodChannel(messenger, "rdpv/pointer")
        pointerChannel = pointer
        pointer.setMethodCallHandler { call, result ->
            if (call.method == "remoteMouseMoves") {
                // Not while a finger is on the screen: touch stays as it is.
                if (inSession && !touching) {
                    mouseMovedAt = SystemClock.uptimeMillis()
                    fullSpeed(true)
                }
                return@setMethodCallHandler result.success(null)
            }
            if (call.method != "show") return@setMethodCallHandler result.notImplemented()
            val icon = pointerIcon(call)
            val view = flutterView()
            if (icon == null || view == null) {
                result.error("bad_args", "Expected a pointer picture", null)
            } else {
                view.pointerIcon = icon
                result.success(null)
            }
        }

        // The kind of network, for the Report Problem log.
        MethodChannel(messenger, "rdpv/connection").setMethodCallHandler { call, result ->
            if (call.method != "read") return@setMethodCallHandler result.notImplemented()
            result.success(
                try {
                    connection()
                } catch (e: SecurityException) {
                    null
                },
            )
        }

        // Files copied from the remote computer: into Download/Cipher Desk.
        val files = ReceivedFiles(this)
        receivedFiles?.close()
        receivedFiles = files
        MethodChannel(messenger, "rdpv/received").setMethodCallHandler { call, result ->
            when (call.method) {
                "save" -> {
                    val path = call.argument<String>("path")
                    if (path == null) {
                        result.error("bad_args", "Expected a path", null)
                    } else {
                        files.save(path) { saved -> result.success(saved) }
                    }
                }
                "open" -> result.success(
                    files.open(call.argument<String>("uri").orEmpty(), call.argument<String>("type").orEmpty()),
                )
                "share" -> result.success(
                    files.share(
                        call.argument<List<String>>("uris").orEmpty(),
                        call.argument<List<String>>("types").orEmpty(),
                    ),
                )
                else -> result.notImplemented()
            }
        }

        // Foreground service while a session is open (decision 8).
        MethodChannel(messenger, "rdpv/session_service").setMethodCallHandler { call, result ->
            when (call.method) {
                "start" -> {
                    askForNotificationsOnce()
                    inSession = true
                    try {
                        SessionService.start(this)
                        result.success(true)
                    } catch (e: IllegalStateException) {
                        // Android refused (e.g. started from the background): the
                        // session still works while the app is open.
                        result.success(false)
                    } catch (e: SecurityException) {
                        // Same if the system does not allow this kind of service.
                        result.success(false)
                    }
                }
                "stop" -> {
                    inSession = false
                    mouseMovementsAtOnce(false)
                    fullSpeed(false)
                    askedSteady = false
                    SessionService.stop(this)
                    result.success(null)
                }
                "keepScreenOn" -> {
                    keepScreenOn = call.arguments == true
                    lastInputAt = SystemClock.uptimeMillis()
                    applyKeepScreenOn()
                    result.success(null)
                }
                else -> result.notImplemented()
            }
        }

        // Saved passwords in the Android Keystore (S4, S5).
        MethodChannel(messenger, "rdpv/vault").setMethodCallHandler { call, result ->
            when (call.method) {
                "askAgain" -> return@setMethodCallHandler result.success(
                    mapOf("seconds" to vault.askAgain(), "biometrics" to vault.hasBiometrics()),
                )
                "setAskAgain" -> return@setMethodCallHandler vault.setAskAgain(
                    call.argument<Int>("seconds") ?: 0,
                ) { code -> result.success(mapOf("code" to code)) }
            }
            val id = call.argument<String>("id")
            if (id == null) {
                result.error("bad_args", "Expected an id", null)
                return@setMethodCallHandler
            }
            when (call.method) {
                "save" -> {
                    val password = call.argument<String>("password")
                    if (password == null) {
                        result.error("bad_args", "Expected a password", null)
                    } else {
                        vault.save(id, password) { code -> result.success(mapOf("code" to code)) }
                    }
                }
                "load" -> vault.load(id) { code, password ->
                    result.success(mapOf("code" to code, "password" to password))
                }
                "exists" -> result.success(mapOf("code" to vault.exists(id)))
                "delete" -> result.success(mapOf("code" to vault.delete(id)))
                else -> result.notImplemented()
            }
        }
    }

    /** A swipe from the top edge shows the hidden bar for a moment. */
    @Suppress("DEPRECATION") // the flag: Android 10 has no other way
    private fun applyStatusBar() {
        val attributes = window.attributes
        attributes.layoutInDisplayCutoutMode = if (statusBarHidden) {
            // Else a black strip stays beside the camera hole.
            WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
        } else {
            WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_DEFAULT
        }
        window.attributes = attributes
        if (Build.VERSION.SDK_INT >= 30) {
            val bars = window.insetsController ?: return
            if (statusBarHidden) {
                bars.systemBarsBehavior = WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                bars.hide(WindowInsets.Type.statusBars())
            } else {
                bars.show(WindowInsets.Type.statusBars())
            }
        } else if (statusBarHidden) {
            window.addFlags(WindowManager.LayoutParams.FLAG_FULLSCREEN)
        } else {
            window.clearFlags(WindowManager.LayoutParams.FLAG_FULLSCREEN)
        }
    }

    /** Asked for in both ways Android knows: on the window and on the view. */
    private fun applyKeepScreenOn() {
        if (keepScreenOn) {
            window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        } else {
            window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
        flutterView()?.keepScreenOn = keepScreenOn
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus && keepScreenOn) applyKeepScreenOn()
        // Another window (fingerprint, a permission) may have brought it back.
        if (hasFocus && statusBarHidden) applyStatusBar()
    }

    override fun onUserInteraction() {
        super.onUserInteraction()
        lastInputAt = SystemClock.uptimeMillis()
    }

    override fun onStop() {
        super.onStop()
        val power = getSystemService(PowerManager::class.java)
        if (!keepScreenOn || power == null || power.isInteractive) return
        // For the Report Problem log: this must not happen by itself.
        val flag = window.attributes.flags and WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON != 0
        val seconds = (SystemClock.uptimeMillis() - lastInputAt) / 1000
        pointerChannel?.invokeMethod(
            "screenSpeed",
            "the screen went off during the session, $seconds s after the last input " +
                "(asked to stay on: window ${if (flag) "yes" else "no"}, " +
                "view ${if (flutterView()?.keepScreenOn == true) "yes" else "no"})",
        )
    }

    private fun pointerIcon(call: MethodCall): PointerIcon? {
        val pixels = call.argument<ByteArray>("pixels") ?: return null
        val width = call.argument<Int>("width") ?: return null
        val height = call.argument<Int>("height") ?: return null
        val hotX = call.argument<Int>("hotX") ?: return null
        val hotY = call.argument<Int>("hotY") ?: return null
        if (width !in 1..512 || height !in 1..512 || pixels.size != width * height * 4) return null
        if (hotX !in 0 until width || hotY !in 0 until height) return null
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        bitmap.copyPixelsFromBuffer(ByteBuffer.wrap(pixels))
        return PointerIcon.create(bitmap, hotX.toFloat(), hotY.toFloat())
    }

    private fun flutterView(): FlutterView? = find(window.decorView) { it as? FlutterView }

    private fun <T> find(view: View, match: (View) -> T?): T? {
        match(view)?.let { return it }
        if (view !is ViewGroup) return null
        for (i in 0 until view.childCount) {
            find(view.getChildAt(i), match)?.let { return it }
        }
        return null
    }

    /**
     * Asks for the screen's fastest speed (or leaves it to Android again). On
     * a still picture Android may slow the screen down; a touch speeds it up,
     * a mouse does not always, and then the pointer moves in large steps.
     * Android and the device decide in the end.
     */
    private fun fullSpeed(on: Boolean) {
        if (Build.VERSION.SDK_INT < 30 || on == fullSpeedOn) return
        fullSpeedOn = on
        handler.removeCallbacks(watchMouse)
        val screen = display ?: return
        askForSpeed(if (on) wantedMode(screen) else null)
        if (on) {
            screenSpeedTold = ""
            tellScreenSpeed()
            handler.postDelayed(watchMouse, 1000)
        }
    }

    /** The fastest speed of this screen, or its slowest from [STEADY_HZ] on. */
    private fun wantedMode(screen: Display): Display.Mode {
        val now = screen.mode
        val modes = screen.supportedModes.filter {
            it.physicalWidth == now.physicalWidth && it.physicalHeight == now.physicalHeight
        }
        val fastest = modes.maxByOrNull { it.refreshRate } ?: now
        if (!askedSteady) return fastest
        return modes.filter { it.refreshRate >= STEADY_HZ - 1 }.minByOrNull { it.refreshRate } ?: fastest
    }

    /** The device did not follow: a steady speed may be allowed. */
    private fun steadyIfSlow() {
        if (Build.VERSION.SDK_INT < 30 || askedSteady) return
        val screen = display ?: return
        if (screen.mode.refreshRate >= STEADY_HZ - 1) return
        askedSteady = true
        askForSpeed(wantedMode(screen))
    }

    /** Asks for the speed of [mode]; null leaves it to Android again. */
    private fun askForSpeed(mode: Display.Mode?) {
        if (Build.VERSION.SDK_INT < 30) return
        val wanted = window.attributes
        wanted.preferredDisplayModeId = mode?.modeId ?: 0
        window.attributes = wanted
        val surface = flutterView()?.let { find(it) { v -> v as? SurfaceView } }?.holder?.surface
        if (surface != null && surface.isValid) {
            try {
                surface.setFrameRate(mode?.refreshRate ?: 0f, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT)
            } catch (e: IllegalStateException) {
                // The surface went away meanwhile.
            }
        }
    }

    /** For the Report Problem log: the speed the screen really runs at. */
    private fun tellScreenSpeed() {
        if (Build.VERSION.SDK_INT < 30) return
        val screen = display ?: return
        val most = screen.supportedModes.maxOf { it.refreshRate }
        val text = "screen at ${screen.mode.refreshRate.roundToInt()} Hz while the mouse moves " +
            "(${screen.refreshRate.roundToInt()} for this app, up to ${most.roundToInt()}, " +
            "asked for ${wantedMode(screen).refreshRate.roundToInt()})"
        if (text == screenSpeedTold) return
        screenSpeedTold = text
        pointerChannel?.invokeMethod("screenSpeed", text)
    }

    /**
     * Android hands mouse movements over once per screen refresh; during a
     * session they come as they happen. Only for a mouse: Flutter already asks
     * for this during a touch, and that stays as it is.
     */
    private fun mouseMovementsAtOnce(on: Boolean) {
        if (Build.VERSION.SDK_INT < 30 || on == mouseAtOnce) return
        val view = flutterView() ?: return
        view.requestUnbufferedDispatch(if (on) InputDevice.SOURCE_CLASS_POINTER else InputDevice.SOURCE_CLASS_NONE)
        mouseAtOnce = on
    }

    override fun dispatchGenericMotionEvent(ev: MotionEvent): Boolean {
        if (inSession && ev.isFromSource(InputDevice.SOURCE_MOUSE)) {
            mouseMovementsAtOnce(true)
            mouseMovedAt = SystemClock.uptimeMillis()
            fullSpeed(true)
        }
        return super.dispatchGenericMotionEvent(ev)
    }

    override fun dispatchTouchEvent(ev: MotionEvent): Boolean {
        if (ev.isFromSource(InputDevice.SOURCE_MOUSE)) {
            mouseMovedAt = SystemClock.uptimeMillis()
        } else {
            touching = ev.actionMasked != MotionEvent.ACTION_UP && ev.actionMasked != MotionEvent.ACTION_CANCEL
            // Touch stays exactly as Android and Flutter do it.
            if (mouseAtOnce) mouseMovementsAtOnce(false)
            if (fullSpeedOn) fullSpeed(false)
        }
        return super.dispatchTouchEvent(ev)
    }

    /**
     * "Wi-Fi, 866 Mbit/s, signal -58 dBm": the network under a private one
     * (VPN), if there is one. Never its name: that would need the location
     * permission, which this app does not ask for.
     */
    @Suppress("DEPRECATION") // allNetworks: a callback would be more than one line in a log needs.
    private fun connection(): String? {
        val cm = getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
        val all = cm.allNetworks.mapNotNull { cm.getNetworkCapabilities(it) }.filter {
            it.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) &&
                it.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
        }
        fun with(transport: Int) = all.firstOrNull { it.hasTransport(transport) }
        with(NetworkCapabilities.TRANSPORT_ETHERNET)?.let { return "Ethernet" }
        with(NetworkCapabilities.TRANSPORT_WIFI)?.let { wifi ->
            var text = "Wi-Fi"
            if (Build.VERSION.SDK_INT >= 31) {
                val speed = (wifi.transportInfo as? WifiInfo)?.linkSpeed ?: 0
                if (speed > 0) text += ", $speed Mbit/s"
            }
            val signal = wifi.signalStrength
            if (signal in -120..-1) text += ", signal $signal dBm"
            return text
        }
        return with(NetworkCapabilities.TRANSPORT_CELLULAR)?.let { "mobile data" }
    }

    /**
     * Android 13+: the session notification needs permission to be shown. Asked
     * when the first session starts; if refused, the session still works and
     * the notification only appears in the system's task manager.
     */
    private fun askForNotificationsOnce() {
        if (Build.VERSION.SDK_INT < 33) return
        val permission = android.Manifest.permission.POST_NOTIFICATIONS
        if (checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED) return
        val prefs = getSharedPreferences("rdpv_ui", Context.MODE_PRIVATE)
        if (prefs.getBoolean("asked_notifications", false)) return
        prefs.edit().putBoolean("asked_notifications", true).apply()
        requestPermissions(arrayOf(permission), 1)
    }

    override fun onDestroy() {
        handler.removeCallbacks(watchMouse)
        pointerChannel = null
        // The Flutter engine (and the session) goes with the activity.
        SessionService.stop(this)
        receivedFiles?.close()
        super.onDestroy()
    }

    private fun setSecure(enabled: Boolean) {
        if (enabled) {
            window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        } else {
            window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
        }
    }

    private companion object {
        /** So long without a mouse movement: the screen may slow down again. */
        const val MOUSE_RESTS_MS = 5000L

        /** Slow enough for most devices' own choice of speed, fast enough for an even pointer. */
        const val STEADY_HZ = 120f
    }
}
