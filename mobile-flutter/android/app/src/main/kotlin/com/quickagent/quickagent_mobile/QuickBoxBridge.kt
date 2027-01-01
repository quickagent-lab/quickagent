package com.quickagent.quickagent_mobile

import android.content.Context
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.net.InetSocketAddress
import java.net.Socket

/**
 * App-local QuickBox (sing-box VLESS+Reality) bridge for Android.
 *
 * Runs bundled `libsingbox.so` from `nativeLibraryDir` as an app-scoped local
 * HTTP/SOCKS5 proxy (`127.0.0.1:<port>`) without requesting Android VpnService,
 * so QuickAgent's encrypted Hub channel never conflicts with the user's system VPN.
 */
class QuickBoxBridge(private val context: Context) : MethodChannel.MethodCallHandler {
    private var proc: Process? = null
    private var activePort: Int = 17890

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "start" -> {
                val config = call.argument<String>("config") ?: ""
                val port = call.argument<Int>("port") ?: 17890
                Thread {
                    val reply = startTunnel(config, port)
                    result.success(reply)
                }.start()
            }
            "stop" -> {
                stopTunnel()
                result.success(mapOf("ok" to true))
            }
            "status" -> {
                val running = proc?.isAlive == true
                result.success(
                    mapOf(
                        "running" to running,
                        "port" to activePort,
                        "engine" to "native-singbox"
                    )
                )
            }
            else -> result.notImplemented()
        }
    }

    @Synchronized
    private fun startTunnel(configJson: String, port: Int): Map<String, Any> {
        stopTunnel()
        val bin = File(context.applicationInfo.nativeLibraryDir, "libsingbox.so")
        if (!bin.exists()) {
            return mapOf(
                "ok" to false,
                "error" to "未打包 libsingbox.so（请将 Android arm64 sing-box 放入 jniLibs/arm64-v8a/libsingbox.so）"
            )
        }
        return try {
            val cfgFile = File(context.filesDir, "quickbox_vless.json")
            cfgFile.writeText(configJson)
            val pb = ProcessBuilder(bin.absolutePath, "run", "-c", cfgFile.absolutePath)
            pb.directory(context.filesDir)
            pb.redirectErrorStream(true)
            proc = pb.start()
            activePort = port

            // Wait up to 3s for local proxy port to accept connections
            var ready = false
            for (i in 0 until 30) {
                if (proc?.isAlive != true) break
                try {
                    Socket().use { s ->
                        s.connect(InetSocketAddress("127.0.0.1", port), 100)
                        ready = true
                    }
                } catch (_: Exception) {
                    Thread.sleep(100)
                }
                if (ready) break
            }
            if (ready) {
                mapOf("ok" to true, "port" to port, "engine" to "native-singbox")
            } else {
                stopTunnel()
                mapOf("ok" to false, "error" to "sing-box 启动超时或配置有误")
            }
        } catch (e: Exception) {
            stopTunnel()
            mapOf("ok" to false, "error" to (e.message ?: "启动失败"))
        }
    }

    @Synchronized
    fun stopTunnel() {
        try {
            proc?.destroy()
            proc?.destroyForcibly()
        } catch (_: Exception) {
        } finally {
            proc = null
        }
    }
}
