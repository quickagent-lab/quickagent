import 'package:flutter/material.dart';

import '../models/ai_models.dart';
import '../state/app_state.dart';
import '../theme/paper_tone.dart';
import '../widgets/common_widgets.dart';
import 'ai_work_screen.dart';
import 'hub_screen.dart';
import 'me_screen.dart';

/// Root 3-tab shell: AI 工作 / Hub (聊天+云盘) / 我的
/// Includes Gemini-style borderless Pure-Paper left Drawer for AI session history & workspaces!
class HomeShell extends StatefulWidget {
  final AppState state;
  const HomeShell({super.key, required this.state});

  @override
  State<HomeShell> createState() => _HomeShellState();
}

class _HomeShellState extends State<HomeShell> {
  final GlobalKey<ScaffoldState> _scaffoldKey = GlobalKey<ScaffoldState>();

  @override
  Widget build(BuildContext context) {
    final s = widget.state;
    final p = s.palette;
    final idx = s.bottomTabIndex;

    return Scaffold(
      key: _scaffoldKey,
      backgroundColor: p.bgCanvas,
      drawer: _AiSessionsDrawer(state: s),
      body: SafeArea(
        bottom: false,
        child: IndexedStack(
          index: idx,
          children: [
            AiWorkScreen(
              state: s,
              onOpenDrawer: () => _scaffoldKey.currentState?.openDrawer(),
            ),
            HubScreen(state: s),
            MeScreen(state: s),
          ],
        ),
      ),
      // Borderless Pure-Paper bottom bar lifted by whisper-soft shadow only
      bottomNavigationBar: Container(
        decoration: BoxDecoration(
          color: p.bgPaper,
          boxShadow: [
            BoxShadow(
              color: Colors.black.withValues(alpha: s.tone.isDark ? 0.35 : 0.05),
              blurRadius: 20,
              offset: const Offset(0, -4),
            ),
          ],
        ),
        padding: const EdgeInsets.fromLTRB(16, 7, 16, 10),
        child: SafeArea(
          top: false,
          child: Row(
            children: [
              _TabItem(
                palette: p,
                assetPath: 'assets/dock/home.png',
                label: 'AI 工作',
                active: idx == 0,
                onTap: () => s.setBottomTab(0),
              ),
              _TabItem(
                palette: p,
                assetPath: 'assets/dock/hub.png',
                label: '聊天',
                active: idx == 1,
                showBadge: s.rooms.isNotEmpty,
                onTap: () => s.setBottomTab(1),
              ),
              _TabItem(
                palette: p,
                assetPath: 'assets/dock/me.png',
                label: '我的',
                active: idx == 2,
                onTap: () => s.setBottomTab(2),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _AiSessionsDrawer extends StatelessWidget {
  final AppState state;
  const _AiSessionsDrawer({required this.state});

  @override
  Widget build(BuildContext context) {
    final s = state;
    final p = s.palette;
    final cloudList = s.sessionsForMode(AiWorkMode.cloud);
    final remoteList = s.sessionsForMode(AiWorkMode.remotePc);

    // Group remote sessions by workspace name just like desktop-iced left sidebar
    final Map<String, List<AiChatSession>> remoteByWs = {};
    for (final item in remoteList) {
      remoteByWs.putIfAbsent(item.workspace, () => []).add(item);
    }

    return Drawer(
      width: 306,
      backgroundColor: p.bgPaper,
      elevation: 14,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.horizontal(right: Radius.circular(26)),
      ),
      child: SafeArea(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            // Drawer Brand Header
            Padding(
              padding: const EdgeInsets.fromLTRB(18, 14, 14, 12),
              child: Row(
                children: [
                  const QLeafLogo(size: 24),
                  const SizedBox(width: 9),
                  Text(
                    'QuickAgent',
                    style: TextStyle(
                      color: p.ink1,
                      fontSize: 16.5,
                      fontWeight: FontWeight.w700,
                      letterSpacing: -0.3,
                    ),
                  ),
                  const Spacer(),
                  IconButton(
                    icon: Icon(Icons.close_rounded, size: 19, color: p.ink3),
                    onPressed: () => Navigator.pop(context),
                  ),
                ],
              ),
            ),
            // Ink-black `+ 新会话` CTA matching desktop-iced
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16),
              child: InkPillButton(
                palette: p,
                label: '新会话',
                icon: Icons.add_rounded,
                fullWidth: true,
                onTap: () {
                  s.startNewAiSession();
                  Navigator.pop(context);
                },
              ),
            ),
            const SizedBox(height: 16),
            // Scrollable session history list
            Expanded(
              child: ListView(
                padding: const EdgeInsets.symmetric(horizontal: 14),
                children: [
                  _DrawerSectionHeader(
                    palette: p,
                    title: '云端对话',
                    count: cloudList.length,
                  ),
                  const SizedBox(height: 6),
                  ...cloudList.map((sess) => _SessionRow(
                        palette: p,
                        session: sess,
                        active: s.aiMode == AiWorkMode.cloud &&
                            s.activeCloudSessionId == sess.id,
                        onTap: () {
                          s.selectAiSession(sess);
                          Navigator.pop(context);
                        },
                      )),
                  const SizedBox(height: 16),
                  _DrawerSectionHeader(
                    palette: p,
                    title: '远程电脑工作区',
                    count: remoteList.length,
                  ),
                  const SizedBox(height: 6),
                  ...remoteByWs.entries.expand((entry) => [
                        Padding(
                          padding: const EdgeInsets.fromLTRB(6, 6, 6, 4),
                          child: Row(
                            children: [
                              const QaFileIcon(
                                'folder',
                                size: 16,
                                isDir: true,
                                openDir: true,
                              ),
                              const SizedBox(width: 7),
                              Expanded(
                                child: Text(
                                  entry.key,
                                  overflow: TextOverflow.ellipsis,
                                  style: TextStyle(
                                    color: p.ink1,
                                    fontSize: 12.8,
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                              ),
                              Text(
                                '${entry.value.length}',
                                style: TextStyle(color: p.ink3, fontSize: 11.5),
                              ),
                            ],
                          ),
                        ),
                        ...entry.value.map((sess) => Padding(
                              padding: const EdgeInsets.only(left: 10),
                              child: _SessionRow(
                                palette: p,
                                session: sess,
                                active: s.aiMode == AiWorkMode.remotePc &&
                                    s.activeRemoteSessionId == sess.id,
                                onTap: () {
                                  s.selectAiSession(sess);
                                  Navigator.pop(context);
                                },
                              ),
                            )),
                      ]),
                  const SizedBox(height: 16),
                ],
              ),
            ),
            // Bottom Account Pill inside Drawer
            Padding(
              padding: const EdgeInsets.fromLTRB(14, 6, 14, 14),
              child: ShadowPaperCard(
                palette: p,
                color: p.bgTint,
                radius: 16,
                padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
                onTap: () {
                  Navigator.pop(context);
                  s.setBottomTab(2);
                },
                child: Row(
                  children: [
                    QaAvatar(
                      avatarKey: s.meAvatar,
                      name: s.device?.name ?? '梁辰',
                      size: 30,
                    ),
                    const SizedBox(width: 10),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            s.device?.name ?? '梁辰',
                            style: TextStyle(
                              color: p.ink1,
                              fontSize: 13,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                          Text(
                            s.hubStatus,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(color: p.ink3, fontSize: 11),
                          ),
                        ],
                      ),
                    ),
                    Icon(Icons.chevron_right_rounded, size: 17, color: p.ink3),
                  ],
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _DrawerSectionHeader extends StatelessWidget {
  final PaperPalette palette;
  final String title;
  final int count;

  const _DrawerSectionHeader({
    required this.palette,
    required this.title,
    required this.count,
  });

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 6),
      child: Row(
        children: [
          Text(
            title,
            style: TextStyle(
              color: palette.ink3,
              fontSize: 11.5,
              fontWeight: FontWeight.w600,
            ),
          ),
          const Spacer(),
          Text(
            '$count',
            style: TextStyle(color: palette.ink4, fontSize: 11),
          ),
        ],
      ),
    );
  }
}

class _SessionRow extends StatelessWidget {
  final PaperPalette palette;
  final AiChatSession session;
  final bool active;
  final VoidCallback onTap;

  const _SessionRow({
    required this.palette,
    required this.session,
    required this.active,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final p = palette;
    return Padding(
      padding: const EdgeInsets.only(bottom: 4),
      child: Material(
        color: active ? p.brandMist : Colors.transparent,
        borderRadius: BorderRadius.circular(13),
        child: InkWell(
          onTap: onTap,
          borderRadius: BorderRadius.circular(13),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 9),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    if (active) ...[
                      Container(
                        width: 6,
                        height: 6,
                        decoration: BoxDecoration(
                          color: p.brand,
                          shape: BoxShape.circle,
                        ),
                      ),
                      const SizedBox(width: 6),
                    ],
                    Expanded(
                      child: Text(
                        session.title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          color: active ? p.brandDeep : p.ink1,
                          fontSize: 13,
                          fontWeight:
                              active ? FontWeight.w600 : FontWeight.w500,
                        ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 2),
                Text(
                  '${session.timeLabel} · ${session.model}',
                  style: TextStyle(color: p.ink3, fontSize: 11),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _TabItem extends StatelessWidget {
  final PaperPalette palette;
  final String assetPath;
  final String label;
  final bool active;
  final bool showBadge;
  final VoidCallback onTap;

  const _TabItem({
    required this.palette,
    required this.assetPath,
    required this.label,
    required this.active,
    this.showBadge = false,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return Expanded(
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(16),
        child: Container(
          padding: const EdgeInsets.symmetric(vertical: 6),
          decoration: BoxDecoration(
            color: active ? palette.brandMist : Colors.transparent,
            borderRadius: BorderRadius.circular(16),
          ),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Stack(
                clipBehavior: Clip.none,
                children: [
                  QaAssetIcon(
                    assetPath,
                    size: 24,
                    opacity: active ? 1.0 : 0.65,
                  ),
                  if (showBadge)
                    Positioned(
                      right: -4,
                      top: -2,
                      child: Container(
                        width: 7,
                        height: 7,
                        decoration: BoxDecoration(
                          color: palette.brand,
                          shape: BoxShape.circle,
                        ),
                      ),
                    ),
                ],
              ),
              const SizedBox(height: 3),
              Text(
                label,
                style: TextStyle(
                  color: active ? palette.brandDeep : palette.ink3,
                  fontSize: 11,
                  fontWeight: active ? FontWeight.w600 : FontWeight.w500,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
