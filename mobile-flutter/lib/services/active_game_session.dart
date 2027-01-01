import 'dart:async';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:path_provider/path_provider.dart';

import 'emu_audio.dart';
import 'emu_engine.dart';

/// App-level persistent NES / GBA cartridge session.
/// Keeps the native emulator core and current frame alive across navigation
/// (e.g. expanding in-game mini chat to fullscreen Hub Chat) until the user
/// explicitly taps "拔卡" (eject) or exits the app.
class ActiveGameSession extends ChangeNotifier {
  final EmuAudioService _audio = EmuAudioService();
  NativeEmuEngine? _emu;

  EmuSystem? _system;
  String _title = '';
  String _romPath = '';
  String? _biosPath;

  ui.Image? _frameImage;
  bool _decodingFrame = false;
  bool _muted = false;
  bool _hasSaveFile = false;
  bool _inPlayerView = false;
  String? _error;

  Duration _lastTick = Duration.zero;
  double _accumMs = 0.0;
  int _fpsFrames = 0;
  int _fpsDisplay = 60;
  DateTime _fpsWindowStart = DateTime.now();

  EmuSystem? get system => _system;
  String get title => _title;
  String get romPath => _romPath;
  String? get biosPath => _biosPath;
  ui.Image? get frameImage => _frameImage;
  bool get muted => _muted;
  bool get hasSaveFile => _hasSaveFile;
  bool get isInPlayerView => _inPlayerView;
  String? get error => _error;
  int get fpsDisplay => _fpsDisplay;
  bool get hasCartridge => _emu != null && _emu!.isLoaded;

  Future<File> _saveStateFile() async {
    final docs = await getApplicationDocumentsDirectory();
    final dir = Directory(
      '${docs.path}${Platform.pathSeparator}qa_roms${Platform.pathSeparator}saves',
    );
    await dir.create(recursive: true);
    final safe = _title.replaceAll(RegExp(r'[\\/:*?"<>|]'), '_');
    final plat = (_system ?? EmuSystem.nes).label.toLowerCase();
    return File('${dir.path}${Platform.pathSeparator}${plat}_$safe.qasave');
  }

  /// Inserts and boots a ROM, or immediately resumes if the exact same ROM is already inserted.
  Future<void> insertOrResume({
    required EmuSystem system,
    required String title,
    required String romPath,
    String? biosPath,
  }) async {
    if (hasCartridge && _romPath == romPath && _system == system) {
      _title = title;
      _error = null;
      await setInPlayerView(true);
      return;
    }

    await ejectCartridge(notify: false);

    _system = system;
    _title = title;
    _romPath = romPath;
    _biosPath = biosPath;
    _error = null;
    _inPlayerView = true;
    _lastTick = Duration.zero;
    _accumMs = 0.0;
    _fpsFrames = 0;
    _fpsDisplay = 60;
    _fpsWindowStart = DateTime.now();
    notifyListeners();

    if (!NativeEmuEngine.isSupported) {
      _error = '当前预览环境不支持原生模拟核心，请在 Android 手机端直接运行';
      notifyListeners();
      return;
    }

    try {
      final romBytes = await File(romPath).readAsBytes();
      Uint8List? biosBytes;
      if (system == EmuSystem.gba) {
        if (biosPath == null || !await File(biosPath).exists()) {
          throw Exception('未找到 gba_bios.bin，请返回游戏库重试下载');
        }
        biosBytes = await File(biosPath).readAsBytes();
      }

      final emu = NativeEmuEngine();
      emu.loadRom(
        system: system,
        romBytes: romBytes,
        biosBytes: biosBytes,
      );
      _emu = emu;

      final saveFile = await _saveStateFile();
      _hasSaveFile = await saveFile.exists();

      await _audio.start(sampleRate: 44100);
      await _audio.setMuted(_muted || !_inPlayerView);
      notifyListeners();
    } catch (e) {
      _error = e.toString().replaceFirst('Exception: ', '');
      notifyListeners();
    }
  }

