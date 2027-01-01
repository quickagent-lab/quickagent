import 'dart:typed_data';

import 'emu_engine_types.dart';

export 'emu_engine_types.dart';

/// Web/non-FFI stub so Flutter Web preview & tests compile cleanly.
class NativeEmuEngine {
  static bool get isSupported => false;

  int get width => 0;
  int get height => 0;
  bool get isLoaded => false;

  void loadRom({
    required EmuSystem system,
    required Uint8List romBytes,
    Uint8List? biosBytes,
  }) {
    throw UnsupportedError('Web 预览不支持原生模拟器核心，请在 Android 真机运行');
  }

  void setButtons(int mask) {}

  void setButtonsP2(int mask) {}

  EmuFrameData? stepFrame() => null;

  void reset() {}

  Uint8List saveState() => throw UnsupportedError('当前平台不支持即时存档');

  void loadState(Uint8List data) => throw UnsupportedError('当前平台不支持读取存档');

  void dispose() {}
}
