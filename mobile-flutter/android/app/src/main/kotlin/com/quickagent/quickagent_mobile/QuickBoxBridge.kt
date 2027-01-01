package com.quickagent.quickagent_mobile

import android.content.Context
import android.util.Log
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import org.json.JSONObject
import java.io.BufferedReader
import java.io.File
import java.io.InputStreamReader
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket

/**
 * App-local QuickBox (sing-box VLESS+Reality) bridge for Android.
 *
 * Runs bundled `libsingbox.so` from `nativeLibraryDir` as an app-scoped local
 * HTTP/SOCKS5 proxy (`127.0.0.1:<port>`) without requesting Android VpnService,
 * so QuickAgent's encrypted Hub channel never conflicts with the user's system VPN.
 *
 * Hardened against Activity recreation / hot-install restarts:
 * - Tracks the child process process-wide in companion object + persisted PID file.
 * - Cleans up any stale child PID before spawning.
 * - Automatically falls back to a free ephemeral localhost port if preferred port is busy.
 */
class QuickBoxBridge(private val context: Context) : MethodChannel.MethodCallHandler {
    companion object {
        private val lock = Any()
        private var sharedProc: Process? = null
        private var sharedPort: Int = 17890
        private val recentLogs = ArrayDeque<String>(20)
    }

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
                val (running, port) = synchronized(lock) {
                    (sharedProc?.isAlive == true) to sharedPort
                }
                result.success(
                    mapOf(
                        "running" to running,
                        "port" to port,
                        "engine" to "native-singbox"
                    )
                )
            }
            else -> result.notImplemented()
        }
    }

    private fun pidFile(): File = File(context.filesDir, "quickbox_singbox.pid")

    private fun cleanupStalePidFile() {
        val f = pidFile()
        if (!f.exists()) return
        try {
            val pid = f.readText().trim().toIntOrNull()
            val myPid = android.os.Process.myPid()
            if (pid != null && pid > 1 && pid != myPid) {
                try {
                    android.os.Process.killProcess(pid)
                } catch (_: Exception) {
                }
            }
        } catch (_: Exception) {
        } finally {
            try {
                f.delete()
            } catch (_: Exception) {
            }
        }
    }

    private fun extractChildPid(p: Process): Int? {
        return try {
            val m = p.javaClass.getMethod("pid")
            (m.invoke(p) as? Number)?.toInt()
        } catch (_: Exception) {
            try {
                val field = p.javaClass.getDeclaredField("pid")
                field.isAccessible = true
                (field.get(p) as? Number)?.toInt()
            } catch (_: Exception) {
                null
            }
        }
    }

    private fun pickAvailablePort(preferred: Int): Int {
        val loopback = InetAddress.getByName("127.0.0.1")
        // Try preferred port first (give brief grace window if old process is exiting)
        for (attempt in 0 until 4) {
            try {
                ServerSocket(preferred, 1, loopback).use {
                    return preferred
                }
            } catch (_: Exception) {
                if (attempt < 3) Thread.sleep(60)
            }
        }
        // Fallback: OS-assigned guaranteed free loopback port
        return try {
            ServerSocket(0, 1, loopback).use { sock -> sock.localPort }
        } catch (_: Exception) {
            preferred
        }
    }

    private fun rewriteInboundPort(configJson: String, actualPort: Int): String {
        return try {
            val root = JSONObject(configJson)
            val inbounds = root.optJSONArray("inbounds")
            if (inbounds != null) {
                for (i in 0 until inbounds.length()) {
                    val ib = inbounds.optJSONObject(i) ?: continue
                    if (ib.has("listen_port")) {
                        ib.put("listen_port", actualPort)
                    }
                }
            }
            root.toString()
        } catch (_: Exception) {
            configJson
        }
    }

    private fun startTunnel(configJson: String, preferredPort: Int): Map<String, Any> {
        synchronized(lock) {
            stopTunnelLocked()
            cleanupStalePidFile()
            recentLogs.clear()

            val bin = File(context.applicationInfo.nativeLibraryDir, "libsingbox.so")
            if (!bin.exists()) {
                return mapOf(
                    "ok" to false,
                    "error" to "未打包 libsingbox.so（路径 ${bin.absolutePath} 不存在）"
                )
            }

            return try {
                val actualPort = pickAvailablePort(preferredPort)
                val finalConfig = if (actualPort != preferredPort) {
                    Log.i("QuickBox", "Preferred port $preferredPort busy; switched to free port $actualPort")
                    rewriteInboundPort(configJson, actualPort)
                } else {
                    configJson
                }

                val cfgFile = File(context.filesDir, "quickbox_vless.json")
                cfgFile.writeText(finalConfig)

                val pb = ProcessBuilder(bin.absolutePath, "run", "-c", cfgFile.absolutePath)
                pb.directory(context.filesDir)
                pb.redirectErrorStream(true)
                val started = pb.start()
                sharedProc = started
                sharedPort = actualPort

                extractChildPid(started)?.let { pid ->
                    try {
                        pidFile().writeText(pid.toString())
                    } catch (_: Exception) {
                    }
                }

                // Drain stdout/stderr asynchronously to prevent pipe buffer deadlock
                Thread {
                    try {
                        BufferedReader(InputStreamReader(started.inputStream)).use { reader ->
                            var line: String?
                            while (reader.readLine().also { line = it } != null) {
                                val text = line ?: continue
                                Log.i("QuickBox", text)
                                synchronized(recentLogs) {
                                    if (recentLogs.size >= 20) recentLogs.removeFirst()
                                    recentLogs.addLast(text)
                                }
                            }
                        }
                    } catch (_: Exception) {
                    }
                }.apply {
                    isDaemon = true
                    start()
                }

                // Wait up to 3.5s for local proxy port to accept connections
                var ready = false
                for (i in 0 until 35) {
                    if (!started.isAlive) break
                    try {
                        Socket().use { s ->
                            s.connect(InetSocketAddress("127.0.0.1", actualPort), 100)
                            ready = true
                        }
                    } catch (_: Exception) {
                        Thread.sleep(100)
                    }
                    if (ready) break
                }

                if (ready) {
                    mapOf("ok" to true, "port" to actualPort, "engine" to "native-singbox")
                } else {
                    val tail = synchronized(recentLogs) { recentLogs.takeLast(3).joinToString(" | ") }
                    stopTunnelLocked()
                    mapOf(
                        "ok" to false,
                        "error" to if (tail.isNotEmpty()) "sing-box 启动失败：$tail" else "sing-box 启动超时或配置有误"
                    )
                }
            } catch (e: Exception) {
                stopTunnelLocked()
                mapOf("ok" to false, "error" to (e.message ?: "启动失败"))
            }
        }
    }

    private fun stopTunnelLocked() {
        try {
            val p = sharedProc
            if (p != null) {
                p.destroy()
                p.destroyForcibly()
                try {
                    p.waitFor(200, java.util.concurrent.TimeUnit.MILLISECONDS)
                } catch (_: Exception) {
                }
            }
        } catch (_: Exception) {
        } finally {
            sharedProc = null
            try {
                pidFile().delete()
            } catch (_: Exception) {
            }
        }
    }

    fun stopTunnel() {
        synchronized(lock) {
            stopTunnelLocked()
            cleanupStalePidFile()
        }
    }
}
