package io.github.polyglotopenstreetmap.optivnc

import android.content.Intent
import android.os.Bundle
import android.view.WindowManager
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    private var channel: MethodChannel? = null

    /** The link the app was started with, until Dart asks for it. */
    private var initialLink: String? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        // A restored activity, or one reopened from the recents list, still
        // carries its old intent; that link was already handled.
        val fromHistory = intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0
        if (savedInstanceState == null && !fromHistory) initialLink = vncLink(intent)
        super.onCreate(savedInstanceState)
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        channel = MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "optivnc/app").apply {
            setMethodCallHandler { call, result ->
                when (call.method) {
                    "takeInitialLink" -> {
                        result.success(initialLink)
                        initialLink = null
                    }
                    "keepScreenOn" -> {
                        val flag = WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
                        if (call.arguments == true) window.addFlags(flag) else window.clearFlags(flag)
                        result.success(null)
                    }
                    else -> result.notImplemented()
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        vncLink(intent)?.let { channel?.invokeMethod("link", it) }
    }

    private fun vncLink(intent: Intent): String? =
        intent.dataString?.takeIf {
            intent.action == Intent.ACTION_VIEW && intent.scheme.equals("vnc", ignoreCase = true)
        }
}
