import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';

import '../models/hub_models.dart';
import '../services/active_game_session.dart';
import '../services/emu_engine.dart';
import '../state/app_state.dart';
import '../theme/paper_tone.dart';
import 'hub_screen.dart';

/// Landscape-only 60fps NES / GBA handheld player backed by `AppState.gameSession`.
/// - Keeps the game cartridge alive when minimized ("收起") or when expanding the
///   in-game WeChat/QQ-style mini chat window to full-screen Hub Chat.
/// - Only truly exits & frees the emulator when tapping "拔卡" (eject) or closing the app.
class GamePlayerScreen extends StatefulWidget {
  final AppState state;
  final PaperPalette palette;
  final EmuSystem? system;
  final String? title;
  final String? romPath;
  final String? biosPath;
  final bool resumeActive;
  final HubGameInvite? joinInvite;
  final ({String hostAddr, String pin})? joinDirectDesktop;

  const GamePlayerScreen({
    super.key,
    required this.state,
    required this.palette,
    this.system,
    this.title,
    this.romPath,
    this.biosPath,
    this.resumeActive = false,
    this.joinInvite,
    this.joinDirectDesktop,
  });

  @override
  State<GamePlayerScreen> createState() => _GamePlayerScreenState();
}

class _GamePlayerScreenState extends State<GamePlayerScreen>
    with SingleTickerProviderStateMixin, WidgetsBindingObserver {
  Ticker? _ticker;

  bool _lifecyclePaused = false;
  bool _ejected = false;
  String? _toast;
  Timer? _toastTimer;

  // WeChat/QQ-style draggable mini Hub chat window state
  bool _chatOpen = false;
  bool _pauseWhileChatting = false;
  Offset? _miniWinPos;
  int _lastSeenUnread = 0;
  String? _chatBannerText;
  Timer? _chatBannerTimer;

  // Multi-touch input masks separated by control zone
  int _dpadMask = 0;
  int _actionMask = 0;
  int _shoulderMask = 0;
  int _systemMask = 0;

  ActiveGameSession get _session => widget.state.gameSession;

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
    _attachSession();
  }

  Future<void> _attachSession() async {
    if (widget.joinInvite != null) {
      final dev = widget.state.device;
      if (dev != null) {
        await _session.joinHubNetplayRoom(
          hubApi: widget.state.hubApi,
          device: dev,
          invite: widget.joinInvite!,
        );
      }
    } else if (widget.joinDirectDesktop != null) {
      await _session.joinDirectDesktopRoom(
        hostAddr: widget.joinDirectDesktop!.hostAddr,
        pin: widget.joinDirectDesktop!.pin,
        nickName: widget.state.device?.name ?? '手机2P',
      );
    } else if (widget.resumeActive && _session.hasCartridge) {
      await _session.setInPlayerView(true);
    } else if (widget.system != null &&
        widget.romPath != null &&
        widget.title != null) {
      await _session.insertOrResume(
        system: widget.system!,
        title: widget.title!,
        romPath: widget.romPath!,
        biosPath: widget.biosPath,
      );
    } else if (_session.hasCartridge) {
      await _session.setInPlayerView(true);
    }
    if (!mounted) return;
    _ticker = createTicker(_onTick)..start();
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
    final stk = m.stickerPayload;
    if (stk != null) return '[表情] ${stk.label}';
    final inv = m.gameInvite;
    if (inv != null) return '[2P联机邀请] ${inv.title}';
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
      _session.setAudioSilenced(true);
    } else if (state == AppLifecycleState.resumed) {
      _lifecyclePaused = false;
      _session.setAudioSilenced(_isPaused);
    }
  }

  void _syncButtons() {
    _session.setButtons(_dpadMask | _actionMask | _shoulderMask | _systemMask);
  }

  void _onTick(Duration elapsed) {
    _session.stepTick(elapsed, paused: _isPaused);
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
        _dpadMask = 0;
        _actionMask = 0;
        _shoulderMask = 0;
        _systemMask = 0;
        _syncButtons();
      }
    });
    if (open) {
      widget.state.markHubRead();
      _lastSeenUnread = 0;
    }
    _session.setAudioSilenced(_isPaused);
  }

  void _togglePauseWhileChatting() {
    setState(() {
      _pauseWhileChatting = !_pauseWhileChatting;
    });
    _session.setAudioSilenced(_isPaused);
  }

  /// Minimizes the game player (keeps cartridge alive in floating bubble).
  Future<void> _minimizeToApp() async {
    await _session.setInPlayerView(false);
    if (mounted) {
      Navigator.of(context).pop();
    }
  }

  /// Expands the WeChat/QQ mini chat window directly into the full-screen Hub Chat tab
  /// while keeping the game cartridge alive & suspended in the floating bubble!
  Future<void> _expandToFullChat() async {
    await _session.setInPlayerView(false);
    widget.state.setBottomTab(1);
    if (mounted) {
      Navigator.of(context).popUntil((route) => route.isFirst);
    }
  }

  /// Explicitly ejects the game cartridge (拔卡退出) and frees the emulator core.
  Future<void> _ejectCartridge() async {
    _ejected = true;
    _ticker?.stop();
    await _session.ejectCartridge();
    if (mounted) {
      Navigator.of(context).pop();
    }
  }

  Future<void> _saveState() async {
    try {
      final msg = await _session.saveState();
      HapticFeedback.mediumImpact();
      _showToast(msg);
    } catch (e) {
      _showToast('存盘失败：${e.toString().replaceFirst('Exception: ', '')}');
    }
  }

  Future<void> _loadState() async {
    try {
      final msg = await _session.loadState();
      HapticFeedback.mediumImpact();
      _showToast(msg);
    } catch (e) {
      _showToast('读盘失败：${e.toString().replaceFirst('Exception: ', '')}');
    }
  }

  void _resetGame() {
    _session.reset();
    HapticFeedback.mediumImpact();
    _showToast('已重启卡带');
  }

  Future<void> _toggleMute() async {
    final nowMuted = await _session.toggleMute();
    _showToast(nowMuted ? '已静音' : '已开启声音');
  }

  Future<void> _showNetplayInviteDialog() async {
    final s = widget.state;
    final p = widget.palette;
    final dev = s.device;
    if (dev == null) {
      _showToast('请先登录 122 Hub 服务器再发起 2P 联机');
      return;
    }
    final chatRooms = [
      ...s.rooms.where((r) => !r.isPersonalDrive),
      ...s.rooms.where((r) => r.isPersonalDrive),
    ];
    if (chatRooms.isEmpty) {
      _showToast('暂无可分享的聊天会话，请先添加好友或群聊');
      return;
    }

    String selectedRoomId = (s.activeRoom != null &&
            chatRooms.any((r) => r.id == s.activeRoom!.id))
        ? s.activeRoom!.id
        : chatRooms.first.id;
    bool busy = false;

    await showDialog<void>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setDlg) {
          final hosting = _session.isHostingNetplay;
          final p2 = _session.netplayP2Name;
          return Dialog(
            backgroundColor: p.bgPaper,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(20),
            ),
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 380),
              child: Padding(
                padding: const EdgeInsets.fromLTRB(18, 16, 18, 14),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Icon(
                          Icons.people_alt_rounded,
                          size: 20,
                          color: p.brandDeep,
                        ),
                        const SizedBox(width: 8),
                        Expanded(
                          child: Text(
                            'NES 2P 联机邀请',
                            style: TextStyle(
                              color: p.ink1,
                              fontSize: 15.5,
                              fontWeight: FontWeight.w700,
                            ),
                          ),
                        ),
                        Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 8,
                            vertical: 2.5,
                          ),
                          decoration: BoxDecoration(
                            color: hosting ? p.brandMist : p.bgTint,
                            borderRadius: BorderRadius.circular(999),
                          ),
                          child: Text(
                            hosting
                                ? (p2 != null ? '2P已连：$p2' : '房间已开 · 等2P')
                                : '未开启',
                            style: TextStyle(
                              color: hosting ? p.brandDeep : p.ink3,
                              fontSize: 11,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 10),
                    Text(
                      '选择聊天房间发送联机卡片，好友点一下即可作为 2P 秒进一起双打：',
                      style: TextStyle(color: p.ink3, fontSize: 12),
                    ),
                    const SizedBox(height: 10),
                    ConstrainedBox(
                      constraints: const BoxConstraints(maxHeight: 130),
                      child: SingleChildScrollView(
                        child: Wrap(
                          spacing: 7,
                          runSpacing: 7,
                          children: chatRooms.map((r) {
                            final on = r.id == selectedRoomId;
                            return ChoiceChip(
                              label: Text(
                                r.isPersonalDrive ? '我的私密云盘' : r.name,
                                style: TextStyle(
                                  color: on ? p.brandDeep : p.ink2,
                                  fontSize: 12,
                                  fontWeight:
                                      on ? FontWeight.w700 : FontWeight.w500,
                                ),
                              ),
                              selected: on,
                              selectedColor: p.brandMist,
                              backgroundColor: p.bgTint,
                              side: BorderSide.none,
                              onSelected: (_) =>
                                  setDlg(() => selectedRoomId = r.id),
                            );
                          }).toList(),
                        ),
                      ),
                    ),
                    const SizedBox(height: 14),
                    Row(
                      mainAxisAlignment: MainAxisAlignment.end,
                      children: [
                        if (hosting)
                          TextButton(
                            onPressed: busy
                                ? null
                                : () async {
                                    await _session.stopHostingNetplay();
                                    if (ctx.mounted) Navigator.pop(ctx);
                                    _showToast('已关闭 2P 联机房间');
                                  },
                            child: Text(
                              '关闭联机',
                              style: TextStyle(color: p.coral, fontSize: 12.5),
                            ),
                          ),
                        TextButton(
                          onPressed: busy ? null : () => Navigator.pop(ctx),
                          child: Text(
                            '取消',
                            style: TextStyle(color: p.ink3, fontSize: 12.5),
                          ),
                        ),
                        const SizedBox(width: 6),
                        FilledButton(
                          style: FilledButton.styleFrom(
                            backgroundColor: p.brand,
                            foregroundColor: p.brandInk,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 14,
                              vertical: 8,
                            ),
                            shape: RoundedRectangleBorder(
                              borderRadius: BorderRadius.circular(999),
                            ),
                          ),
                          onPressed: busy
                              ? null
                              : () async {
                                  setDlg(() => busy = true);
                                  try {
                                    final invite =
                                        await _session.startHostingNetplay(
                                      hubApi: s.hubApi,
                                      device: dev,
                                    );
                                    await s.hubApi.sendMessage(
                                      dev,
                                      roomId: selectedRoomId,
                                      text: invite.encodeMessageText(),
                                    );
                                    s.syncHubNow();
                                    if (ctx.mounted) Navigator.pop(ctx);
                                    final targetRoom = chatRooms.firstWhere(
                                      (r) => r.id == selectedRoomId,
                                      orElse: () => chatRooms.first,
                                    );
                                    _showToast(
                                      '已发送联机卡片到「${targetRoom.name}」',
                                    );
                                  } catch (e) {
                                    setDlg(() => busy = false);
                                    _showToast(
                                      e
                                          .toString()
                                          .replaceFirst('Exception: ', ''),
                                    );
                                  }
                                },
                          child: Text(
                            busy
                                ? '开启中…'
                                : (hosting ? '再次发送邀请' : '发联机卡片到聊天'),
                            style: const TextStyle(
                              fontSize: 12.5,
                              fontWeight: FontWeight.w700,
                            ),
                          ),
                        ),
                      ],
                    ),
                  ],
                ),
              ),
            ),
          );
        },
      ),
    );
  }

  @override
  void dispose() {
    widget.state.removeListener(_onAppStateChanged);
    WidgetsBinding.instance.removeObserver(this);
    _toastTimer?.cancel();
    _chatBannerTimer?.cancel();
    _ticker?.stop();
    _ticker?.dispose();
    // If not explicitly ejected, keep cartridge alive & suspended for instant return!
    if (!_ejected && _session.hasCartridge) {
      _session.setInPlayerView(false);
    }
    if (!kIsWeb) {
      SystemChrome.setPreferredOrientations([
        DeviceOrientation.portraitUp,
      ]);
      SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge);
    }
    super.dispose();
  }

  Widget _buildScreenCanvas(ActiveGameSession session) {
    final sys = session.system ?? widget.system ?? EmuSystem.nes;
    final aspect = sys == EmuSystem.gba ? 3.0 / 2.0 : 256.0 / 240.0;
    final frame = session.frameImage;
    final err = session.error;

    return AspectRatio(
      aspectRatio: aspect,
      child: Container(
        decoration: BoxDecoration(
          color: const Color(0xFF0E1116),
          borderRadius: BorderRadius.circular(6),
        ),
        clipBehavior: Clip.antiAlias,
        child: err != null
            ? Center(
                child: Padding(
                  padding: const EdgeInsets.all(20),
                  child: Text(
                    err,
                    textAlign: TextAlign.center,
                    style: const TextStyle(color: Colors.white70, fontSize: 13),
                  ),
                ),
              )
            : frame == null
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
                    image: frame,
                    fit: BoxFit.contain,
                    filterQuality: FilterQuality.none,
                  ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final p = widget.palette;

    return PopScope(
      canPop: false,
      onPopInvokedWithResult: (didPop, _) {
        if (didPop) return;
        if (_chatOpen) {
          _setChatOpen(false);
        } else {
          // Hardware Back safely suspends the game instead of killing unsaved progress
          _minimizeToApp();
        }
      },
      child: Scaffold(
        backgroundColor: const Color(0xFF0E1218),
        resizeToAvoidBottomInset: false,
        body: SafeArea(
          top: false,
          bottom: false,
          child: AnimatedBuilder(
            animation: _session,
            builder: (context, _) {
              final sys = _session.system ?? widget.system ?? EmuSystem.nes;
              final isGba = sys == EmuSystem.gba;
              final aspect = isGba ? 3.0 / 2.0 : 256.0 / 240.0;

              return LayoutBuilder(
                builder: (context, constraints) {
                  final totalW = constraints.maxWidth;
                  final totalH = constraints.maxHeight;
                  final idealScreenW =
                      (totalH - 12).clamp(200.0, totalH) * aspect;
                  final sideW =
                      ((totalW - idealScreenW) / 2).clamp(160.0, 232.0);
                  final dpadSize = (sideW - 6).clamp(148.0, 170.0);

                  final miniW = (totalW * 0.48).clamp(310.0, 410.0);
                  final miniH = (totalH - 18).clamp(250.0, 390.0);
                  final viewInsetBottom =
                      MediaQuery.viewInsetsOf(context).bottom;
                  final effectiveMiniH =
                      (miniH - viewInsetBottom).clamp(180.0, miniH);
                  final maxMiniX = (totalW - miniW - 8).clamp(8.0, totalW);
                  final maxMiniY =
                      (totalH - effectiveMiniH - viewInsetBottom - 8)
                          .clamp(6.0, totalH);
                  final miniPos = Offset(
                    (_miniWinPos?.dx ?? maxMiniX).clamp(8.0, maxMiniX),
                    (_miniWinPos?.dy ?? 8.0).clamp(6.0, maxMiniY),
                  );

                  return Stack(
                    children: [
                      Row(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          // ── LEFT GRIP: Suspend(收起), Eject(拔卡), GBA L, D-Pad, SELECT ──
                          SizedBox(
                            width: sideW,
                            child: Padding(
                              padding:
                                  const EdgeInsets.fromLTRB(10, 10, 6, 8),
                              child: Column(
                                children: [
                                  Wrap(
                                    spacing: 5,
                                    runSpacing: 5,
                                    children: [
                                      _OverlayPill(
                                        icon: Icons
                                            .picture_in_picture_alt_rounded,
                                        label: '收起',
                                        onTap: _minimizeToApp,
                                      ),
                                      _OverlayPill(
                                        icon: Icons.eject_rounded,
                                        label: _session.isGuestNetplay
                                            ? '断开'
                                            : '拔卡',
                                        danger: true,
                                        onTap: _ejectCartridge,
                                      ),
                                      if (!_session.isGuestNetplay &&
                                          sys == EmuSystem.nes)
                                        _OverlayPill(
                                          icon: Icons.people_alt_rounded,
                                          label: _session.isHostingNetplay
                                              ? (_session.netplayP2Name != null
                                                  ? '2P已连'
                                                  : '等2P')
                                              : '联机',
                                          highlighted:
                                              _session.isHostingNetplay,
                                          onTap: _showNetplayInviteDialog,
                                        ),
                                      _OverlayPill(
                                        label: _session.netplayBadgeText
                                                .isNotEmpty
                                            ? _session.netplayBadgeText
                                            : '${sys.label} ${_session.fpsDisplay}',
                                        onTap: null,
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
                                              width: (sideW - 32)
                                                  .clamp(80.0, 118.0),
                                              height: 28,
                                              radius: 10,
                                              fontSize: 11,
                                              translucent: true,
                                              onChanged: (down) {
                                                _shoulderMask = down
                                                    ? (_shoulderMask |
                                                        EmuButtons.l)
                                                    : (_shoulderMask &
                                                        ~EmuButtons.l);
                                                _syncButtons();
                                              },
                                            ),
                                          ),
                                          const SizedBox(height: 8),
                                        ],
                                        FittedBox(
                                          fit: BoxFit.scaleDown,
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
                                        const SizedBox(height: 22),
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
                                              ? (_systemMask |
                                                  EmuButtons.select)
                                              : (_systemMask &
                                                  ~EmuButtons.select);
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
                                child: _buildScreenCanvas(_session),
                              ),
                            ),
                          ),

                          // ── RIGHT GRIP: Chat Mini-Win, SL, Mute, GBA R, Action Pad, START ──
                          SizedBox(
                            width: sideW,
                            child: Padding(
                              padding:
                                  const EdgeInsets.fromLTRB(6, 10, 10, 8),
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
                                            icon: Icons
                                                .chat_bubble_outline_rounded,
                                            label: '聊天',
                                            badgeCount: unread,
                                            highlighted: _chatOpen,
                                            onTap: () =>
                                                _setChatOpen(!_chatOpen),
                                          ),
                                          if (!_session.isGuestNetplay) ...[
                                            _OverlayPill(
                                              label: '存',
                                              onTap: _saveState,
                                            ),
                                            _OverlayPill(
                                              label: '读',
                                              highlighted: _session.hasSaveFile,
                                              onTap: _loadState,
                                            ),
                                          ],
                                          _OverlayPill(
                                            icon: _session.muted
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
                                              width: (sideW - 32)
                                                  .clamp(80.0, 118.0),
                                              height: 28,
                                              radius: 10,
                                              fontSize: 11,
                                              translucent: true,
                                              onChanged: (down) {
                                                _shoulderMask = down
                                                    ? (_shoulderMask |
                                                        EmuButtons.r)
                                                    : (_shoulderMask &
                                                        ~EmuButtons.r);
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
                                            : (_systemMask &
                                                ~EmuButtons.start);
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

                      // Non-blocking incoming Hub chat banner (tap to open WeChat/QQ mini-window!)
                      if (_chatBannerText != null && !_chatOpen)
                        Positioned(
                          top: 10,
                          left: 0,
                          right: 0,
                          child: Center(
                            child: GestureDetector(
                              onTap: () => _setChatOpen(true),
                              child: Container(
                                constraints:
                                    const BoxConstraints(maxWidth: 360),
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
                                      '小窗回复',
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

                      // ── WECHAT/QQ-STYLE DRAGGABLE REAL HUB MINI-WINDOW ──
                      if (_chatOpen)
                        Positioned(
                          left: miniPos.dx,
                          top: miniPos.dy,
                          width: miniW,
                          height: effectiveMiniH,
                          child: Material(
                            color: p.bgPaper,
                            borderRadius: BorderRadius.circular(20),
                            elevation: 18,
                            shadowColor: Colors.black.withValues(alpha: 0.45),
                            clipBehavior: Clip.antiAlias,
                            child: Column(
                              children: [
                                // Slim draggable window bar (drag anywhere + Pause toggle)
                                GestureDetector(
                                  behavior: HitTestBehavior.opaque,
                                  onPanUpdate: (d) {
                                    setState(() {
                                      _miniWinPos = Offset(
                                        (miniPos.dx + d.delta.dx)
                                            .clamp(8.0, maxMiniX),
                                        (miniPos.dy + d.delta.dy)
                                            .clamp(6.0, maxMiniY),
                                      );
                                    });
                                  },
                                  child: Container(
                                    height: 26,
                                    color: p.bgTint,
                                    padding: const EdgeInsets.symmetric(
                                        horizontal: 10),
                                    child: Row(
                                      children: [
                                        Icon(
                                          Icons.drag_indicator_rounded,
                                          size: 15,
                                          color: p.ink3,
                                        ),
                                        const SizedBox(width: 4),
                                        Text(
                                          '拖动小窗',
                                          style: TextStyle(
                                            color: p.ink3,
                                            fontSize: 10.5,
                                            fontWeight: FontWeight.w500,
                                          ),
                                        ),
                                        const Spacer(),
                                        GestureDetector(
                                          onTap: _togglePauseWhileChatting,
                                          child: Container(
                                            padding: const EdgeInsets.symmetric(
                                              horizontal: 8,
                                              vertical: 2,
                                            ),
                                            decoration: BoxDecoration(
                                              color: _pauseWhileChatting
                                                  ? p.ochreSoft
                                                  : p.brandMist,
                                              borderRadius:
                                                  BorderRadius.circular(999),
                                            ),
                                            child: Text(
                                              _pauseWhileChatting
                                                  ? '游戏已暂停'
                                                  : '游戏运行中',
                                              style: TextStyle(
                                                color: _pauseWhileChatting
                                                    ? p.ochre
                                                    : p.brandDeep,
                                                fontSize: 10,
                                                fontWeight: FontWeight.w700,
                                              ),
                                            ),
                                          ),
                                        ),
                                      ],
                                    ),
                                  ),
                                ),
                                // Embed the ACTUAL HubScreen (identical UI, expand goes straight to fullscreen Chat!)
                                Expanded(
                                  child: MediaQuery.removePadding(
                                    context: context,
                                    removeTop: true,
                                    removeBottom: true,
                                    removeLeft: true,
                                    removeRight: true,
                                    child: AnimatedBuilder(
                                      animation: widget.state,
                                      builder: (_, __) => HubScreen(
                                        state: widget.state,
                                        miniMode: true,
                                        onExpandFullscreen: _expandToFullChat,
                                        onCloseMini: () => _setChatOpen(false),
                                      ),
                                    ),
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                    ],
                  );
                },
              );
            },
          ),
        ),
      ),
    );
  }
}

/// Precision anti-mispress separated 4-key D-Pad using raw `Listener`.
/// - Wide ±34° (68°) pure cardinal sectors prevent accidental diagonals (e.g. Right+Down).
/// - Generous center deadzone (20%) + outer-corner-only diagonal band (22° wedge at >=30% radius).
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
      // Small center deadzone matching just the center dot (~11%) so inner diagonal pockets never drop input
      if (dist < widget.size * 0.11) continue;

      final angle = math.atan2(dy, dx) * 180 / math.pi;
      final absAngle = angle.abs();

      // 56° pure cardinal zones (±28°) + 34° diagonal corner zones (active everywhere outside center dot)
      if (absAngle <= 28.0) {
        mask |= EmuButtons.right;
      } else if (absAngle >= 152.0) {
        mask |= EmuButtons.left;
      } else if (angle >= 62.0 && angle <= 118.0) {
        mask |= EmuButtons.down;
      } else if (angle <= -62.0 && angle >= -118.0) {
        mask |= EmuButtons.up;
      } else if (angle > 28.0 && angle < 62.0) {
        mask |= EmuButtons.right | EmuButtons.down;
      } else if (angle > 118.0 && angle < 152.0) {
        mask |= EmuButtons.left | EmuButtons.down;
      } else if (angle < -28.0 && angle > -62.0) {
        mask |= EmuButtons.right | EmuButtons.up;
      } else if (angle < -118.0 && angle > -152.0) {
        mask |= EmuButtons.left | EmuButtons.up;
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
              size: 23,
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

/// Compact multi-touch Action cluster (B, A, plus enlarged Turbo TB / TA).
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
  final bool danger;
  final int badgeCount;
  final VoidCallback? onTap;

  const _OverlayPill({
    this.icon,
    this.label,
    this.highlighted = false,
    this.danger = false,
    this.badgeCount = 0,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final bg = danger
        ? const Color(0xFFEF4444).withValues(alpha: 0.28)
        : (highlighted
            ? const Color(0xFFD97706).withValues(alpha: 0.80)
            : Colors.white.withValues(alpha: 0.14));
    final fg = danger ? const Color(0xFFFCA5A5) : Colors.white;
    return GestureDetector(
      onTap: onTap,
      child: Stack(
        clipBehavior: Clip.none,
        children: [
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 8.5, vertical: 4.5),
            decoration: BoxDecoration(
              color: bg,
              borderRadius: BorderRadius.circular(999),
            ),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                if (icon != null) Icon(icon, size: 13.5, color: fg),
                if (icon != null && label != null) const SizedBox(width: 3.5),
                if (label != null)
                  Text(
                    label!,
                    style: TextStyle(
                      color: fg,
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
                padding:
                    const EdgeInsets.symmetric(horizontal: 4.5, vertical: 1),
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
