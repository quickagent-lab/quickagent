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
  bool _landscape = false;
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

  Future<void> _toggleOrientation() async {
    final next = !_landscape;
    setState(() => _landscape = next);
    if (next) {
      await SystemChrome.setPreferredOrientations([
        DeviceOrientation.landscapeLeft,
        DeviceOrientation.landscapeRight,
      ]);
      await SystemChrome.setEnabledSystemUIMode(SystemUiMode.immersiveSticky);
    } else {
      await SystemChrome.setPreferredOrientations([
        DeviceOrientation.portraitUp,
      ]);
      await SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge);
    }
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
        DeviceOrientation.portraitDown,
        DeviceOrientation.landscapeLeft,
        DeviceOrientation.landscapeRight,
      ]);
      SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge);
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    if (_landscape) {
      return _buildLandscapePlayer(context);
    }
    return _buildPortraitHandheld(context);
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

  Widget _buildPortraitHandheld(BuildContext context) {
    final p = widget.palette;
    final isGba = widget.system == EmuSystem.gba;

    return Scaffold(
      backgroundColor: p.bgCanvas,
      body: SafeArea(
        child: Column(
          children: [
            // Compact Top Header + Quick Action Bar
            Padding(
              padding: const EdgeInsets.fromLTRB(12, 8, 12, 6),
              child: Row(
                children: [
                  _MiniIconPill(
                    palette: p,
                    icon: Icons.chevron_left_rounded,
                    onTap: () => Navigator.of(context).pop(),
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          widget.title,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            color: p.ink1,
                            fontSize: 14.5,
                            fontWeight: FontWeight.w700,
                          ),
                        ),
                        Text(
                          '${widget.system.label} · ${_fpsDisplay}fps',
                          style: TextStyle(
                            color: p.brandDeep,
                            fontSize: 11,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ],
                    ),
                  ),
                  _MiniTextPill(
                    palette: p,
                    label: '存盘',
                    accent: true,
                    onTap: _saveState,
                  ),
                  const SizedBox(width: 6),
                  _MiniTextPill(
                    palette: p,
                    label: '读盘',
                    highlighted: _hasSaveFile,
                    onTap: _loadState,
                  ),
                  const SizedBox(width: 6),
                  _MiniIconPill(
                    palette: p,
                    icon: _muted
                        ? Icons.volume_off_rounded
                        : Icons.volume_up_rounded,
                    onTap: _toggleMute,
                  ),
                  const SizedBox(width: 6),
                  _MiniIconPill(
                    palette: p,
                    icon: Icons.screen_rotation_rounded,
                    onTap: _toggleOrientation,
                  ),
                ],
              ),
            ),

            // Screen Bezel Card (floating pure white shadow bezel)
            Padding(
              padding: const EdgeInsets.fromLTRB(14, 4, 14, 8),
              child: Stack(
                alignment: Alignment.bottomCenter,
                children: [
                  Container(
                    padding: const EdgeInsets.all(10),
                    decoration: BoxDecoration(
                      color: const Color(0xFF181D24),
                      borderRadius: BorderRadius.circular(22),
                      boxShadow: p.floatShadow,
                    ),
                    child: _buildScreenCanvas(),
                  ),
                  if (_toast != null)
                    Positioned(
                      bottom: 18,
                      child: Container(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 12,
                          vertical: 5,
                        ),
                        decoration: BoxDecoration(
                          color: Colors.black.withValues(alpha: 0.78),
                          borderRadius: BorderRadius.circular(999),
                        ),
                        child: Text(
                          _toast!,
                          style: const TextStyle(
                            color: Colors.white,
                            fontSize: 11.5,
                            fontWeight: FontWeight.w500,
                          ),
                        ),
                      ),
                    ),
                ],
              ),
            ),

            // Pure-Paper Tactile Handheld Deck
            Expanded(
              child: Padding(
                padding: const EdgeInsets.fromLTRB(16, 4, 16, 12),
                child: Column(
                  children: [
                    // GBA L / R shoulder bumpers (and Reset chip in center)
                    Row(
                      mainAxisAlignment: MainAxisAlignment.spaceBetween,
                      children: [
                        if (isGba)
                          _MultiTouchHoldButton(
                            palette: p,
                            label: 'L',
                            width: 82,
                            height: 36,
                            radius: 14,
                            onChanged: (down) {
                              _shoulderMask = down
                                  ? (_shoulderMask | EmuButtons.l)
                                  : (_shoulderMask & ~EmuButtons.l);
                              _syncButtons();
                            },
                          )
                        else
                          const SizedBox(width: 82),
                        _MiniTextPill(
                          palette: p,
                          label: '重启',
                          onTap: _resetGame,
                        ),
                        if (isGba)
                          _MultiTouchHoldButton(
                            palette: p,
                            label: 'R',
                            width: 82,
                            height: 36,
                            radius: 14,
                            onChanged: (down) {
                              _shoulderMask = down
                                  ? (_shoulderMask | EmuButtons.r)
                                  : (_shoulderMask & ~EmuButtons.r);
                              _syncButtons();
                            },
                          )
                        else
                          const SizedBox(width: 82),
                      ],
                    ),

                    // Main D-Pad + Action Buttons Row
                    Expanded(
                      child: Row(
                        mainAxisAlignment: MainAxisAlignment.spaceBetween,
                        crossAxisAlignment: CrossAxisAlignment.center,
                        children: [
                          _MultiTouchDpad(
                            palette: p,
                            size: 162,
                            onMaskChanged: (mask) {
                              if (mask != _dpadMask) {
                                _dpadMask = mask;
                                _syncButtons();
                              }
                            },
                          ),
                          _MultiTouchActionPad(
                            palette: p,
                            compact: false,
                            onMaskChanged: (mask) {
                              if (mask != _actionMask) {
                                _actionMask = mask;
                                _syncButtons();
                              }
                            },
                          ),
                        ],
                      ),
                    ),

                    // SELECT & START pills
                    Padding(
                      padding: const EdgeInsets.only(bottom: 4),
                      child: Row(
                        mainAxisAlignment: MainAxisAlignment.center,
                        children: [
                          _MultiTouchHoldButton(
                            palette: p,
                            label: 'SELECT',
                            width: 78,
                            height: 30,
                            radius: 999,
                            fontSize: 10.5,
                            onChanged: (down) {
                              _systemMask = down
                                  ? (_systemMask | EmuButtons.select)
                                  : (_systemMask & ~EmuButtons.select);
                              _syncButtons();
                            },
                          ),
                          const SizedBox(width: 24),
                          _MultiTouchHoldButton(
                            palette: p,
                            label: 'START',
                            width: 78,
                            height: 30,
                            radius: 999,
                            fontSize: 10.5,
                            onChanged: (down) {
                              _systemMask = down
                                  ? (_systemMask | EmuButtons.start)
                                  : (_systemMask & ~EmuButtons.start);
                              _syncButtons();
                            },
                          ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildLandscapePlayer(BuildContext context) {
    final p = widget.palette;
    final isGba = widget.system == EmuSystem.gba;

    return Scaffold(
      backgroundColor: const Color(0xFF0A0D12),
      body: Stack(
        children: [
          // Centered crisp game screen
          Center(child: _buildScreenCanvas(fillDark: true)),

          // Top floating utility strip
          Positioned(
            top: 10,
            left: 16,
            right: 16,
            child: Row(
              children: [
                _OverlayPill(
                  icon: Icons.chevron_left_rounded,
                  label: '退出',
                  onTap: () => Navigator.of(context).pop(),
                ),
                const SizedBox(width: 8),
                _OverlayPill(
                  label: '${widget.system.label} ${_fpsDisplay}fps',
                  onTap: null,
                ),
                const Spacer(),
                _OverlayPill(label: '存盘', onTap: _saveState),
                const SizedBox(width: 6),
                _OverlayPill(label: '读盘', onTap: _loadState),
                const SizedBox(width: 6),
                _OverlayPill(
                  icon: _muted
                      ? Icons.volume_off_rounded
                      : Icons.volume_up_rounded,
                  onTap: _toggleMute,
                ),
                const SizedBox(width: 6),
                _OverlayPill(
                  icon: Icons.screen_rotation_rounded,
                  label: '竖屏',
                  onTap: _toggleOrientation,
                ),
              ],
            ),
          ),

          // GBA L/R translucent shoulders
          if (isGba) ...[
            Positioned(
              top: 56,
              left: 22,
              child: _MultiTouchHoldButton(
                palette: p,
                label: 'L',
                width: 84,
                height: 38,
                radius: 14,
                translucent: true,
                onChanged: (down) {
                  _shoulderMask = down
                      ? (_shoulderMask | EmuButtons.l)
                      : (_shoulderMask & ~EmuButtons.l);
                  _syncButtons();
                },
              ),
            ),
            Positioned(
              top: 56,
              right: 22,
              child: _MultiTouchHoldButton(
                palette: p,
                label: 'R',
                width: 84,
                height: 38,
                radius: 14,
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

          // Left D-Pad overlay
          Positioned(
            left: 22,
            bottom: 24,
            child: _MultiTouchDpad(
              palette: p,
              size: 158,
              translucent: true,
              onMaskChanged: (mask) {
                if (mask != _dpadMask) {
                  _dpadMask = mask;
                  _syncButtons();
                }
              },
            ),
          ),

          // Right Action cluster overlay
          Positioned(
            right: 22,
            bottom: 24,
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

          // Bottom center SELECT / START
          Positioned(
            bottom: 14,
            left: 0,
            right: 0,
            child: Row(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                _MultiTouchHoldButton(
                  palette: p,
                  label: 'SELECT',
                  width: 72,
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
                const SizedBox(width: 18),
                _MultiTouchHoldButton(
                  palette: p,
                  label: 'START',
                  width: 72,
                  height: 28,
                  radius: 999,
                  fontSize: 10,
                  translucent: true,
                  onChanged: (down) {
                    _systemMask = down
                        ? (_systemMask | EmuButtons.start)
                        : (_systemMask & ~EmuButtons.start);
                    _syncButtons();
                  },
                ),
              ],
            ),
          ),

          if (_toast != null)
            Positioned(
              top: 56,
              left: 0,
              right: 0,
              child: Center(
                child: Container(
                  padding:
                      const EdgeInsets.symmetric(horizontal: 14, vertical: 6),
                  decoration: BoxDecoration(
                    color: Colors.black.withValues(alpha: 0.78),
                    borderRadius: BorderRadius.circular(999),
                  ),
                  child: Text(
                    _toast!,
                    style: const TextStyle(color: Colors.white, fontSize: 12),
                  ),
                ),
              ),
            ),
        ],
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

class _MiniIconPill extends StatelessWidget {
  final PaperPalette palette;
  final IconData icon;
  final VoidCallback onTap;

  const _MiniIconPill({
    required this.palette,
    required this.icon,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return Material(
      color: palette.bgPaper,
      borderRadius: BorderRadius.circular(12),
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(12),
        child: Container(
          padding: const EdgeInsets.all(7),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(12),
            boxShadow: palette.cardShadow,
          ),
          child: Icon(icon, size: 18, color: palette.ink1),
        ),
      ),
    );
  }
}

class _MiniTextPill extends StatelessWidget {
  final PaperPalette palette;
  final String label;
  final bool accent;
  final bool highlighted;
  final VoidCallback onTap;

  const _MiniTextPill({
    required this.palette,
    required this.label,
    this.accent = false,
    this.highlighted = false,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final bg = accent
        ? palette.brandMist
        : (highlighted ? palette.ochreSoft : palette.bgPaper);
    final fg = accent
        ? palette.brandDeep
        : (highlighted ? palette.ochre : palette.ink2);
    return Material(
      color: bg,
      borderRadius: BorderRadius.circular(999),
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(999),
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 11, vertical: 6),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(999),
            boxShadow: accent || highlighted ? null : palette.cardShadow,
          ),
          child: Text(
            label,
            style: TextStyle(
              color: fg,
              fontSize: 11.5,
              fontWeight: FontWeight.w700,
            ),
          ),
        ),
      ),
    );
  }
}

class _OverlayPill extends StatelessWidget {
  final IconData? icon;
  final String? label;
  final VoidCallback? onTap;

  const _OverlayPill({this.icon, this.label, required this.onTap});

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
        decoration: BoxDecoration(
          color: Colors.black.withValues(alpha: 0.56),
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
