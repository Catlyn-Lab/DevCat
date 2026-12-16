package dev.devcat.keepalive

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.os.PowerManager
import android.provider.Settings
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File

/** What the app's Rust side sends to `view`. */
@InvokeArg
class ViewArgs {
    lateinit var path: String
    var mime: String? = null
}

/** Starts and stops [KeepAliveService]; called from the app's Rust side (src/lib.rs). */
@TauriPlugin
class KeepAlivePlugin(private val activity: Activity) : Plugin(activity) {
    private fun service() = Intent(activity, KeepAliveService::class.java)

    @Command
    fun start(invoke: Invoke) {
        // Already running: starting it again would post its notification again (some phones show
        // it as a pop-up every time).
        if (KeepAliveService.running) {
            invoke.resolve()
            return
        }
        try {
            ContextCompat.startForegroundService(activity, service())
            invoke.resolve()
        } catch (e: Exception) {
            invoke.reject("Couldn't stay connected in the background: ${e.message}")
        }
    }

    @Command
    fun stop(invoke: Invoke) {
        activity.stopService(service())
        invoke.resolve()
    }

    @Command
    fun battery(invoke: Invoke) {
        val pm = activity.getSystemService(PowerManager::class.java)
        val ret = JSObject()
        ret.put("unrestricted", pm?.isIgnoringBatteryOptimizations(activity.packageName) == true)
        invoke.resolve(ret)
    }

    /**
     * Open a file the app saved in its cache folder `open/` with another app (a PDF viewer, ...),
     * through a FileProvider link: Android refuses `file://` links, and a bare path opens nothing.
     * Only files under `<cache>/open/` are given out.
     */
    @Command
    fun view(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(ViewArgs::class.java)
            val path = args.path
            val mime = args.mime ?: "application/octet-stream"
            val root = File(activity.cacheDir, "open").canonicalFile
            val file = File(path).canonicalFile
            if (!file.path.startsWith(root.path + File.separator) || !file.isFile) {
                return invoke.reject("That file isn't one DevCat saved to open")
            }
            val uri = FileProvider.getUriForFile(activity, "${activity.packageName}.devcat.files", file)
            val intent = Intent(Intent.ACTION_VIEW)
                .setDataAndType(uri, mime)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
            activity.startActivity(intent)
            invoke.resolve()
        } catch (e: ActivityNotFoundException) {
            invoke.reject("No app on this phone opens this kind of file. Use Save to this phone instead.")
        } catch (e: Exception) {
            invoke.reject("Couldn't open the file: ${e.message}")
        }
    }

    /** The list of apps and their battery optimization (needs no special permission). */
    @Command
    fun settings(invoke: Invoke) {
        try {
            activity.startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
        } catch (e: Exception) {
            activity.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${activity.packageName}")))
        }
        invoke.resolve()
    }
}
