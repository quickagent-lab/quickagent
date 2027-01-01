import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// Low-latency Android AudioTrack PCM output bridge for the native emulator.
class EmuAudioService {
  static const _ch = MethodChannel('com.quickagent.mobile/emu_audio');

  bool _started = false;
  bool _muted = false;

  bool get isMuted => _muted;

  bool get _canRun => !kIsWeb && defaultTargetPlatform == TargetPlatform.android;

  Future<void> start({int sampleRate = 44100}) async {
    if (!_canRun) return;
    try {
      await _ch.invokeMethod('start', {'sampleRate': sampleRate});
      _started = true;
      if (_muted) {
        await _ch.invokeMethod('setMuted', {'muted': true});
      }
    } catch (_) {}
  }

  void writePcm(Uint8List pcmBytes) {
    if (!_started || _muted || pcmBytes.isEmpty || !_canRun) return;
    // Fire-and-forget non-blocking write on Android AudioTrack.
    _ch.invokeMethod('write', {'pcm': pcmBytes}).catchError((_) {});
  }

  Future<void> setMuted(bool muted) async {
    _muted = muted;
    if (!_started || !_canRun) return;
    try {
      await _ch.invokeMethod('setMuted', {'muted': muted});
    } catch (_) {}
  }

  Future<void> stop() async {
    if (!_started || !_canRun) return;
    _started = false;
    try {
      await _ch.invokeMethod('stop');
    } catch (_) {}
  }
}
