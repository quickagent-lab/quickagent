import 'dart:convert';
import 'dart:ffi' as ffi;
import 'dart:io';
import 'dart:typed_data';

import 'package:ffi/ffi.dart';

import 'emu_engine_types.dart';

export 'emu_engine_types.dart';

typedef _CreateNative = ffi.Pointer<ffi.Void> Function();
typedef _CreateDart = ffi.Pointer<ffi.Void> Function();

typedef _DestroyNative = ffi.Void Function(ffi.Pointer<ffi.Void>);
typedef _DestroyDart = void Function(ffi.Pointer<ffi.Void>);

typedef _LoadRomNative = ffi.Int32 Function(
  ffi.Pointer<ffi.Void> handle,
  ffi.Int32 systemHint,
  ffi.Pointer<ffi.Uint8> romPtr,
  ffi.Int32 romLen,
  ffi.Pointer<ffi.Uint8> biosPtr,
  ffi.Int32 biosLen,
  ffi.Pointer<ffi.Uint8> errBuf,
  ffi.Int32 errCap,
);
typedef _LoadRomDart = int Function(
  ffi.Pointer<ffi.Void> handle,
  int systemHint,
  ffi.Pointer<ffi.Uint8> romPtr,
  int romLen,
  ffi.Pointer<ffi.Uint8> biosPtr,
  int biosLen,
  ffi.Pointer<ffi.Uint8> errBuf,
  int errCap,
);

typedef _DimNative = ffi.Int32 Function(ffi.Pointer<ffi.Void>);
typedef _DimDart = int Function(ffi.Pointer<ffi.Void>);

typedef _SetButtonsNative = ffi.Void Function(
    ffi.Pointer<ffi.Void>, ffi.Uint32);
typedef _SetButtonsDart = void Function(ffi.Pointer<ffi.Void>, int);

typedef _ResetNative = ffi.Void Function(ffi.Pointer<ffi.Void>);
typedef _ResetDart = void Function(ffi.Pointer<ffi.Void>);

typedef _StepFrameNative = ffi.Int32 Function(
  ffi.Pointer<ffi.Void> handle,
  ffi.Pointer<ffi.Uint8> rgbaOut,
  ffi.Int32 rgbaCap,
  ffi.Pointer<ffi.Int16> pcmOut,
  ffi.Int32 pcmCap,
);
typedef _StepFrameDart = int Function(
  ffi.Pointer<ffi.Void> handle,
  ffi.Pointer<ffi.Uint8> rgbaOut,
  int rgbaCap,
  ffi.Pointer<ffi.Int16> pcmOut,
  int pcmCap,
);

typedef _SaveStateNative = ffi.Int32 Function(
  ffi.Pointer<ffi.Void> handle,
  ffi.Pointer<ffi.Uint8> outBuf,
  ffi.Int32 outCap,
);
typedef _SaveStateDart = int Function(
  ffi.Pointer<ffi.Void> handle,
  ffi.Pointer<ffi.Uint8> outBuf,
  int outCap,
);

typedef _LoadStateNative = ffi.Int32 Function(
  ffi.Pointer<ffi.Void> handle,
  ffi.Pointer<ffi.Uint8> inBuf,
  ffi.Int32 inLen,
);
typedef _LoadStateDart = int Function(
  ffi.Pointer<ffi.Void> handle,
  ffi.Pointer<ffi.Uint8> inBuf,
  int inLen,
);

/// Android `dart:ffi` binding to `libqa_emu.so` (`crates/qa-mobile-emu`).
/// Pre-allocates frame & PCM native scratch buffers for zero-churn 60fps stepping.
class NativeEmuEngine {
  static const int _maxRgbaBytes = 256 * 240 * 4;
  static const int _maxPcmSamples = 4096;

  static ffi.DynamicLibrary? _cachedLib;

  static bool get isSupported => Platform.isAndroid;

