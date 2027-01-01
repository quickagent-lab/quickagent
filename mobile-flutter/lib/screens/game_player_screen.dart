import 'dart:async';
import 'dart:io';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:path_provider/path_provider.dart';

import '../services/emu_audio.dart';
import '../services/emu_engine.dart';
import '../theme/paper_tone.dart';

/// Full-speed 60fps NES / GBA handheld player with multi-touch virtual controls,
/// portrait handheld & landscape fullscreen layouts, low-latency audio, and SL save states.
class GamePlayerScreen extends StatefulWidget {
  final PaperPalette palette;
  final EmuSystem system;
  final String title;
  final String romPath;
  final String? biosPath;

  const GamePlayerScreen({
    super.key,
    required this.palette,
    required this.system,
    required this.title,
    required this.romPath,
    this.biosPath,
  });

  @override
  State<GamePlayerScreen> createState() => _GamePlayerScreenState();
}

class _GamePlayerScreenState extends State<GamePlayerScreen>
    with SingleTickerProviderStateMixin, WidgetsBindingObserver {
  final EmuAudioService _audio = EmuAudioService();
  NativeEmuEngine? _emu;
  Ticker? _ticker;

  ui.Image? _frameImage;
  bool _decodingFrame = false;
  bool _paused = false;
  bool _muted = false;
  bool _hasSaveFile = false;
  String? _error;
  String? _toast;
  Timer? _toastTimer;

  // Frame pacing (60.0 fps) & FPS counter
  Duration _lastTick = Duration.zero;
  double _accumMs = 0.0;
  int _fpsFrames = 0;
  int _fpsDisplay = 60;
  DateTime _fpsWindowStart = DateTime.now();

  // Multi-touch input masks separated by control zone so fingers never conflict
  int _dpadMask = 0;
  int _actionMask = 0;
  int _shoulderMask = 0;
  int _systemMask = 0;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    if (!kIsWeb) {
      SystemChrome.setPreferredOrientations([
        DeviceOrientation.landscapeLeft,
        DeviceOrientation.landscapeRight,
      ]);
      SystemChrome.setEnabledSystemUIMode(SystemUiMode.immersiveSticky);
    }
    _bootEmulator();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.paused ||
        state == AppLifecycleState.inactive) {
      _paused = true;
      _audio.setMuted(true);
    } else if (state == AppLifecycleState.resumed) {
      _paused = false;
      _lastTick = Duration.zero;
      _accumMs = 0;
      _audio.setMuted(_muted);
    }
  }

  Future<File> _saveStateFile() async {
    final docs = await getApplicationDocumentsDirectory();
    final dir = Directory(
      '${docs.path}${Platform.pathSeparator}qa_roms${Platform.pathSeparator}saves',
    );
    await dir.create(recursive: true);
    final safe = widget.title.replaceAll(RegExp(r'[\\/:*?"<>|]'), '_');
    return File(
      '${dir.path}${Platform.pathSeparator}${widget.system.label.toLowerCase()}_$safe.qasave',
    );
  }

  Future<void> _bootEmulator() async {
    if (!NativeEmuEngine.isSupported) {
      setState(() {
        _error = '当前预览环境不支持原生模拟核心，请在 Android 手机端直接运行';
      });
      return;
    }

    try {
      final romBytes = await File(widget.romPath).readAsBytes();
      Uint8List? biosBytes;
      if (widget.system == EmuSystem.gba) {
        if (widget.biosPath == null || !await File(widget.biosPath!).exists()) {
          throw Exception('未找到 gba_bios.bin，请返回游戏库重试下载');
        }
        biosBytes = await File(widget.biosPath!).readAsBytes();
      }

      final emu = NativeEmuEngine();
      emu.loadRom(
        system: widget.system,
        romBytes: romBytes,
        biosBytes: biosBytes,
      );
      _emu = emu;

      final saveFile = await _saveStateFile();
      final exists = await saveFile.exists();

      await _audio.start(sampleRate: 44100);

      if (!mounted) {
        emu.dispose();
        await _audio.stop();
        return;
      }

      setState(() {
        _hasSaveFile = exists;
      });

      _ticker = createTicker(_onTick)..start();
    } catch (e) {
      if (mounted) {
        setState(() {
          _error = e.toString().replaceFirst('Exception: ', '');
        });
      }
    }
  }

  void _syncButtons() {
    final combined = _dpadMask | _actionMask | _shoulderMask | _systemMask;
    _emu?.setButtons(combined);
  }

  void _onTick(Duration elapsed) {
    if (_paused || _emu == null || !_emu!.isLoaded) {
      _lastTick = elapsed;
      return;
    }
    if (_lastTick == Duration.zero) {
      _lastTick = elapsed;
    }
    final dtMs = (elapsed - _lastTick).inMicroseconds / 1000.0;
    _lastTick = elapsed;

    // Clamp spikes (e.g. orientation switch or GC pause) so emulation never spirals.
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
      if (mounted && fps != _fpsDisplay) {
        setState(() => _fpsDisplay = fps);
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
          if (!mounted) {
            img.dispose();
            return;
          }
          final prev = _frameImage;
          setState(() {
            _frameImage = img;
          });
          prev?.dispose();
        },
      );
    }
  }

  void _showToast(String msg) {
    _toastTimer?.cancel();
    setState(() => _toast = msg);
    _toastTimer = Timer(const Duration(milliseconds: 1600), () {
      if (mounted) setState(() => _toast = null);
    });
  }

  Future<void> _saveState() async {
    final emu = _emu;
    if (emu == null || !emu.isLoaded) return;
    try {
      final bytes = emu.saveState();
      final f = await _saveStateFile();
      await f.writeAsBytes(bytes, flush: true);
      HapticFeedback.mediumImpact();
      setState(() => _hasSaveFile = true);
      _showToast('即时存档已保存 (${(bytes.length / 1024).toStringAsFixed(0)} KB)');
    } catch (e) {
      _showToast('存盘失败：${e.toString().replaceFirst('Exception: ', '')}');
    }
  }

  Future<void> _loadState() async {
    final emu = _emu;
    if (emu == null || !emu.isLoaded) return;
    try {
      final f = await _saveStateFile();
      if (!await f.exists()) {
        _showToast('还没有存档，先点「存盘」吧');
        return;
      }
      final bytes = await f.readAsBytes();
      emu.loadState(bytes);
      HapticFeedback.mediumImpact();
      _showToast('已读取即时存档');
    } catch (e) {
      _showToast('读盘失败：${e.toString().replaceFirst('Exception: ', '')}');
    }
  }

  void _resetGame() {
    _emu?.reset();
    HapticFeedback.mediumImpact();
    _showToast('已重启卡带');
  }

  Future<void> _toggleMute() async {
    final next = !_muted;
    setState(() => _muted = next);
    await _audio.setMuted(next);
    _showToast(next ? '已静音' : '已开启声音');
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _toastTimer?.cancel();
    _ticker?.stop();
    _ticker?.dispose();
    _audio.stop();
    _emu?.dispose();
    _frameImage?.dispose();
    if (!kIsWeb) {
      SystemChrome.setPreferredOrientations([
        DeviceOrientation.portraitUp,
      ]);
      SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge);
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return _buildLandscapePlayer(context);
  }

  Widget _buildScreenCanvas({bool fillDark = false}) {
    final aspect = widget.system == EmuSystem.gba ? 3.0 / 2.0 : 256.0 / 240.0;
    return AspectRatio(
      aspectRatio: aspect,
      child: Container(
        decoration: BoxDecoration(
          color: const Color(0xFF0E1116),
          borderRadius: BorderRadius.circular(fillDark ? 6 : 16),
        ),
        clipBehavior: Clip.antiAlias,
        child: _error != null
            ? Center(
                child: Padding(
                  padding: const EdgeInsets.all(20),
                  child: Text(
                    _error!,
                    textAlign: TextAlign.center,
                    style: const TextStyle(color: Colors.white70, fontSize: 13),
                  ),
                ),
              )
            : _frameImage == null
                ? const Center(
                    child: SizedBox(
                      width: 24,
                      height: 24,
                      child: CircularProgressIndicator(
                        strokeWidth: 2.2,
                        color: Color(0xFF34D399),
                      ),
                    ),
                  )
                : RawImage(
                    image: _frameImage,
                    fit: BoxFit.contain,
                    filterQuality: FilterQuality.none,
                  ),
      ),
    );
  }

  Widget _buildLandscapePlayer(BuildContext context) {
    final p = widget.palette;
    final isGba = widget.system == EmuSystem.gba;
    final aspect = isGba ? 3.0 / 2.0 : 256.0 / 240.0;

    return Scaffold(
      backgroundColor: const Color(0xFF0E1218),
      body: SafeArea(
        top: false,
        bottom: false,
        child: LayoutBuilder(
          builder: (context, constraints) {
            final totalW = constraints.maxWidth;
            final totalH = constraints.maxHeight;
            // Reserve left & right dedicated handheld grip columns so ZERO buttons
            // ever overlap the center game screen!
            final idealScreenW = (totalH - 12).clamp(200.0, totalH) * aspect;
            final sideW = ((totalW - idealScreenW) / 2).clamp(164.0, 232.0);
            final dpadSize = (sideW - 18).clamp(138.0, 166.0);

            return Stack(
              children: [
                Row(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    // ── LEFT GRIP: Exit, FPS, GBA L, D-Pad, SELECT ──
                    SizedBox(
                      width: sideW,
                      child: Padding(
                        padding: const EdgeInsets.fromLTRB(10, 10, 6, 10),
                        child: Column(
                          children: [
                            Row(
                              children: [
                                _OverlayPill(
                                  icon: Icons.chevron_left_rounded,
                                  label: '退出',
                                  onTap: () => Navigator.of(context).pop(),
                                ),
                                const SizedBox(width: 6),
                                Flexible(
                                  child: _OverlayPill(
                                    label:
                                        '${widget.system.label} $_fpsDisplay',
                                    onTap: null,
                                  ),
                                ),
                              ],
                            ),
                            if (isGba) ...[
                              const SizedBox(height: 8),
                              Align(
                                alignment: Alignment.centerLeft,
                                child: _MultiTouchHoldButton(
                                  palette: p,
                                  label: 'L',
                                  width: (sideW - 24).clamp(90.0, 132.0),
                                  height: 34,
                                  radius: 12,
                                  translucent: true,
                                  onChanged: (down) {
                                    _shoulderMask = down
                                        ? (_shoulderMask | EmuButtons.l)
                                        : (_shoulderMask & ~EmuButtons.l);
                                    _syncButtons();
                                  },
                                ),
                              ),
                            ],
                            Expanded(
                              child: Center(
                                child: _MultiTouchDpad(
                                  palette: p,
                                  size: dpadSize,
                                  translucent: true,
                                  onMaskChanged: (mask) {
                                    if (mask != _dpadMask) {
                                      _dpadMask = mask;
                                      _syncButtons();
                                    }
                                  },
                                ),
                              ),
                            ),
                            Row(
                              mainAxisAlignment: MainAxisAlignment.center,
                              children: [
                                _MultiTouchHoldButton(
                                  palette: p,
                                  label: 'SELECT',
                                  width: 76,
                                  height: 28,
                                  radius: 999,
                                  fontSize: 10,
                                  translucent: true,
                                  onChanged: (down) {
                                    _systemMask = down
                                        ? (_systemMask | EmuButtons.select)
                                        : (_systemMask & ~EmuButtons.select);
                                    _syncButtons();
                                  },
                                ),
                                const SizedBox(width: 8),
                                _OverlayPill(
                                  icon: Icons.refresh_rounded,
                                  onTap: _resetGame,
                                ),
                              ],
                            ),
                          ],
                        ),
                      ),
                    ),

                    // ── CENTER: 100% UNOBSTRUCTED FULL-HEIGHT GAME SCREEN ──
                    Expanded(
                      child: Padding(
                        padding: const EdgeInsets.symmetric(
                          vertical: 6,
                          horizontal: 2,
                        ),
                        child: Center(
                          child: _buildScreenCanvas(fillDark: true),
                        ),
                      ),
                    ),

                    // ── RIGHT GRIP: SL/Mute/Portrait, GBA R, TB/TA/B/A, START ──
                    SizedBox(
                      width: sideW,
                      child: Padding(
                        padding: const EdgeInsets.fromLTRB(6, 10, 10, 10),
                        child: Column(
                          children: [
                            Wrap(
                              spacing: 6,
                              runSpacing: 5,
                              alignment: WrapAlignment.end,
                              children: [
                                _OverlayPill(
                                  label: '存盘',
                                  onTap: _saveState,
                                ),
                                _OverlayPill(
                                  label: '读盘',
                                  highlighted: _hasSaveFile,
                                  onTap: _loadState,
                                ),
                                _OverlayPill(
                                  icon: _muted
                                      ? Icons.volume_off_rounded
                                      : Icons.volume_up_rounded,
                                  onTap: _toggleMute,
                                ),
                              ],
                            ),
                            if (isGba) ...[
                              const SizedBox(height: 8),
                              Align(
                                alignment: Alignment.centerRight,
                                child: _MultiTouchHoldButton(
                                  palette: p,
                                  label: 'R',
                                  width: (sideW - 24).clamp(90.0, 132.0),
                                  height: 34,
                                  radius: 12,
                                  translucent: true,
                                  onChanged: (down) {
                                    _shoulderMask = down
                                        ? (_shoulderMask | EmuButtons.r)
                                        : (_shoulderMask & ~EmuButtons.r);
                                    _syncButtons();
                                  },
                                ),
                              ),
                            ],
                            Expanded(
                              child: Center(
                                child: FittedBox(
                                  fit: BoxFit.scaleDown,
                                  child: _MultiTouchActionPad(
                                    palette: p,
                                    compact: true,
                                    translucent: true,
                                    onMaskChanged: (mask) {
                                      if (mask != _actionMask) {
                                        _actionMask = mask;
                                        _syncButtons();
                                      }
                                    },
                                  ),
                                ),
                              ),
                            ),
                            Center(
                              child: _MultiTouchHoldButton(
                                palette: p,
                                label: 'START',
                                width: 84,
                                height: 28,
                                radius: 999,
                                fontSize: 10.5,
                                translucent: true,
                                onChanged: (down) {
                                  _systemMask = down
                                      ? (_systemMask | EmuButtons.start)
                                      : (_systemMask & ~EmuButtons.start);
                                  _syncButtons();
                                },
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ],
                ),
                if (_toast != null)
                  Positioned(
                    top: 14,
                    left: 0,
                    right: 0,
                    child: Center(
                      child: Container(
                        padding: const EdgeInsets.symmetric(
                            horizontal: 14, vertical: 6),
                        decoration: BoxDecoration(
                          color: Colors.black.withValues(alpha: 0.8),
                          borderRadius: BorderRadius.circular(999),
                        ),
                        child: Text(
                          _toast!,
                          style: const TextStyle(
                              color: Colors.white, fontSize: 12),
                        ),
                      ),
                    ),
                  ),
              ],
            );
          },
        ),
      ),
    );
  }
}

/// 8-way multi-touch D-Pad using raw `Listener` (zero gesture-arena latency).
class _MultiTouchDpad extends StatefulWidget {
  final PaperPalette palette;
  final double size;
  final bool translucent;
  final ValueChanged<int> onMaskChanged;

  const _MultiTouchDpad({
    required this.palette,
    required this.size,
    this.translucent = false,
    required this.onMaskChanged,
  });

  @override
  State<_MultiTouchDpad> createState() => _MultiTouchDpadState();
}

class _MultiTouchDpadState extends State<_MultiTouchDpad> {
  final Map<int, Offset> _pointers = {};
  int _mask = 0;

  int _computeMask() {
    if (_pointers.isEmpty) return 0;
    final half = widget.size / 2;
    int mask = 0;
    for (final pos in _pointers.values) {
      final dx = pos.dx - half;
      final dy = pos.dy - half;
      final dist = math.sqrt(dx * dx + dy * dy);
      if (dist < widget.size * 0.11) continue;
      // 8-way angle sectors (67.5° per cardinal with clean diagonal overlap)
      final angle = math.atan2(dy, dx) * 180 / math.pi;
      if (angle >= -67.5 && angle <= 67.5) mask |= EmuButtons.right;
      if (angle >= 22.5 && angle <= 157.5) mask |= EmuButtons.down;
      if (angle >= 112.5 || angle <= -112.5) mask |= EmuButtons.left;
      if (angle >= -157.5 && angle <= -22.5) mask |= EmuButtons.up;
    }
    return mask;
  }

  void _update() {
    final next = _computeMask();
    if (next != _mask) {
      if ((next & ~_mask) != 0) {
        HapticFeedback.selectionClick();
      }
      setState(() => _mask = next);
      widget.onMaskChanged(next);
    }
  }

  @override
  Widget build(BuildContext context) {
    final p = widget.palette;
    final s = widget.size;
    final arm = s * 0.34;
    final bg = widget.translucent
        ? Colors.white.withValues(alpha: 0.14)
        : p.bgPaper;
    final activeBg = widget.translucent
        ? const Color(0xFF34D399).withValues(alpha: 0.55)
        : p.brandMist;
    final iconColor = widget.translucent ? Colors.white70 : p.ink2;
    final activeIcon = widget.translucent ? Colors.white : p.brandDeep;

    Widget dirCell(int bit, IconData icon, Alignment align) {
      final on = (_mask & bit) != 0;
      return Align(
        alignment: align,
        child: Container(
          width: arm,
          height: arm,
          decoration: BoxDecoration(
            color: on ? activeBg : Colors.transparent,
            borderRadius: BorderRadius.circular(14),
          ),
          child: Icon(icon, size: 22, color: on ? activeIcon : iconColor),
        ),
      );
    }

    return Listener(
      behavior: HitTestBehavior.opaque,
      onPointerDown: (e) {
        _pointers[e.pointer] = e.localPosition;
        _update();
      },
      onPointerMove: (e) {
        _pointers[e.pointer] = e.localPosition;
        _update();
      },
      onPointerUp: (e) {
        _pointers.remove(e.pointer);
        _update();
      },
      onPointerCancel: (e) {
        _pointers.remove(e.pointer);
        _update();
      },
      child: SizedBox(
        width: s,
        height: s,
        child: Stack(
          alignment: Alignment.center,
          children: [
            // Soft circular base shadow
            Container(
              width: s * 0.94,
              height: s * 0.94,
              decoration: BoxDecoration(
                color: bg,
                shape: BoxShape.circle,
                boxShadow: widget.translucent ? null : p.cardShadow,
              ),
            ),
            // Cross bars
            Container(
              width: arm,
              height: s * 0.86,
              decoration: BoxDecoration(
                color: widget.translucent
                    ? Colors.white.withValues(alpha: 0.14)
                    : p.bgTint,
                borderRadius: BorderRadius.circular(14),
              ),
            ),
            Container(
              width: s * 0.86,
              height: arm,
              decoration: BoxDecoration(
                color: widget.translucent
                    ? Colors.white.withValues(alpha: 0.14)
                    : p.bgTint,
                borderRadius: BorderRadius.circular(14),
              ),
            ),
            dirCell(EmuButtons.up, Icons.keyboard_arrow_up_rounded,
                Alignment.topCenter),
            dirCell(EmuButtons.down, Icons.keyboard_arrow_down_rounded,
                Alignment.bottomCenter),
            dirCell(EmuButtons.left, Icons.keyboard_arrow_left_rounded,
                Alignment.centerLeft),
            dirCell(EmuButtons.right, Icons.keyboard_arrow_right_rounded,
                Alignment.centerRight),
            // Center dimple
            Container(
              width: 18,
              height: 18,
              decoration: BoxDecoration(
                color: widget.translucent
                    ? Colors.white.withValues(alpha: 0.2)
                    : p.bgPaper,
                shape: BoxShape.circle,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// Multi-touch Action cluster (B, A, plus Turbo TB / TA) allowing sliding or dual-pressing B+A simultaneously.
class _MultiTouchActionPad extends StatefulWidget {
  final PaperPalette palette;
  final bool compact;
  final bool translucent;
  final ValueChanged<int> onMaskChanged;

  const _MultiTouchActionPad({
    required this.palette,
    required this.compact,
    this.translucent = false,
    required this.onMaskChanged,
  });

  @override
  State<_MultiTouchActionPad> createState() => _MultiTouchActionPadState();
}

class _MultiTouchActionPadState extends State<_MultiTouchActionPad> {
  final Map<int, Offset> _pointers = {};
  int _mask = 0;

  double get _w => widget.compact ? 164 : 172;
  double get _h => widget.compact ? 148 : 156;

  // Centers & radii for B, A, TB, TA
  List<({int bit, String label, Offset center, double radius, bool turbo})>
      get _buttons => [
            (
              bit: EmuButtons.turboB,
              label: 'TB',
              center: Offset(_w * 0.28, _h * 0.26),
              radius: 23,
              turbo: true,
            ),
            (
              bit: EmuButtons.turboA,
              label: 'TA',
              center: Offset(_w * 0.74, _h * 0.18),
              radius: 23,
              turbo: true,
            ),
            (
              bit: EmuButtons.b,
              label: 'B',
              center: Offset(_w * 0.28, _h * 0.72),
              radius: 34,
              turbo: false,
            ),
            (
              bit: EmuButtons.a,
              label: 'A',
              center: Offset(_w * 0.74, _h * 0.58),
              radius: 34,
              turbo: false,
            ),
          ];

  int _computeMask() {
    int mask = 0;
    for (final pos in _pointers.values) {
      for (final b in _buttons) {
        if ((pos - b.center).distance <= b.radius + 11) {
          mask |= b.bit;
        }
      }
    }
    return mask;
  }

  void _update() {
    final next = _computeMask();
    if (next != _mask) {
      if ((next & ~_mask) != 0) {
        HapticFeedback.lightImpact();
      }
      setState(() => _mask = next);
      widget.onMaskChanged(next);
    }
  }

  @override
  Widget build(BuildContext context) {
    final p = widget.palette;
    return Listener(
      behavior: HitTestBehavior.opaque,
      onPointerDown: (e) {
        _pointers[e.pointer] = e.localPosition;
        _update();
      },
      onPointerMove: (e) {
        _pointers[e.pointer] = e.localPosition;
        _update();
      },
      onPointerUp: (e) {
        _pointers.remove(e.pointer);
        _update();
      },
      onPointerCancel: (e) {
        _pointers.remove(e.pointer);
        _update();
      },
      child: SizedBox(
        width: _w,
        height: _h,
        child: Stack(
          children: _buttons.map((b) {
            final on = (_mask & b.bit) != 0;
            final fill = widget.translucent
                ? (on
                    ? (b.bit == EmuButtons.a || b.bit == EmuButtons.turboA
                        ? const Color(0xFF10B981).withValues(alpha: 0.78)
                        : const Color(0xFFF59E0B).withValues(alpha: 0.78))
                    : Colors.white.withValues(alpha: 0.18))
                : (on
                    ? (b.bit == EmuButtons.a || b.bit == EmuButtons.turboA
                        ? p.brand
                        : p.coral)
                    : (b.turbo ? p.bgTint : p.bgPaper));
            final textColor = widget.translucent
                ? Colors.white
                : (on
                    ? Colors.white
                    : (b.bit == EmuButtons.a
                        ? p.brandDeep
                        : (b.bit == EmuButtons.b ? p.coral : p.ink2)));
            return Positioned(
              left: b.center.dx - b.radius,
              top: b.center.dy - b.radius,
              child: AnimatedScale(
                scale: on ? 0.92 : 1.0,
                duration: const Duration(milliseconds: 55),
                child: Container(
                  width: b.radius * 2,
                  height: b.radius * 2,
                  decoration: BoxDecoration(
                    color: fill,
                    shape: BoxShape.circle,
                    boxShadow: widget.translucent || on ? null : p.cardShadow,
                  ),
                  alignment: Alignment.center,
                  child: Text(
                    b.label,
                    style: TextStyle(
                      color: textColor,
                      fontSize: b.turbo ? 12 : 19,
                      fontWeight: FontWeight.w800,
                      letterSpacing: 0.3,
                    ),
                  ),
                ),
              ),
            );
          }).toList(),
        ),
      ),
    );
  }
}

class _MultiTouchHoldButton extends StatefulWidget {
  final PaperPalette palette;
  final String label;
  final double width;
  final double height;
  final double radius;
  final double fontSize;
  final bool translucent;
  final ValueChanged<bool> onChanged;

  const _MultiTouchHoldButton({
    required this.palette,
    required this.label,
    required this.width,
    required this.height,
    required this.radius,
    this.fontSize = 12,
    this.translucent = false,
    required this.onChanged,
  });

  @override
  State<_MultiTouchHoldButton> createState() => _MultiTouchHoldButtonState();
}

class _MultiTouchHoldButtonState extends State<_MultiTouchHoldButton> {
  final Set<int> _downPointers = {};

  void _setPointer(int id, bool down) {
    final before = _downPointers.isNotEmpty;
    if (down) {
      _downPointers.add(id);
    } else {
      _downPointers.remove(id);
    }
    final after = _downPointers.isNotEmpty;
    if (before != after) {
      if (after) HapticFeedback.selectionClick();
      setState(() {});
      widget.onChanged(after);
    }
  }

  @override
  Widget build(BuildContext context) {
    final on = _downPointers.isNotEmpty;
    final p = widget.palette;
    return Listener(
      behavior: HitTestBehavior.opaque,
      onPointerDown: (e) => _setPointer(e.pointer, true),
      onPointerUp: (e) => _setPointer(e.pointer, false),
      onPointerCancel: (e) => _setPointer(e.pointer, false),
      child: Container(
        width: widget.width,
        height: widget.height,
        decoration: BoxDecoration(
          color: widget.translucent
              ? (on
                  ? Colors.white.withValues(alpha: 0.42)
                  : Colors.white.withValues(alpha: 0.16))
              : (on ? p.brandMist : p.bgPaper),
          borderRadius: BorderRadius.circular(widget.radius),
          boxShadow: widget.translucent || on ? null : p.cardShadow,
        ),
        alignment: Alignment.center,
        child: Text(
          widget.label,
          style: TextStyle(
            color: widget.translucent
                ? Colors.white
                : (on ? p.brandDeep : p.ink2),
            fontSize: widget.fontSize,
            fontWeight: FontWeight.w700,
            letterSpacing: 0.5,
          ),
        ),
      ),
    );
  }
}

class _OverlayPill extends StatelessWidget {
  final IconData? icon;
  final String? label;
  final bool highlighted;
  final VoidCallback? onTap;

  const _OverlayPill({
    this.icon,
    this.label,
    this.highlighted = false,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
        decoration: BoxDecoration(
          color: highlighted
              ? const Color(0xFFD97706).withValues(alpha: 0.78)
              : Colors.white.withValues(alpha: 0.14),
          borderRadius: BorderRadius.circular(999),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            if (icon != null) Icon(icon, size: 15, color: Colors.white),
            if (icon != null && label != null) const SizedBox(width: 4),
            if (label != null)
              Text(
                label!,
                style: const TextStyle(
                  color: Colors.white,
                  fontSize: 11.5,
                  fontWeight: FontWeight.w600,
                ),
              ),
          ],
        ),
      ),
    );
  }
}
