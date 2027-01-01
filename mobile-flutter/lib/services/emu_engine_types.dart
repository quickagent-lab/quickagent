import 'dart:typed_data';

enum EmuSystem {
  nes(1, 'NES', 256, 240),
  gba(2, 'GBA', 240, 160);

  final int nativeCode;
  final String label;
  final int defaultWidth;
  final int defaultHeight;

  const EmuSystem(
    this.nativeCode,
    this.label,
    this.defaultWidth,
    this.defaultHeight,
  );

  static EmuSystem fromPlatform(String platform) =>
      platform.toLowerCase() == 'gba' ? EmuSystem.gba : EmuSystem.nes;
}

/// Button bitmask shared identically with `crates/qa-mobile-emu/src/lib.rs`.
abstract final class EmuButtons {
  static const int a = 1 << 0;
  static const int b = 1 << 1;
  static const int select = 1 << 2;
  static const int start = 1 << 3;
  static const int up = 1 << 4;
  static const int down = 1 << 5;
  static const int left = 1 << 6;
  static const int right = 1 << 7;
  static const int l = 1 << 8;
  static const int r = 1 << 9;
  static const int turboA = 1 << 10;
  static const int turboB = 1 << 11;
}

class EmuFrameData {
  final Uint8List rgba;
  final Uint8List pcmBytes;
  final int width;
  final int height;

  const EmuFrameData({
    required this.rgba,
    required this.pcmBytes,
    required this.width,
    required this.height,
  });
}
