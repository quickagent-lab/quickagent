package com.quickagent.quickagent_mobile

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioTrack
import android.os.Build
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import kotlin.math.max
import kotlin.math.tanh

/**
 * 44.1 kHz stereo 16-bit PCM AudioTrack bridge for NES/GBA emulation.
 *
 * Uses USAGE_MEDIA + CONTENT_TYPE_MUSIC + CHANNEL_OUT_STEREO (matching regular media
 * apps on MIUI/HyperOS so dual stereo speakers and system loudness/EQ pipelines stay active
 * instead of falling into the quiet mono low-latency fast-track bypass), requests media
 * AudioFocus, and applies a clean +9 dB soft-limited gain boost so raw un-mastered retro
 * chip audio matches modern Android app loudness without harsh digital clipping.
 */
class EmuAudioBridge(private val context: Context) : MethodChannel.MethodCallHandler {
    companion object {
        // Raw NES/GBA APU output sits around -16..-20 dBFS; 2.8x (+8.9 dB) through tanh
        // lifts normal gameplay cleanly to commercial media loudness without clipping peaks.
        private const val PCM_GAIN = 2.8
    }

    private var track: AudioTrack? = null
    private var muted: Boolean = false
    private var focusRequest: AudioFocusRequest? = null
    private var stereoScratch = ShortArray(4096)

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
                if (pcm != null && pcm.size >= 2 && !muted) {
                    val t = track
                    if (t != null && t.playState == AudioTrack.PLAYSTATE_PLAYING) {
                        val monoSamples = pcm.size / 2
                        val stereoCount = monoSamples * 2
                        if (stereoScratch.size < stereoCount) {
                            stereoScratch = ShortArray(stereoCount)
                        }
                        val out = stereoScratch
                        var bi = 0
                        var oi = 0
                        while (bi + 1 < pcm.size) {
                            val lo = pcm[bi].toInt() and 0xFF
                            val hi = pcm[bi + 1].toInt()
                            val sample = (hi shl 8) or lo
                            val norm = (sample / 32768.0) * PCM_GAIN
                            val limited = (tanh(norm) * 32000.0).toInt().coerceIn(-32767, 32767).toShort()
                            out[oi] = limited
                            out[oi + 1] = limited
                            bi += 2
                            oi += 2
                        }
                        t.write(out, 0, oi, AudioTrack.WRITE_NON_BLOCKING)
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
                        requestMediaFocus()
                        t.setVolume(AudioTrack.getMaxVolume())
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

    private fun mediaAttributes(): AudioAttributes {
        return AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_MEDIA)
            .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
            .build()
    }

    private fun requestMediaFocus() {
        try {
            val am = context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager ?: return
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                val req = focusRequest ?: AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                    .setAudioAttributes(mediaAttributes())
                    .setAcceptsDelayedFocusGain(false)
                    .setWillPauseWhenDucked(false)
                    .build()
                    .also { focusRequest = it }
                am.requestAudioFocus(req)
            } else {
                @Suppress("DEPRECATION")
                am.requestAudioFocus(null, AudioManager.STREAM_MUSIC, AudioManager.AUDIOFOCUS_GAIN)
            }
        } catch (_: Exception) {
        }
    }

    private fun abandonMediaFocus() {
        try {
            val am = context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager ?: return
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                focusRequest?.let { am.abandonAudioFocusRequest(it) }
                focusRequest = null
            } else {
                @Suppress("DEPRECATION")
                am.abandonAudioFocus(null)
            }
        } catch (_: Exception) {
        }
    }

    private fun startAudio(sampleRate: Int) {
        stopAudio()
        if (!muted) {
            requestMediaFocus()
        }
        val minBuf = AudioTrack.getMinBufferSize(
            sampleRate,
            AudioFormat.CHANNEL_OUT_STEREO,
            AudioFormat.ENCODING_PCM_16BIT
        ).coerceAtLeast(4096)
        // ~65–85ms stereo buffer (44.1kHz stereo i16 = 4 bytes/sample -> ~2940 bytes/frame)
        val bufBytes = max(minBuf * 2, 735 * 4 * 4)

        val format = AudioFormat.Builder()
            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
            .setSampleRate(sampleRate)
            .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
            .build()

        val audioTrack = AudioTrack.Builder()
            .setAudioAttributes(mediaAttributes())
            .setAudioFormat(format)
            .setBufferSizeInBytes(bufBytes)
            .setTransferMode(AudioTrack.MODE_STREAM)
            .build()

        audioTrack.setVolume(if (muted) 0.0f else AudioTrack.getMaxVolume())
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
        abandonMediaFocus()
    }
}
