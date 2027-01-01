import 'package:flutter/material.dart';

import '../models/ai_models.dart';
import '../services/quickbox_service.dart';
import '../state/app_state.dart';
import '../theme/paper_tone.dart';
import '../widgets/avatar_picker_sheet.dart';
import '../widgets/common_widgets.dart';
import 'game_player_screen.dart';
import 'retro_console_screen.dart';

/// Tab 2: Me / Settings — Borderless Pure-Paper redesign (zero hard borders, whisper-soft shadows only).
class MeScreen extends StatelessWidget {
  final AppState state;
  const MeScreen({super.key, required this.state});

  @override
  Widget build(BuildContext context) {
    final s = state;
    final p = s.palette;
    final name = s.device?.name ?? '梁辰';
    final server = s.device?.server ?? 'http://192.168.99.122:41201';
    final onlineDesktops = s.desktopNodes.where((n) => n.online).length;

    return StarrySkyBackdrop(
      palette: p,
      bottomMist: false,
      child: ListView(
        padding: const EdgeInsets.fromLTRB(18, 16, 18, 28),
        children: [
          // Airy Header Title with Back button to AI Work
          Padding(
            padding: const EdgeInsets.only(bottom: 14),
            child: Row(
              children: [
                InkWell(
                  key: const Key('me_back_btn'),
                  onTap: () => s.setBottomTab(0),
                  borderRadius: BorderRadius.circular(12),
                  child: Padding(
                    padding: const EdgeInsets.all(4),
                    child: Icon(
                      Icons.chevron_left_rounded,
                      size: 26,
                      color: p.ink1,
                    ),
                  ),
                ),
                const SizedBox(width: 4),
                Text(
                  '我的',
                  style: TextStyle(
                    color: p.ink1,
                    fontSize: 22,
                    fontWeight: FontWeight.w700,
                    letterSpacing: -0.4,
                  ),
                ),
              ],
            ),
          ),

          // Hero Account & Server Card (Pure White Floating Shadow, Zero Border)
          ShadowPaperCard(
            palette: p,
            elevated: true,
            radius: 22,
            padding: const EdgeInsets.all(18),
            child: Column(
              children: [
                Row(
                  children: [
                    InkWell(
                      key: const Key('me_avatar_btn'),
                      onTap: () => showAvatarPickerSheet(context, s),
                      borderRadius: BorderRadius.circular(999),
                      child: Stack(
                        clipBehavior: Clip.none,
                        children: [
                          Container(
                            padding: const EdgeInsets.all(3),
                            decoration: BoxDecoration(
                              color: p.brandMist,
                              shape: BoxShape.circle,
                            ),
                            child: QaAvatar(
                              avatarKey: s.meAvatar,
                              name: name,
                              size: 52,
                            ),
                          ),
                          Positioned(
                            right: -1,
                            bottom: -1,
                            child: Container(
                              padding: const EdgeInsets.all(3),
                              decoration: BoxDecoration(
                                color: p.bgPaper,
                                shape: BoxShape.circle,
                                boxShadow: p.cardShadow,
                              ),
                              child: Icon(
                                Icons.edit_rounded,
                                size: 11,
                                color: p.brandDeep,
                              ),
                            ),
                          ),
                        ],
                      ),
                    ),
                    const SizedBox(width: 14),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Row(
                            children: [
                              Text(
                                name,
                                style: TextStyle(
                                  color: p.ink1,
                                  fontSize: 18,
                                  fontWeight: FontWeight.w700,
                                  letterSpacing: -0.3,
                                ),
                              ),
                              const SizedBox(width: 8),
                              Container(
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 8,
                                  vertical: 2.5,
                                ),
                                decoration: BoxDecoration(
                                  color: s.device != null
                                      ? p.brandMist
                                      : p.ochreSoft,
                                  borderRadius: BorderRadius.circular(999),
                                ),
                                child: Text(
                                  s.device != null ? '已连真服' : '演示模式',
                                  style: TextStyle(
                                    color: s.device != null
                                        ? p.brandDeep
                                        : p.ochre,
                                    fontSize: 10.5,
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                              ),
                            ],
                          ),
                          const SizedBox(height: 5),
                          Row(
                            children: [
                              const QaAssetIcon(
                                'assets/ui/icon_server_25d.png',
                                size: 15,
                              ),
                              const SizedBox(width: 5),
                              Expanded(
                                child: Text(
                                  server
                                      .replaceFirst('http://', '')
                                      .replaceFirst('https://', ''),
                                  overflow: TextOverflow.ellipsis,
                                  style: TextStyle(
                                    color: p.ink3,
                                    fontSize: 12,
                                    fontFamily: 'monospace',
                                  ),
                                ),
                              ),
                            ],
                          ),
                        ],
                      ),
                    ),
                    InkPillButton(
                      palette: p,
                      label: s.device != null ? '切服' : '登录',
                      compact: true,
                      onTap: s.logout,
                    ),
                  ],
                ),
                const SizedBox(height: 16),
                // Soft stat tiles inside card (no hard lines)
                Row(
                  children: [
                    _QuickStat(
                      palette: p,
                      value: '$onlineDesktops',
                      label: '在线电脑',
                      accent: true,
                      onTap: () {
                        s.setAiMode(AiWorkMode.remotePc);
                        s.setBottomTab(0);
                      },
                    ),
                    const SizedBox(width: 10),
                    _QuickStat(
                      palette: p,
                      value: '${s.rooms.length}',
                      label: '聊天会话',
                      onTap: () => s.setBottomTab(1),
                    ),
                    const SizedBox(width: 10),
                    _QuickStat(
                      palette: p,
                      value: '${s.savedProfiles.length}',
                      label: '记住服务器',
                      onTap: s.logout,
                    ),
                  ],
                ),
              ],
            ),
          ),

          const SizedBox(height: 22),
          Padding(
            padding: const EdgeInsets.only(left: 4, bottom: 10),
            child: Text(
              '纸张主题（同步桌面 PaperTone）',
              style: TextStyle(
                color: p.ink3,
                fontSize: 12,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
          Row(
            children: PaperTone.values.map((t) {
              final on = s.tone == t;
              final swatch = t.palette;
              return Expanded(
                child: Padding(
                  padding: EdgeInsets.only(right: t == PaperTone.flatInk ? 0 : 10),
                  child: ShadowPaperCard(
                    palette: p,
                    active: on,
                    color: on ? p.brandMist : p.bgPaper,
                    radius: 18,
                    padding: const EdgeInsets.symmetric(vertical: 13),
                    onTap: () => s.setTone(t),
                    child: Column(
                      children: [
                        Container(
                          width: 26,
                          height: 26,
                          decoration: BoxDecoration(
                            color: swatch.bgPaper,
                            shape: BoxShape.circle,
                            boxShadow: p.cardShadow,
                          ),
                          child: on
                              ? Icon(
                                  Icons.check_rounded,
                                  size: 14,
                                  color: swatch.brand,
                                )
                              : null,
                        ),
                        const SizedBox(height: 8),
                        Text(
                          t.label,
                          style: TextStyle(
                            color: on ? p.brandDeep : p.ink2,
                            fontSize: 12.5,
                            fontWeight: on ? FontWeight.w700 : FontWeight.w500,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              );
            }).toList(),
          ),

          const SizedBox(height: 22),
          Padding(
            padding: const EdgeInsets.only(left: 4, bottom: 10),
            child: Text(
              '工作台与连接',
              style: TextStyle(
                color: p.ink3,
                fontSize: 12,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
          ShadowPaperCard(
            palette: p,
            radius: 20,
            padding: const EdgeInsets.symmetric(vertical: 6, horizontal: 6),
            child: Column(
              children: [
                _CleanMenuTile(
                  palette: p,
                  iconPath: 'assets/dock/workbench.png',
                  title: '在线桌面节点',
                  trailing: s.activeDesktop.name,
                  trailingColor: p.brandDeep,
                  onTap: () {
                    s.setAiMode(AiWorkMode.remotePc);
                    s.setBottomTab(0);
                  },
                ),
                _CleanMenuTile(
                  palette: p,
                  iconPath: 'assets/ui/icon_server_25d.png',
                  title: 'QuickBox 加密通道',
                  trailing: s.quickBoxState.isConnected
                      ? '已加密 · ${s.parsedQuickBox?.protocolBadge ?? 'VLESS'}'
                      : (s.quickBoxUri.isNotEmpty ? '未连接' : '未配置'),
                  trailingColor:
                      s.quickBoxState.isConnected ? p.brandDeep : p.ink3,
                  onTap: () => _showQuickBoxSheet(context, s),
                ),
                _CleanMenuTile(
                  palette: p,
                  iconPath: 'assets/ui/icon_server_25d.png',
                  title: '多服务器切换',
                  trailing: '${s.savedProfiles.length} 个配置',
                  onTap: s.logout,
                ),
                _CleanMenuTile(
                  palette: p,
                  iconPath: 'assets/ui/icon_password_25d.png',
                  title: '记住账号与密码',
                  trailing: s.rememberLogin ? '已开启' : '已关闭',
                  trailingColor: s.rememberLogin ? p.brandDeep : p.ink3,
                  onTap: () => s.setRememberLogin(!s.rememberLogin),
                ),
                _CleanMenuTile(
                  palette: p,
                  iconPath: 'assets/dock/hub.png',
                  title: '离线下载与断点缓存',
                  trailing: '${s.downloads.length} 项',
                  onTap: () => ScaffoldMessenger.of(context).showSnackBar(
                    const SnackBar(
                      content: Text('已启用 HTTP Range 断点续传，暂停后保留本地分片'),
                    ),
                  ),
                ),
              ],
            ),
          ),

          const SizedBox(height: 18),
          // Retro Game Console card — jumps directly back to running cartridge when inserted!
          AnimatedBuilder(
            animation: s.gameSession,
            builder: (context, _) {
              final running = s.gameSession.hasCartridge;
              return ShadowPaperCard(
                palette: p,
                radius: 20,
                padding: const EdgeInsets.all(15),
                onTap: () => Navigator.of(context).push(
                  MaterialPageRoute<void>(
                    builder: (_) => running
                        ? GamePlayerScreen(
                            state: s,
                            palette: p,
                            resumeActive: true,
                          )
                        : RetroConsoleScreen(state: s),
                  ),
                ),
                child: Row(
                  children: [
                    const QaAssetIcon('assets/studio/nes.png', size: 40),
                    const SizedBox(width: 13),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Row(
                            children: [
                              Text(
                                '复古游戏机',
                                style: TextStyle(
                                  color: p.ink1,
                                  fontSize: 14.5,
                                  fontWeight: FontWeight.w700,
                                ),
                              ),
                              const SizedBox(width: 8),
                              Container(
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 8,
                                  vertical: 2.5,
                                ),
                                decoration: BoxDecoration(
                                  color: running ? p.ochreSoft : p.brandMist,
                                  borderRadius: BorderRadius.circular(999),
                                ),
                                child: Text(
                                  running ? '正在运行' : 'NES · GBA 云端库',
                                  style: TextStyle(
                                    color: running ? p.ochre : p.brandDeep,
                                    fontSize: 10.5,
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                              ),
                            ],
                          ),
                          const SizedBox(height: 3),
                          Text(
                            running
                                ? '${s.gameSession.title} · 点此立即回到游戏画面'
                                : '云端 ROM 即点即下 · 原生 60fps · 多点触控 & 即时存档',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(color: p.ink3, fontSize: 12),
                          ),
                        ],
                      ),
                    ),
                    Icon(Icons.chevron_right_rounded, color: p.ink3, size: 19),
                  ],
                ),
              );
            },
          ),
        ],
      ),
    );
  }
}

class _QuickStat extends StatelessWidget {
  final PaperPalette palette;
  final String value;
  final String label;
  final bool accent;
  final VoidCallback onTap;

  const _QuickStat({
    required this.palette,
    required this.value,
    required this.label,
    this.accent = false,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return Expanded(
      child: Material(
        color: accent ? palette.brandMist : palette.bgTint,
        borderRadius: BorderRadius.circular(14),
        child: InkWell(
          onTap: onTap,
          borderRadius: BorderRadius.circular(14),
          child: Padding(
            padding: const EdgeInsets.symmetric(vertical: 10),
            child: Column(
              children: [
                Text(
                  value,
                  style: TextStyle(
                    color: accent ? palette.brandDeep : palette.ink1,
                    fontSize: 16,
                    fontWeight: FontWeight.w700,
                  ),
                ),
                const SizedBox(height: 2),
                Text(
                  label,
                  style: TextStyle(color: palette.ink3, fontSize: 11),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _CleanMenuTile extends StatelessWidget {
  final PaperPalette palette;
  final String iconPath;
  final String title;
  final String trailing;
  final Color? trailingColor;
  final VoidCallback onTap;

  const _CleanMenuTile({
    required this.palette,
    required this.iconPath,
    required this.title,
    required this.trailing,
    this.trailingColor,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return Material(
      color: Colors.transparent,
      borderRadius: BorderRadius.circular(14),
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(14),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 12),
          child: Row(
            children: [
              QaAssetIcon(iconPath, size: 22),
              const SizedBox(width: 12),
              Text(
                title,
                maxLines: 1,
                softWrap: false,
                style: TextStyle(
                  color: palette.ink1,
                  fontSize: 13.8,
                  fontWeight: FontWeight.w500,
                ),
              ),
              const SizedBox(width: 14),
              Expanded(
                child: Text(
                  trailing,
                  maxLines: 1,
                  softWrap: false,
                  textAlign: TextAlign.right,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    color: trailingColor ?? palette.ink3,
                    fontSize: 12.5,
                    fontWeight: FontWeight.w500,
                  ),
                ),
              ),
              const SizedBox(width: 4),
              Icon(Icons.chevron_right_rounded, size: 17, color: palette.ink4),
            ],
          ),
        ),
      ),
    );
  }
}

void _showQuickBoxSheet(BuildContext context, AppState s) {
  final ctrl = TextEditingController(text: s.quickBoxUri);
  showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    backgroundColor: Colors.transparent,
    builder: (ctx) => StatefulBuilder(
      builder: (ctx, setSheet) {
        final p = s.palette;
        final parsed = VlessEndpoint.tryParse(ctrl.text);
        final connected = s.quickBoxState.isConnected;
        return Padding(
          padding: EdgeInsets.only(
            bottom: MediaQuery.of(ctx).viewInsets.bottom,
          ),
          child: Container(
            margin: const EdgeInsets.fromLTRB(12, 0, 12, 12),
            padding: const EdgeInsets.fromLTRB(20, 18, 20, 20),
            decoration: BoxDecoration(
              color: p.bgPaper,
              borderRadius: BorderRadius.circular(24),
              boxShadow: p.floatShadow,
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    Container(
                      width: 30,
                      height: 30,
                      decoration: BoxDecoration(
                        color: p.brandMist,
                        borderRadius: BorderRadius.circular(10),
                      ),
                      child: Icon(
                        Icons.bolt_rounded,
                        size: 18,
                        color: p.brandDeep,
                      ),
                    ),
                    const SizedBox(width: 10),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            'QuickBox 加密通道',
                            style: TextStyle(
                              color: p.ink1,
                              fontSize: 16,
                              fontWeight: FontWeight.w700,
                            ),
                          ),
                          Text(
                            '仅作用于本 App 内通信，不占用手机系统 VPN',
                            style: TextStyle(color: p.ink3, fontSize: 11.5),
                          ),
                        ],
                      ),
                    ),
                    Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 9,
                        vertical: 3,
                      ),
                      decoration: BoxDecoration(
                        color: connected ? p.brandMist : p.bgCanvas,
                        borderRadius: BorderRadius.circular(999),
                      ),
                      child: Text(
                        connected ? '已加密' : '未连接',
                        style: TextStyle(
                          color: connected ? p.brandDeep : p.ink3,
                          fontSize: 11,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 14),
                Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 12,
                    vertical: 6,
                  ),
                  decoration: BoxDecoration(
                    color: p.bgCanvas,
                    borderRadius: BorderRadius.circular(14),
                  ),
                  child: TextField(
                    controller: ctrl,
                    maxLines: 3,
                    minLines: 2,
                    onChanged: (_) => setSheet(() {}),
                    style: TextStyle(
                      color: p.ink1,
                      fontSize: 12,
                      fontFamily: 'monospace',
                    ),
                    decoration: InputDecoration(
                      border: InputBorder.none,
                      hintText: '粘贴 vless:// 或 qb:// 节点链接…',
                      hintStyle: TextStyle(color: p.ink4, fontSize: 12),
                    ),
                  ),
                ),
                if (parsed != null) ...[
                  const SizedBox(height: 8),
                  Text(
                    '已识别：${parsed.protocolBadge} · ${parsed.host}:${parsed.port} (${parsed.displayLabel})',
                    style: TextStyle(
                      color: p.brandDeep,
                      fontSize: 11.5,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                ],
                if (s.quickBoxState.message.isNotEmpty) ...[
                  const SizedBox(height: 8),
                  Text(
                    s.quickBoxState.message,
                    style: TextStyle(
                      color: s.quickBoxState.status == QuickBoxStatus.error
                          ? p.coral
                          : p.ink2,
                      fontSize: 12,
                    ),
                  ),
                ],
                const SizedBox(height: 16),
                Row(
                  children: [
                    if (connected)
                      Expanded(
                        child: ShadowPaperCard(
                          palette: p,
                          color: p.coralSoft,
                          radius: 999,
                          padding: const EdgeInsets.symmetric(vertical: 11),
                          onTap: () async {
                            await s.disconnectQuickBox();
                            setSheet(() {});
                          },
                          child: Center(
                            child: Text(
                              '断开通道',
                              style: TextStyle(
                                color: p.coral,
                                fontSize: 13,
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                          ),
                        ),
                      ),
                    if (connected) const SizedBox(width: 10),
                    Expanded(
                      child: InkPillButton(
                        palette: p,
                        label: s.quickBoxBusy
                            ? '正在建立加密通道…'
                            : (connected ? '重新连接' : '连接并启用加密'),
                        fullWidth: true,
                        onTap: s.quickBoxBusy
                            ? null
                            : () async {
                                setSheet(() {});
                                await s.connectQuickBox(overrideUri: ctrl.text);
                                setSheet(() {});
                              },
                      ),
                    ),
                  ],
                ),
              ],
            ),
          ),
        );
      },
    ),
  );
}
