package com.quickagent.quickagent_mobile

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.os.Build
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import kotlin.math.max

/**
 * Low-latency 44.1 kHz mono 16-bit PCM AudioTrack bridge for NES/GBA emulation.
 * Uses WRITE_NON_BLOCKING so the 60fps Dart frame ticker never stalls if audio buffers fill.
 */
class EmuAudioBridge : MethodChannel.MethodCallHandler {
    private var track: AudioTrack? = null
    private var muted: Boolean = false

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "start" -> {
                val sampleRate = call.argument<Int>("sampleRate") ?: 44100
                try {
                    startAudio(sampleRate)
                    result.success(true)
                } catch (e: Exception) {
                    result.error("AUDIO_START_ERR", e.message, null)
                }
            }
            "write" -> {
                val pcm = call.argument<ByteArray>("pcm")
                if (pcm != null && pcm.isNotEmpty() && !muted) {
                    val t = track
                    if (t != null && t.playState == AudioTrack.PLAYSTATE_PLAYING) {
                        t.write(pcm, 0, pcm.size, AudioTrack.WRITE_NON_BLOCKING)
                    }
                }
                result.success(null)
            }
            "setMuted" -> {
                muted = call.argument<Boolean>("muted") ?: false
                val t = track
                if (t != null) {
                    if (muted) {
                        t.setVolume(0.0f)
                        t.flush()
                    } else {
                        t.setVolume(1.0f)
                    }
                }
                result.success(null)
            }
            "stop" -> {
                stopAudio()
                result.success(null)
            }
            else -> result.notImplemented()
        }
    }

    private fun startAudio(sampleRate: Int) {
        stopAudio()
        val minBuf = AudioTrack.getMinBufferSize(
            sampleRate,
            AudioFormat.CHANNEL_OUT_MONO,
            AudioFormat.ENCODING_PCM_16BIT
        ).coerceAtLeast(2048)
        // ~60–90ms buffer (roughly 4–5 video frames of 44.1kHz mono i16) to absorb UI jitter cleanly
        val bufBytes = max(minBuf * 2, 735 * 2 * 5)

        val attrs = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_GAME)
            .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
            .build()

        val format = AudioFormat.Builder()
            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
            .setSampleRate(sampleRate)
            .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
            .build()

        val builder = AudioTrack.Builder()
            .setAudioAttributes(attrs)
            .setAudioFormat(format)
            .setBufferSizeInBytes(bufBytes)
            .setTransferMode(AudioTrack.MODE_STREAM)

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            builder.setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
        }

        val audioTrack = builder.build()
        audioTrack.setVolume(if (muted) 0.0f else 1.0f)
        audioTrack.play()
        track = audioTrack
    }

    fun stopAudio() {
        val t = track
        track = null
        if (t != null) {
            try {
                if (t.playState == AudioTrack.PLAYSTATE_PLAYING) {
                    t.pause()
                }
                t.flush()
                t.release()
            } catch (_: Exception) {
            }
        }
    }
}
