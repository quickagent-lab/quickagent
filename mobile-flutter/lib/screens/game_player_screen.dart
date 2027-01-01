import 'dart:async';
import 'dart:io';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:path_provider/path_provider.dart';

import '../models/hub_models.dart';
import '../services/emu_audio.dart';
import '../services/emu_engine.dart';
import '../state/app_state.dart';
import '../theme/paper_tone.dart';

/// Landscape-only 60fps NES / GBA handheld player with Switch-style non-overlapping
/// left/right grips, anti-mispress separated D-pad, compact lowered controls, SL save
/// states, low-latency audio, and an in-game floating Hub chat overlay.
class GamePlayerScreen extends StatefulWidget {
  final AppState state;
  final PaperPalette palette;
  final EmuSystem system;
  final String title;
  final String romPath;
  final String? biosPath;

  const GamePlayerScreen({
    super.key,
    required this.state,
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
  bool _lifecyclePaused = false;
  bool _muted = false;
  bool _hasSaveFile = false;
  String? _error;
  String? _toast;
  Timer? _toastTimer;

  // In-game floating chat overlay state
  bool _chatOpen = false;
  bool _pauseWhileChatting = true;
  int _lastSeenUnread = 0;
  String? _chatBannerText;
  Timer? _chatBannerTimer;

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

  bool get _isPaused =>
      _lifecyclePaused || (_chatOpen && _pauseWhileChatting);

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _lastSeenUnread = widget.state.unreadHubMessages;
    widget.state.addListener(_onAppStateChanged);
    if (!kIsWeb) {
      SystemChrome.setPreferredOrientations([
        DeviceOrientation.landscapeLeft,
        DeviceOrientation.landscapeRight,
      ]);
      SystemChrome.setEnabledSystemUIMode(SystemUiMode.immersiveSticky);
    }
    _bootEmulator();
  }

  void _onAppStateChanged() {
    if (!mounted) return;
    final unread = widget.state.unreadHubMessages;
    if (_chatOpen) {
      if (unread > 0) {
        widget.state.markHubRead();
      }
      _lastSeenUnread = 0;
      return;
    }
    if (unread > _lastSeenUnread) {
      // Find the newest message across rooms to preview in a sleek non-blocking banner
      HubMail? newest;
      for (final r in widget.state.rooms) {
        final msgs = widget.state.messagesForRoom(r.id);
        if (msgs.isNotEmpty) {
          final last = msgs.last;
          if (newest == null || last.seq > newest.seq) {
            newest = last;
          }
        }
      }
      final preview = newest != null
          ? '${newest.sender}：${_previewMailText(newest)}'
          : '收到 $unread 条新消息';
      _chatBannerTimer?.cancel();
      setState(() {
        _chatBannerText = preview;
      });
      _chatBannerTimer = Timer(const Duration(seconds: 3), () {
        if (mounted) setState(() => _chatBannerText = null);
      });
    }
    _lastSeenUnread = unread;
  }

  static String _previewMailText(HubMail m) {
    if (m.recalledAt != null) return '撤回了一条消息';
    if (m.kind == 'image') return '[图片]';
    if (m.kind == 'file') {
      final meta = m.attachmentMeta;
      return meta != null ? '[文件] ${meta.name}' : '[文件]';
    }
    final clean = m.text.replaceAll('\n', ' ').trim();
    return clean.length > 26 ? '${clean.substring(0, 26)}…' : clean;
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.paused ||
        state == AppLifecycleState.inactive) {
      _lifecyclePaused = true;
      _audio.setMuted(true);
    } else if (state == AppLifecycleState.resumed) {
      _lifecyclePaused = false;
      _lastTick = Duration.zero;
      _accumMs = 0;
      _audio.setMuted(_muted || _isPaused);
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
    if (_isPaused || _emu == null || !_emu!.isLoaded) {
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

  void _setChatOpen(bool open) {
    _chatBannerTimer?.cancel();
    setState(() {
      _chatOpen = open;
      _chatBannerText = null;
      if (open) {
        // Release held virtual buttons when opening chat
        _dpadMask = 0;
        _actionMask = 0;
        _shoulderMask = 0;
        _systemMask = 0;
        _syncButtons();
      } else {
        _lastTick = Duration.zero;
        _accumMs = 0;
      }
    });
    if (open) {
      widget.state.markHubRead();
      _lastSeenUnread = 0;
    }
    _audio.setMuted(_muted || _isPaused);
  }

  void _togglePauseWhileChatting() {
    setState(() {
      _pauseWhileChatting = !_pauseWhileChatting;
      if (!_pauseWhileChatting) {
        _lastTick = Duration.zero;
        _accumMs = 0;
      }
    });
    _audio.setMuted(_muted || _isPaused);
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
    await _audio.setMuted(next || _isPaused);
    _showToast(next ? '已静音' : '已开启声音');
  }

  @override
  void dispose() {
    widget.state.removeListener(_onAppStateChanged);
    WidgetsBinding.instance.removeObserver(this);
    _toastTimer?.cancel();
    _chatBannerTimer?.cancel();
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
      // Keep the game canvas & virtual gamepad completely stable when Android IME pops up
      resizeToAvoidBottomInset: false,
      body: SafeArea(
        top: false,
        bottom: false,
        child: LayoutBuilder(
          builder: (context, constraints) {
            final totalW = constraints.maxWidth;
            final totalH = constraints.maxHeight;
            final idealScreenW = (totalH - 12).clamp(200.0, totalH) * aspect;
            final sideW = ((totalW - idealScreenW) / 2).clamp(160.0, 232.0);
            // Compact D-pad size with clear inter-key spacing, anchored lower for thumbs
            final dpadSize = (sideW - 30).clamp(118.0, 136.0);

            return Stack(
              children: [
                Row(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    // ── LEFT GRIP: Exit, FPS, GBA L, Compact Lowered D-Pad, SELECT ──
                    SizedBox(
                      width: sideW,
                      child: Padding(
                        padding: const EdgeInsets.fromLTRB(10, 10, 6, 8),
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
                            Expanded(
                              child: Column(
                                mainAxisAlignment: MainAxisAlignment.end,
                                children: [
                                  if (isGba) ...[
                                    Align(
                                      alignment: Alignment.centerLeft,
                                      child: _MultiTouchHoldButton(
                                        palette: p,
                                        label: 'L',
                                        width: (sideW - 32).clamp(80.0, 118.0),
                                        height: 28,
                                        radius: 10,
                                        fontSize: 11,
                                        translucent: true,
                                        onChanged: (down) {
                                          _shoulderMask = down
                                              ? (_shoulderMask | EmuButtons.l)
                                              : (_shoulderMask & ~EmuButtons.l);
                                          _syncButtons();
                                        },
                                      ),
                                    ),
                                    const SizedBox(height: 8),
                                  ],
                                  _MultiTouchDpad(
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
                                  const SizedBox(height: 36),
                                ],
                              ),
                            ),
                            Row(
                              mainAxisAlignment: MainAxisAlignment.center,
                              children: [
                                _MultiTouchHoldButton(
                                  palette: p,
                                  label: 'SELECT',
                                  width: 68,
                                  height: 24,
                                  radius: 999,
                                  fontSize: 9.5,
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

                    // ── RIGHT GRIP: Chat/SL/Mute, GBA R, Compact Lowered Action Pad, START ──
                    SizedBox(
                      width: sideW,
                      child: Padding(
                        padding: const EdgeInsets.fromLTRB(6, 10, 10, 8),
                        child: Column(
                          children: [
                            AnimatedBuilder(
                              animation: widget.state,
                              builder: (_, __) {
                                final unread =
                                    widget.state.unreadChatBadgeCount;
                                return Wrap(
                                  spacing: 5,
                                  runSpacing: 5,
                                  alignment: WrapAlignment.end,
                                  children: [
                                    _OverlayPill(
                                      icon: Icons.chat_bubble_outline_rounded,
                                      label: '聊天',
                                      badgeCount: unread,
                                      highlighted: _chatOpen,
                                      onTap: () => _setChatOpen(!_chatOpen),
                                    ),
                                    _OverlayPill(
                                      label: '存',
                                      onTap: _saveState,
                                    ),
                                    _OverlayPill(
                                      label: '读',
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
                                );
                              },
                            ),
                            Expanded(
                              child: Column(
                                mainAxisAlignment: MainAxisAlignment.end,
                                children: [
                                  if (isGba) ...[
                                    Align(
                                      alignment: Alignment.centerRight,
                                      child: _MultiTouchHoldButton(
                                        palette: p,
                                        label: 'R',
                                        width: (sideW - 32).clamp(80.0, 118.0),
                                        height: 28,
                                        radius: 10,
                                        fontSize: 11,
                                        translucent: true,
                                        onChanged: (down) {
                                          _shoulderMask = down
                                              ? (_shoulderMask | EmuButtons.r)
                                              : (_shoulderMask & ~EmuButtons.r);
                                          _syncButtons();
                                        },
                                      ),
                                    ),
                                    const SizedBox(height: 8),
                                  ],
                                  FittedBox(
                                    fit: BoxFit.scaleDown,
                                    child: _MultiTouchActionPad(
                                      palette: p,
                                      translucent: true,
                                      onMaskChanged: (mask) {
                                        if (mask != _actionMask) {
                                          _actionMask = mask;
                                          _syncButtons();
                                        }
                                      },
                                    ),
                                  ),
                                  const SizedBox(height: 36),
                                ],
                              ),
                            ),
                            Center(
                              child: _MultiTouchHoldButton(
                                palette: p,
                                label: 'START',
                                width: 72,
                                height: 24,
                                radius: 999,
                                fontSize: 9.5,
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

                // Non-blocking incoming chat banner (tap to open floating chat!)
                if (_chatBannerText != null && !_chatOpen)
                  Positioned(
                    top: 10,
                    left: 0,
                    right: 0,
                    child: Center(
                      child: GestureDetector(
                        onTap: () => _setChatOpen(true),
                        child: Container(
                          constraints: const BoxConstraints(maxWidth: 360),
                          padding: const EdgeInsets.symmetric(
                            horizontal: 13,
                            vertical: 6,
                          ),
                          decoration: BoxDecoration(
                            color: const Color(0xFF10B981)
                                .withValues(alpha: 0.92),
                            borderRadius: BorderRadius.circular(999),
                            boxShadow: const [
                              BoxShadow(
                                color: Color(0x55000000),
                                blurRadius: 12,
                                offset: Offset(0, 4),
                              ),
                            ],
                          ),
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              const Icon(
                                Icons.chat_bubble_rounded,
                                size: 13,
                                color: Colors.white,
                              ),
                              const SizedBox(width: 6),
                              Flexible(
                                child: Text(
                                  _chatBannerText!,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: const TextStyle(
                                    color: Colors.white,
                                    fontSize: 11.5,
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                              ),
                              const SizedBox(width: 6),
                              const Text(
                                '回复',
                                style: TextStyle(
                                  color: Color(0xFFD1FAE5),
                                  fontSize: 11,
                                  fontWeight: FontWeight.w700,
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),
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

                // ── IN-GAME FLOATING HUB CHAT OVERLAY ──
                if (_chatOpen)
                  Positioned.fill(
                    child: Stack(
                      children: [
                        // Tap outside left half to close floating chat
                        GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onTap: () => _setChatOpen(false),
                          child: Container(
                            color: Colors.black.withValues(alpha: 0.28),
                          ),
                        ),
                        Align(
                          alignment: Alignment.centerRight,
                          child: AnimatedPadding(
                            duration: const Duration(milliseconds: 120),
                            padding: EdgeInsets.only(
                              top: 8,
                              right: 10,
                              bottom: MediaQuery.viewInsetsOf(context).bottom +
                                  8,
                            ),
                            child: SizedBox(
                              width: (totalW * 0.48).clamp(300.0, 430.0),
                              child: _InGameChatOverlay(
                                state: widget.state,
                                paused: _pauseWhileChatting,
                                onTogglePause: _togglePauseWhileChatting,
                                onClose: () => _setChatOpen(false),
                              ),
                            ),
                          ),
                        ),
                      ],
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

/// Sleek translucent dark-glass Hub chat floating panel inside the landscape game player.
class _InGameChatOverlay extends StatefulWidget {
  final AppState state;
  final bool paused;
  final VoidCallback onTogglePause;
  final VoidCallback onClose;

  const _InGameChatOverlay({
    required this.state,
    required this.paused,
    required this.onTogglePause,
    required this.onClose,
  });

  @override
  State<_InGameChatOverlay> createState() => _InGameChatOverlayState();
}

class _InGameChatOverlayState extends State<_InGameChatOverlay> {
  final TextEditingController _inputCtrl = TextEditingController();
  final ScrollController _scrollCtrl = ScrollController();
  bool _sending = false;

  @override
  void initState() {
    super.initState();
    // Auto-select a chat room if currently on a private drive or unset
    final rooms = widget.state.rooms;
    if (rooms.isNotEmpty) {
      final cur = widget.state.activeRoom;
      if (cur == null || cur.isPersonalDrive) {
        final chatRoom = rooms.firstWhere(
          (r) => !r.isPersonalDrive,
          orElse: () => rooms.first,
        );
        if (chatRoom.id != widget.state.activeRoomId) {
          WidgetsBinding.instance.addPostFrameCallback((_) {
            widget.state.selectRoom(chatRoom.id);
          });
        }
      }
    }
    WidgetsBinding.instance.addPostFrameCallback((_) => _scrollToBottom());
  }

  @override
  void dispose() {
    _inputCtrl.dispose();
    _scrollCtrl.dispose();
    super.dispose();
  }

  void _scrollToBottom() {
    if (!_scrollCtrl.hasClients) return;
    _scrollCtrl.jumpTo(_scrollCtrl.position.maxScrollExtent);
  }

  Future<void> _send() async {
    final text = _inputCtrl.text.trim();
    if (text.isEmpty || _sending) return;
    setState(() => _sending = true);
    _inputCtrl.clear();
    try {
      await widget.state.sendHubText(text);
      WidgetsBinding.instance.addPostFrameCallback((_) => _scrollToBottom());
    } finally {
      if (mounted) setState(() => _sending = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: widget.state,
      builder: (context, _) {
        final s = widget.state;
        final rooms = [
          ...s.rooms.where((r) => !r.isPersonalDrive),
          ...s.rooms.where((r) => r.isPersonalDrive),
        ];
        final active = s.activeRoom ?? (rooms.isNotEmpty ? rooms.first : null);
        final msgs = active != null
            ? s.messagesForRoom(active.id)
            : const <HubMail>[];
        final myId = s.device?.id ?? 'me';

        return Material(
          color: const Color(0xFF141922).withValues(alpha: 0.94),
          borderRadius: BorderRadius.circular(18),
          elevation: 16,
          clipBehavior: Clip.antiAlias,
          child: Column(
            children: [
              // Compact header: Title + Pause toggle + Close
              Container(
                padding: const EdgeInsets.fromLTRB(12, 8, 8, 6),
                color: Colors.white.withValues(alpha: 0.05),
                child: Row(
                  children: [
                    const Icon(
                      Icons.chat_bubble_rounded,
                      size: 15,
                      color: Color(0xFF34D399),
                    ),
                    const SizedBox(width: 6),
                    const Text(
                      '聊天浮窗',
                      style: TextStyle(
                        color: Colors.white,
                        fontSize: 13,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                    const Spacer(),
                    GestureDetector(
                      onTap: widget.onTogglePause,
                      child: Container(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 8,
                          vertical: 3.5,
                        ),
                        decoration: BoxDecoration(
                          color: widget.paused
                              ? const Color(0xFFF59E0B).withValues(alpha: 0.25)
                              : const Color(0xFF10B981).withValues(alpha: 0.25),
                          borderRadius: BorderRadius.circular(999),
                        ),
                        child: Text(
                          widget.paused ? '游戏已暂停' : '游戏运行中',
                          style: TextStyle(
                            color: widget.paused
                                ? const Color(0xFFFCD34D)
                                : const Color(0xFF6EE7B7),
                            fontSize: 10.5,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(width: 4),
                    InkWell(
                      onTap: widget.onClose,
                      borderRadius: BorderRadius.circular(999),
                      child: const Padding(
                        padding: EdgeInsets.all(4),
                        child: Icon(
                          Icons.close_rounded,
                          size: 18,
                          color: Colors.white70,
                        ),
                      ),
                    ),
                  ],
                ),
              ),

              // Room switcher chips
              if (rooms.isNotEmpty)
                SizedBox(
                  height: 32,
                  child: ListView.separated(
                    scrollDirection: Axis.horizontal,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 10,
                      vertical: 4,
                    ),
                    itemCount: rooms.length,
                    separatorBuilder: (_, __) => const SizedBox(width: 6),
                    itemBuilder: (_, i) {
                      final r = rooms[i];
                      final on = active?.id == r.id;
                      return GestureDetector(
                        onTap: () {
                          s.selectRoom(r.id);
                          WidgetsBinding.instance.addPostFrameCallback(
                            (_) => _scrollToBottom(),
                          );
                        },
                        child: Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 10,
                            vertical: 2,
                          ),
                          decoration: BoxDecoration(
                            color: on
                                ? const Color(0xFF10B981)
                                    .withValues(alpha: 0.30)
                                : Colors.white.withValues(alpha: 0.08),
                            borderRadius: BorderRadius.circular(999),
                          ),
                          alignment: Alignment.center,
                          child: Text(
                            r.name,
                            style: TextStyle(
                              color: on
                                  ? const Color(0xFF6EE7B7)
                                  : Colors.white70,
                              fontSize: 11,
                              fontWeight:
                                  on ? FontWeight.w700 : FontWeight.w500,
                            ),
                          ),
                        ),
                      );
                    },
                  ),
                ),

              // Message stream
              Expanded(
                child: active == null
                    ? const Center(
                        child: Text(
                          '请先登录 Hub 查看聊天会话',
                          style: TextStyle(color: Colors.white54, fontSize: 12),
                        ),
                      )
                    : msgs.isEmpty
                        ? const Center(
                            child: Text(
                              '暂无消息，发一句打个招呼吧',
                              style: TextStyle(
                                color: Colors.white54,
                                fontSize: 12,
                              ),
                            ),
                          )
                        : ListView.builder(
                            controller: _scrollCtrl,
                            padding: const EdgeInsets.fromLTRB(10, 6, 10, 6),
                            itemCount: msgs.length,
                            itemBuilder: (_, i) {
                              final m = msgs[i];
                              final mine = m.from == myId || m.from == 'me';
                              final body = m.recalledAt != null
                                  ? '（已撤回）'
                                  : (m.kind == 'image'
                                      ? '[图片]'
                                      : (m.kind == 'file'
                                          ? '[文件] ${m.attachmentMeta?.name ?? ''}'
                                          : m.text));
                              return Padding(
                                padding: const EdgeInsets.only(bottom: 7),
                                child: Align(
                                  alignment: mine
                                      ? Alignment.centerRight
                                      : Alignment.centerLeft,
                                  child: ConstrainedBox(
                                    constraints:
                                        const BoxConstraints(maxWidth: 250),
                                    child: Column(
                                      crossAxisAlignment: mine
                                          ? CrossAxisAlignment.end
                                          : CrossAxisAlignment.start,
                                      children: [
                                        if (!mine)
                                          Padding(
                                            padding: const EdgeInsets.only(
                                              left: 4,
                                              bottom: 2,
                                            ),
                                            child: Text(
                                              m.sender,
                                              style: const TextStyle(
                                                color: Colors.white54,
                                                fontSize: 10,
                                              ),
                                            ),
                                          ),
                                        Container(
                                          padding: const EdgeInsets.symmetric(
                                            horizontal: 10,
                                            vertical: 6,
                                          ),
                                          decoration: BoxDecoration(
                                            color: mine
                                                ? const Color(0xFF059669)
                                                    .withValues(alpha: 0.85)
                                                : Colors.white
                                                    .withValues(alpha: 0.11),
                                            borderRadius:
                                                BorderRadius.circular(12),
                                          ),
                                          child: Text(
                                            body,
                                            style: const TextStyle(
                                              color: Colors.white,
                                              fontSize: 12.2,
                                              height: 1.32,
                                            ),
                                          ),
                                        ),
                                      ],
                                    ),
                                  ),
                                ),
                              );
                            },
                          ),
              ),

              // Quick reply composer
              Container(
                padding: const EdgeInsets.fromLTRB(8, 6, 8, 8),
                color: Colors.white.withValues(alpha: 0.04),
                child: Row(
                  children: [
                    Expanded(
                      child: Container(
                        padding: const EdgeInsets.symmetric(horizontal: 10),
                        decoration: BoxDecoration(
                          color: Colors.white.withValues(alpha: 0.10),
                          borderRadius: BorderRadius.circular(999),
                        ),
                        child: TextField(
                          controller: _inputCtrl,
                          enabled: active != null && !_sending,
                          textInputAction: TextInputAction.send,
                          onSubmitted: (_) => _send(),
                          style: const TextStyle(
                            color: Colors.white,
                            fontSize: 12.5,
                          ),
                          decoration: const InputDecoration(
                            isDense: true,
                            contentPadding: EdgeInsets.symmetric(vertical: 8),
                            border: InputBorder.none,
                            hintText: '快捷回复消息…',
                            hintStyle: TextStyle(
                              color: Colors.white38,
                              fontSize: 12,
                            ),
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(width: 6),
                    GestureDetector(
                      onTap: _send,
                      child: Container(
                        width: 32,
                        height: 32,
                        decoration: const BoxDecoration(
                          color: Color(0xFF10B981),
                          shape: BoxShape.circle,
                        ),
                        child: Icon(
                          _sending
                              ? Icons.hourglass_top_rounded
                              : Icons.send_rounded,
                          size: 16,
                          color: Colors.white,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
        );
      },
    );
  }
}

/// Precision anti-mispress separated 4-key D-Pad using raw `Listener`.
/// - Wide ±34° (68°) pure cardinal sectors prevent accidental diagonals (e.g. Right+Down).
/// - Generous center deadzone (20%) + outer-corner-only diagonal band (22° wedge at >=30% radius).
/// - Visually separated rounded key caps give clear spacing between Up / Down / Left / Right.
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
      // Generous center deadzone prevents jitter between opposite/adjacent keys
      if (dist < widget.size * 0.20) continue;

      final angle = math.atan2(dy, dx) * 180 / math.pi;
      final absAngle = angle.abs();

      // Pure 68° cardinal zones (±34° around 0°, 90°, 180°, -90°)
      if (absAngle <= 34.0) {
        mask |= EmuButtons.right;
      } else if (absAngle >= 146.0) {
        mask |= EmuButtons.left;
      } else if (angle >= 56.0 && angle <= 124.0) {
        mask |= EmuButtons.down;
      } else if (angle <= -56.0 && angle >= -124.0) {
        mask |= EmuButtons.up;
      } else if (dist >= widget.size * 0.30) {
        // Deliberate outer diagonal corners (narrow 22° wedges only when pressing outer corner)
        if (angle > 34.0 && angle < 56.0) {
          mask |= EmuButtons.right | EmuButtons.down;
        } else if (angle > 124.0 && angle < 146.0) {
          mask |= EmuButtons.left | EmuButtons.down;
        } else if (angle < -34.0 && angle > -56.0) {
          mask |= EmuButtons.right | EmuButtons.up;
        } else if (angle < -124.0 && angle > -146.0) {
          mask |= EmuButtons.left | EmuButtons.up;
        }
      } else {
        // Near-center diagonal fallback → snap to dominant axis only!
        if (dx.abs() >= dy.abs()) {
          mask |= dx >= 0 ? EmuButtons.right : EmuButtons.left;
        } else {
          mask |= dy >= 0 ? EmuButtons.down : EmuButtons.up;
        }
      }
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
    final s = widget.size;
    // Separated directional key caps with generous center spacing
    final capW = s * 0.31;
    final capH = s * 0.31;
    final idleBg = Colors.white.withValues(alpha: 0.16);
    final activeBg = const Color(0xFF10B981).withValues(alpha: 0.72);

    Widget keyCap(int bit, IconData icon, Alignment align) {
      final on = (_mask & bit) != 0;
      return Align(
        alignment: align,
        child: AnimatedScale(
          scale: on ? 0.92 : 1.0,
          duration: const Duration(milliseconds: 50),
          child: Container(
            width: capW,
            height: capH,
            decoration: BoxDecoration(
              color: on ? activeBg : idleBg,
              borderRadius: BorderRadius.circular(11),
            ),
            child: Icon(
              icon,
              size: 20,
              color: on ? Colors.white : Colors.white70,
            ),
          ),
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
            // Subtle outer guide ring
            Container(
              width: s * 0.92,
              height: s * 0.92,
              decoration: BoxDecoration(
                color: Colors.white.withValues(alpha: 0.05),
                shape: BoxShape.circle,
              ),
            ),
            keyCap(EmuButtons.up, Icons.keyboard_arrow_up_rounded,
                Alignment.topCenter),
            keyCap(EmuButtons.down, Icons.keyboard_arrow_down_rounded,
                Alignment.bottomCenter),
            keyCap(EmuButtons.left, Icons.keyboard_arrow_left_rounded,
                Alignment.centerLeft),
            keyCap(EmuButtons.right, Icons.keyboard_arrow_right_rounded,
                Alignment.centerRight),
            // Small center anchor dot (clearly separated from all 4 caps)
            Container(
              width: 10,
              height: 10,
              decoration: BoxDecoration(
                color: Colors.white.withValues(alpha: 0.16),
                shape: BoxShape.circle,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// Compact multi-touch Action cluster (B, A, plus Turbo TB / TA) with clean spacing.
class _MultiTouchActionPad extends StatefulWidget {
  final PaperPalette palette;
  final bool translucent;
  final ValueChanged<int> onMaskChanged;

  const _MultiTouchActionPad({
    required this.palette,
    this.translucent = false,
    required this.onMaskChanged,
  });

  @override
  State<_MultiTouchActionPad> createState() => _MultiTouchActionPadState();
}

class _MultiTouchActionPadState extends State<_MultiTouchActionPad> {
  final Map<int, Offset> _pointers = {};
  int _mask = 0;

  static const double _w = 148;
  static const double _h = 140;

  List<({int bit, String label, Offset center, double radius, bool turbo})>
      get _buttons => const [
            (
              bit: EmuButtons.turboB,
              label: 'TB',
              center: Offset(_w * 0.25, _h * 0.24),
              radius: 22.0,
              turbo: true,
            ),
            (
              bit: EmuButtons.turboA,
              label: 'TA',
              center: Offset(_w * 0.75, _h * 0.17),
              radius: 22.0,
              turbo: true,
            ),
            (
              bit: EmuButtons.b,
              label: 'B',
              center: Offset(_w * 0.25, _h * 0.76),
              radius: 24.5,
              turbo: false,
            ),
            (
              bit: EmuButtons.a,
              label: 'A',
              center: Offset(_w * 0.75, _h * 0.66),
              radius: 24.5,
              turbo: false,
            ),
          ];

  int _computeMask() {
    int mask = 0;
    for (final pos in _pointers.values) {
      for (final b in _buttons) {
        if ((pos - b.center).distance <= b.radius + 5) {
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
            final fill = on
                ? (b.bit == EmuButtons.a || b.bit == EmuButtons.turboA
                    ? const Color(0xFF10B981).withValues(alpha: 0.82)
                    : const Color(0xFFF59E0B).withValues(alpha: 0.82))
                : Colors.white.withValues(alpha: b.turbo ? 0.14 : 0.20);
            return Positioned(
              left: b.center.dx - b.radius,
              top: b.center.dy - b.radius,
              child: AnimatedScale(
                scale: on ? 0.91 : 1.0,
                duration: const Duration(milliseconds: 50),
                child: Container(
                  width: b.radius * 2,
                  height: b.radius * 2,
                  decoration: BoxDecoration(
                    color: fill,
                    shape: BoxShape.circle,
                  ),
                  alignment: Alignment.center,
                  child: Text(
                    b.label,
                    style: TextStyle(
                      color: Colors.white,
                      fontSize: b.turbo ? 12.5 : 15.5,
                      fontWeight: FontWeight.w800,
                      letterSpacing: 0.2,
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
    this.fontSize = 11,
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
    return Listener(
      behavior: HitTestBehavior.opaque,
      onPointerDown: (e) => _setPointer(e.pointer, true),
      onPointerUp: (e) => _setPointer(e.pointer, false),
      onPointerCancel: (e) => _setPointer(e.pointer, false),
      child: Container(
        width: widget.width,
        height: widget.height,
        decoration: BoxDecoration(
          color: on
              ? Colors.white.withValues(alpha: 0.42)
              : Colors.white.withValues(alpha: 0.16),
          borderRadius: BorderRadius.circular(widget.radius),
        ),
        alignment: Alignment.center,
        child: Text(
          widget.label,
          style: TextStyle(
            color: Colors.white,
            fontSize: widget.fontSize,
            fontWeight: FontWeight.w700,
            letterSpacing: 0.4,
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
  final int badgeCount;
  final VoidCallback? onTap;

  const _OverlayPill({
    this.icon,
    this.label,
    this.highlighted = false,
    this.badgeCount = 0,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onTap: onTap,
      child: Stack(
        clipBehavior: Clip.none,
        children: [
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 5),
            decoration: BoxDecoration(
              color: highlighted
                  ? const Color(0xFFD97706).withValues(alpha: 0.80)
                  : Colors.white.withValues(alpha: 0.14),
              borderRadius: BorderRadius.circular(999),
            ),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                if (icon != null) Icon(icon, size: 14, color: Colors.white),
                if (icon != null && label != null) const SizedBox(width: 4),
                if (label != null)
                  Text(
                    label!,
                    style: const TextStyle(
                      color: Colors.white,
                      fontSize: 11,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
              ],
            ),
          ),
          if (badgeCount > 0)
            Positioned(
              right: -4,
              top: -4,
              child: Container(
                padding: const EdgeInsets.symmetric(horizontal: 4.5, vertical: 1),
                constraints: const BoxConstraints(minWidth: 15, minHeight: 15),
                decoration: BoxDecoration(
                  color: const Color(0xFFEF4444),
                  borderRadius: BorderRadius.circular(999),
                ),
                alignment: Alignment.center,
                child: Text(
                  badgeCount > 99 ? '99+' : '$badgeCount',
                  style: const TextStyle(
                    color: Colors.white,
                    fontSize: 9,
                    fontWeight: FontWeight.w800,
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }
}