  static ffi.DynamicLibrary _openLib() {
    if (_cachedLib != null) return _cachedLib!;
    if (!Platform.isAndroid) {
      throw UnsupportedError('原生模拟器核心仅支持 Android ARM64');
    }
    _cachedLib = ffi.DynamicLibrary.open('libqa_emu.so');
    return _cachedLib!;
  }

  late final _CreateDart _create;
  late final _DestroyDart _destroy;
  late final _LoadRomDart _loadRom;
  late final _DimDart _width;
  late final _DimDart _height;
  late final _SetButtonsDart _setButtons;
  late final _SetButtonsDart _setButtonsP2;
  late final _ResetDart _reset;
  late final _StepFrameDart _stepFrame;
  late final _SaveStateDart _saveState;
  late final _LoadStateDart _loadState;

  ffi.Pointer<ffi.Void> _handle = ffi.nullptr;
  ffi.Pointer<ffi.Uint8> _rgbaBuf = ffi.nullptr;
  ffi.Pointer<ffi.Int16> _pcmBuf = ffi.nullptr;

  int _w = 0;
  int _h = 0;
  bool _loaded = false;
  bool _disposed = false;

  NativeEmuEngine() {
    final lib = _openLib();
    _create = lib.lookupFunction<_CreateNative, _CreateDart>('qa_emu_create');
    _destroy =
        lib.lookupFunction<_DestroyNative, _DestroyDart>('qa_emu_destroy');
    _loadRom =
        lib.lookupFunction<_LoadRomNative, _LoadRomDart>('qa_emu_load_rom');
    _width = lib.lookupFunction<_DimNative, _DimDart>('qa_emu_width');
    _height = lib.lookupFunction<_DimNative, _DimDart>('qa_emu_height');
    _setButtons = lib.lookupFunction<_SetButtonsNative, _SetButtonsDart>(
        'qa_emu_set_buttons');
    _setButtonsP2 = lib.lookupFunction<_SetButtonsNative, _SetButtonsDart>(
        'qa_emu_set_buttons_p2');
    _reset = lib.lookupFunction<_ResetNative, _ResetDart>('qa_emu_reset');
    _stepFrame = lib
        .lookupFunction<_StepFrameNative, _StepFrameDart>('qa_emu_step_frame');
    _saveState = lib
        .lookupFunction<_SaveStateNative, _SaveStateDart>('qa_emu_save_state');
    _loadState = lib
        .lookupFunction<_LoadStateNative, _LoadStateDart>('qa_emu_load_state');

    _handle = _create();
    if (_handle == ffi.nullptr) {
      throw StateError('无法初始化原生模拟器核心');
    }
    _rgbaBuf = calloc<ffi.Uint8>(_maxRgbaBytes);
    _pcmBuf = calloc<ffi.Int16>(_maxPcmSamples);
  }

  int get width => _w;
  int get height => _h;
  bool get isLoaded => _loaded && !_disposed;

  void loadRom({
    required EmuSystem system,
    required Uint8List romBytes,
    Uint8List? biosBytes,
  }) {
    if (_disposed) throw StateError('模拟器已释放');
    final romPtr = calloc<ffi.Uint8>(romBytes.length);
    romPtr.asTypedList(romBytes.length).setAll(0, romBytes);

    ffi.Pointer<ffi.Uint8> biosPtr = ffi.nullptr;
    int biosLen = 0;
    if (biosBytes != null && biosBytes.isNotEmpty) {
      biosLen = biosBytes.length;
      biosPtr = calloc<ffi.Uint8>(biosLen);
      biosPtr.asTypedList(biosLen).setAll(0, biosBytes);
    }

    const errCap = 512;
    final errPtr = calloc<ffi.Uint8>(errCap);

    try {
      final rc = _loadRom(
        _handle,
        system.nativeCode,
        romPtr,
        romBytes.length,
        biosPtr,
        biosLen,
        errPtr,
        errCap,
      );
      if (rc != 0) {
        final raw = errPtr.asTypedList(errCap);
        final zeroIdx = raw.indexOf(0);
        final msg = utf8.decode(
          zeroIdx >= 0 ? raw.sublist(0, zeroIdx) : raw,
          allowMalformed: true,
        );
        throw Exception(msg.isNotEmpty ? msg : '载入卡带失败（code=$rc）');
      }
      _w = _width(_handle);
      _h = _height(_handle);
      _loaded = _w > 0 && _h > 0;
    } finally {
      calloc.free(romPtr);
      if (biosPtr != ffi.nullptr) calloc.free(biosPtr);
      calloc.free(errPtr);
    }
  }

