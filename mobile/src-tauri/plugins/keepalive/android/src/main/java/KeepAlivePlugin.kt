package dev.devcat.keepalive

import android.app.Activity
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ActivityNotFoundException
import android.content.Intent
import android.media.AudioAttributes
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.util.concurrent.atomic.AtomicInteger

/** What the app's Rust side sends to `view`. */
@InvokeArg
class ViewArgs {
    lateinit var path: String
    var mime: String? = null
}

/** What the app's Rust side sends to `showNote`. */
@InvokeArg
class NotifyArgs {
    lateinit var title: String
    var body: String = ""
    var urgent: Boolean = false
    var link: String? = null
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

    private val ids = AtomicInteger((System.currentTimeMillis() / 1000 % 1_000_000_000).toInt())

    /** A channel with its own sound. Android keeps a channel as it was made: another sound needs another id. */
    private fun channel(urgent: Boolean): String {
        val id = if (urgent) "devcat-needs-you-1" else "devcat-updates-1"
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return id
        val nm = activity.getSystemService(NotificationManager::class.java)
        if (nm.getNotificationChannel(id) != null) return id
        val ch = NotificationChannel(id, if (urgent) "Needs you" else "Updates", if (urgent) NotificationManager.IMPORTANCE_HIGH else NotificationManager.IMPORTANCE_DEFAULT)
        ch.description = if (urgent) "Questions, approvals and drafts that wait for your answer" else "What your agents and bots finished or wrote"
        ch.setSound(sound(urgent), AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_NOTIFICATION).setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build())
        ch.enableVibration(true)
        nm.createNotificationChannel(ch)
        return id
    }

    /** By its name, not its number: a channel keeps this address, and the numbers change between builds. */
    private fun sound(urgent: Boolean): Uri {
        val name = activity.resources.getResourceEntryName(if (urgent) R.raw.devcat_needs else R.raw.devcat_update)
        return Uri.parse("android.resource://${activity.packageName}/raw/$name")
    }

    /**
     * Show a notification. A tap opens its link (`devcat://open?...`) in the app, which reads it like
     * any other DevCat link, also when it wasn't running (tauri-plugin-deep-link).
     */
    @Command
    fun showNote(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(NotifyArgs::class.java)
            val id = ids.incrementAndGet()
            val open = args.link?.let { Intent(Intent.ACTION_VIEW, Uri.parse(it)).setClass(activity, activity.javaClass) }
                ?: activity.packageManager.getLaunchIntentForPackage(activity.packageName)
            open?.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            val n = NotificationCompat.Builder(activity, channel(args.urgent))
                .setSmallIcon(R.drawable.devcat_notify)
                .setContentTitle(args.title)
                .setContentText(args.body)
                .setStyle(NotificationCompat.BigTextStyle().bigText(args.body))
                .setAutoCancel(true)
                .setPriority(if (args.urgent) NotificationCompat.PRIORITY_HIGH else NotificationCompat.PRIORITY_DEFAULT)
                // (before Android 8 there are no channels)
                .setSound(sound(args.urgent))
                .setContentIntent(open?.let { PendingIntent.getActivity(activity, id, it, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT) })
                .build()
            activity.getSystemService(NotificationManager::class.java).notify(id, n)
            invoke.resolve()
        } catch (e: Exception) {
            invoke.reject("Couldn't show the notification: ${e.message}")
        }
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