  /// Marks whether the fullscreen landscape player view is active.
  /// When suspended (`inView == false`), the cartridge stays alive at its exact frame
  /// with audio cleanly muted so the user can chat or use QuickAgent and jump right back.
  Future<void> setInPlayerView(bool inView) async {
    _inPlayerView = inView;
    if (!inView) {
      _emu?.setButtons(0);
    } else {
      _lastTick = Duration.zero;
      _accumMs = 0.0;
    }
    await _audio.setMuted(_muted || !inView);
    notifyListeners();
  }

  void setButtons(int mask) {
    _emu?.setButtons(mask);
  }

  Future<void> setAudioSilenced(bool silenced) async {
    await _audio.setMuted(_muted || silenced || !_inPlayerView);
  }

  void stepTick(Duration elapsed, {required bool paused}) {
    if (paused || !_inPlayerView || _emu == null || !_emu!.isLoaded) {
      _lastTick = elapsed;
      return;
    }
    if (_lastTick == Duration.zero) {
      _lastTick = elapsed;
    }
    final dtMs = (elapsed - _lastTick).inMicroseconds / 1000.0;
    _lastTick = elapsed;
    _accumMs = (_accumMs + dtMs.clamp(0.0, 50.0)).clamp(0.0, 40.0);

    const frameMs = 1000.0 / 60.0;
    EmuFrameData? latestFrame;
    int steps = 0;
    while (_accumMs >= frameMs && steps < 2) {
      _accumMs -= frameMs;
      final frame = _emu!.stepFrame();
      if (frame != null) {
        latestFrame = frame;
        if (!_muted && frame.pcmBytes.isNotEmpty) {
          _audio.writePcm(frame.pcmBytes);
        }
        _fpsFrames++;
      }
      steps++;
    }

    final now = DateTime.now();
    final winMs = now.difference(_fpsWindowStart).inMilliseconds;
    if (winMs >= 1000) {
      final fps = (_fpsFrames * 1000 / winMs).round();
      _fpsFrames = 0;
      _fpsWindowStart = now;
      if (fps != _fpsDisplay) {
        _fpsDisplay = fps;
      }
    }

    if (latestFrame != null && !_decodingFrame) {
      _decodingFrame = true;
      final f = latestFrame;
      ui.decodeImageFromPixels(
        f.rgba,
        f.width,
        f.height,
        ui.PixelFormat.rgba8888,
        (ui.Image img) {
          _decodingFrame = false;
          if (!hasCartridge) {
            img.dispose();
            return;
          }
          final prev = _frameImage;
          _frameImage = img;
          notifyListeners();
          prev?.dispose();
        },
      );
    }
  }

  Future<String> saveState() async {
    final emu = _emu;
    if (emu == null || !emu.isLoaded) throw Exception('未加载游戏');
    final bytes = emu.saveState();
    final f = await _saveStateFile();
    await f.writeAsBytes(bytes, flush: true);
    _hasSaveFile = true;
    notifyListeners();
    return '即时存档已保存 (${(bytes.length / 1024).toStringAsFixed(0)} KB)';
  }

  Future<String> loadState() async {
    final emu = _emu;
    if (emu == null || !emu.isLoaded) throw Exception('未加载游戏');
    final f = await _saveStateFile();
    if (!await f.exists()) {
      throw Exception('还没有存档，先点「存」吧');
    }
    final bytes = await f.readAsBytes();
    emu.loadState(bytes);
    return '已读取即时存档';
  }

  void reset() {
    _emu?.reset();
  }

  Future<bool> toggleMute() async {
    _muted = !_muted;
    await _audio.setMuted(_muted || !_inPlayerView);
    notifyListeners();
    return _muted;
  }

  /// Explicitly ejects the game cartridge (拔卡退出), freeing native emulator memory.
  Future<void> ejectCartridge({bool notify = true}) async {
    _inPlayerView = false;
    await _audio.stop();
    _emu?.dispose();
    _emu = null;
    _frameImage?.dispose();
    _frameImage = null;
    _decodingFrame = false;
    _system = null;
    _title = '';
    _romPath = '';
    _biosPath = null;
    _hasSaveFile = false;
    _error = null;
    if (notify) notifyListeners();
  }

  @override
  void dispose() {
    _audio.stop();
    _emu?.dispose();
    _emu = null;
    _frameImage?.dispose();
    _frameImage = null;
    super.dispose();
  }
}