  void setButtons(int mask) {
    if (!_disposed && _handle != ffi.nullptr) {
      _setButtons(_handle, mask);
    }
  }

  void setButtonsP2(int mask) {
    if (!_disposed && _handle != ffi.nullptr) {
      _setButtonsP2(_handle, mask);
    }
  }

  EmuFrameData? stepFrame() {
    if (!isLoaded) return null;
    final rgbaNeed = _w * _h * 4;
    if (rgbaNeed <= 0 || rgbaNeed > _maxRgbaBytes) return null;

    final samples = _stepFrame(
      _handle,
      _rgbaBuf,
      rgbaNeed,
      _pcmBuf,
      _maxPcmSamples,
    );
    if (samples < 0) return null;

    // Copy into Dart-owned buffers so ui.decodeImageFromPixels and AudioTrack
    // can safely read them across async frames.
    final rgbaCopy = Uint8List.fromList(_rgbaBuf.asTypedList(rgbaNeed));
    final pcmByteLen = samples * 2;
    final pcmCopy = pcmByteLen > 0
        ? Uint8List.fromList(
            _pcmBuf.cast<ffi.Uint8>().asTypedList(pcmByteLen),
          )
        : Uint8List(0);

    return EmuFrameData(
      rgba: rgbaCopy,
      pcmBytes: pcmCopy,
      width: _w,
      height: _h,
    );
  }

  void reset() {
    if (isLoaded) {
      _reset(_handle);
    }
  }

  Uint8List saveState() {
    if (!isLoaded) throw StateError('未加载游戏');
    // Query exact size first.
    final needed = _saveState(_handle, ffi.nullptr, 0);
    if (needed <= 0) {
      throw Exception('生成即时存档失败');
    }
    final buf = calloc<ffi.Uint8>(needed + 64);
    try {
      final written = _saveState(_handle, buf, needed + 64);
      if (written <= 0) {
        throw Exception('写入即时存档失败（code=$written）');
      }
      return Uint8List.fromList(buf.asTypedList(written));
    } finally {
      calloc.free(buf);
    }
  }

  void loadState(Uint8List data) {
    if (!isLoaded) throw StateError('未加载游戏');
    if (data.isEmpty) throw Exception('存档文件为空');
    final ptr = calloc<ffi.Uint8>(data.length);
    try {
      ptr.asTypedList(data.length).setAll(0, data);
      final rc = _loadState(_handle, ptr, data.length);
      if (rc != 0) {
        throw Exception('读取即时存档失败（可能与当前 ROM 不匹配）');
      }
    } finally {
      calloc.free(ptr);
    }
  }

  void dispose() {
    if (_disposed) return;
    _disposed = true;
    _loaded = false;
    if (_handle != ffi.nullptr) {
      _destroy(_handle);
      _handle = ffi.nullptr;
    }
    if (_rgbaBuf != ffi.nullptr) {
      calloc.free(_rgbaBuf);
      _rgbaBuf = ffi.nullptr;
    }
    if (_pcmBuf != ffi.nullptr) {
      calloc.free(_pcmBuf);
      _pcmBuf = ffi.nullptr;
    }
  }
}
