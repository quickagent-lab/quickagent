import 'package:flutter/material.dart';

import '../models/ai_models.dart';
import '../state/app_state.dart';
import '../theme/paper_tone.dart';
import '../widgets/common_widgets.dart';
import '../widgets/floating_game_bubble.dart';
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

    return PopScope(
      canPop: idx == 0,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop && idx != 0) {
          s.setBottomTab(0);
        }
      },
      child: Scaffold(
        key: _scaffoldKey,
        backgroundColor: p.bgCanvas,
        drawer: _AiSessionsDrawer(state: s),
        body: Stack(
          children: [
            SafeArea(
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
            FloatingGameBubble(state: s),
          ],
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
            // Drawer Brand Header with active mode pill
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 12, 10, 10),
              child: Row(
                children: [
                  const QLeafLogo(size: 22),
                  const SizedBox(width: 8),
                  Flexible(
                    child: Text(
                      'QuickAgent',
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        color: p.ink1,
                        fontSize: 16,
                        fontWeight: FontWeight.w700,
                        letterSpacing: -0.3,
                      ),
                    ),
                  ),
                  const SizedBox(width: 6),
                  Container(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 7,
                      vertical: 2,
                    ),
                    decoration: BoxDecoration(
                      color: s.aiMode == AiWorkMode.remotePc
                          ? p.brandMist
                          : p.bgTint,
                      borderRadius: BorderRadius.circular(999),
                    ),
                    child: Text(
                      s.aiMode == AiWorkMode.remotePc ? '远程' : '云端',
                      style: TextStyle(
                        color: s.aiMode == AiWorkMode.remotePc
                            ? p.brandDeep
                            : p.ink2,
                        fontSize: 11,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                  const SizedBox(width: 4),
                  IconButton(
                    visualDensity: VisualDensity.compact,
                    icon: Icon(Icons.close_rounded, size: 19, color: p.ink3),
                    onPressed: () => Navigator.pop(context),
                  ),
                ],
              ),
            ),
            // Ink-black `+ 新会话` CTA scoped to current mode
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16),
              child: InkPillButton(
                palette: p,
                label: s.aiMode == AiWorkMode.cloud ? '新建云端对话' : '新建远程会话',
                icon: Icons.add_rounded,
                fullWidth: true,
                onTap: () {
                  s.startNewAiSession();
                  Navigator.pop(context);
                },
              ),
            ),
            const SizedBox(height: 16),
            // Mode-scoped scrollable session list (Cloud and Remote are completely isolated!)
            Expanded(
              child: ListView(
                padding: const EdgeInsets.symmetric(horizontal: 14),
                children: s.aiMode == AiWorkMode.cloud
                    ? [
                        if (s.hasOnlineCloud) ...[
                          Padding(
                            padding: const EdgeInsets.symmetric(horizontal: 6),
                            child: Row(
                              children: [
                                Text(
                                  '云端项目工作区',
                                  style: TextStyle(
                                    color: p.ink3,
                                    fontSize: 11.5,
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                                const Spacer(),
                                GestureDetector(
                                  onTap: () => _promptCreateCloudWorkspace(context, s),
                                  child: Text(
                                    '+ 新建项目',
                                    style: TextStyle(
                                      color: p.brandDeep,
                                      fontSize: 11.8,
                                      fontWeight: FontWeight.w600,
                                    ),
                                  ),
                                ),
                              ],
                            ),
                          ),
                          const SizedBox(height: 6),
                          Wrap(
                            spacing: 6,
                            runSpacing: 6,
                            children: s.cloudWorkspaces.map((ws) {
                              final on = ws.name == s.activeCloudNode.workspace;
                              return GestureDetector(
                                onTap: () async {
                                  Navigator.pop(context);
                                  final err = await s.switchCloudWorkspace(ws.name);
                                  if (context.mounted && err != null) {
                                    ScaffoldMessenger.of(context).showSnackBar(
                                      SnackBar(content: Text(err)),
                                    );
                                  }
                                },
                                child: Container(
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 10,
                                    vertical: 5.5,
                                  ),
                                  decoration: BoxDecoration(
                                    color: on ? p.brandMist : p.bgTint,
                                    borderRadius: BorderRadius.circular(10),
                                  ),
                                  child: Row(
                                    mainAxisSize: MainAxisSize.min,
                                    children: [
                                      const QaFileIcon(
                                        'folder',
                                        size: 14,
                                        isDir: true,
                                        openDir: true,
                                      ),
                                      const SizedBox(width: 5),
                                      Text(
                                        ws.name,
                                        style: TextStyle(
                                          color: on ? p.brandDeep : p.ink1,
                                          fontSize: 12,
                                          fontWeight: on
                                              ? FontWeight.w700
                                              : FontWeight.w500,
                                        ),
                                      ),
                                    ],
                                  ),
                                ),
                              );
                            }).toList(),
                          ),
                          const SizedBox(height: 14),
                        ],
                        _DrawerSectionHeader(
                          palette: p,
                          title: '云端对话',
                          count: cloudList.length,
                        ),
                        const SizedBox(height: 6),
                        if (cloudList.isEmpty)
                          Padding(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 8,
                              vertical: 18,
                            ),
                            child: Text(
                              '暂无云端对话，点击上方新建开始',
                              style: TextStyle(color: p.ink3, fontSize: 12.5),
                            ),
                          )
                        else
                          ...cloudList.map((sess) => _SessionRow(
                                palette: p,
                                session: sess,
                                active: s.activeCloudSessionId == sess.id,
                                onTap: () {
                                  s.selectAiSession(sess);
                                  Navigator.pop(context);
                                },
                              )),
                        const SizedBox(height: 16),
                      ]
                    : [
                        _DrawerSectionHeader(
                          palette: p,
                          title: '远程电脑工作区',
                          count: remoteList.length,
                        ),
                        const SizedBox(height: 6),
                        if (remoteByWs.isEmpty)
                          Padding(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 8,
                              vertical: 18,
                            ),
                            child: Text(
                              '暂未检测到在线电脑会话',
                              style: TextStyle(color: p.ink3, fontSize: 12.5),
                            ),
                          )
                        else
                          ...remoteByWs.entries.expand((entry) => [
                                Padding(
                                  padding:
                                      const EdgeInsets.fromLTRB(6, 6, 6, 4),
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
                                        style: TextStyle(
                                          color: p.ink3,
                                          fontSize: 11.5,
                                        ),
                                      ),
                                    ],
                                  ),
                                ),
                                ...entry.value.map((sess) => Padding(
                                      padding: const EdgeInsets.only(left: 10),
                                      child: _SessionRow(
                                        palette: p,
                                        session: sess,
                                        active:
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

Future<void> _promptCreateCloudWorkspace(
  BuildContext context,
  AppState s,
) async {
  final p = s.palette;
  final ctrl = TextEditingController();
  bool initGit = true;
  final result = await showDialog<({String name, bool initGit})>(
    context: context,
    builder: (ctx) => StatefulBuilder(
      builder: (ctx, setDlg) => AlertDialog(
        backgroundColor: p.bgPaper,
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
        title: Text(
          '新建云端项目',
          style: TextStyle(
            color: p.ink1,
            fontSize: 15.5,
            fontWeight: FontWeight.w700,
          ),
        ),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              '在 122 服务器 /yunpan/workspace/ 下创建文件夹：',
              style: TextStyle(color: p.ink3, fontSize: 12),
            ),
            const SizedBox(height: 10),
            Container(
              padding: const EdgeInsets.symmetric(horizontal: 12),
              decoration: BoxDecoration(
                color: p.bgTint,
                borderRadius: BorderRadius.circular(12),
              ),
              child: TextField(
                controller: ctrl,
                autofocus: true,
                style: TextStyle(color: p.ink1, fontSize: 14),
                decoration: InputDecoration(
                  hintText: '输入项目文件夹名…',
                  hintStyle: TextStyle(color: p.ink4, fontSize: 13),
                  border: InputBorder.none,
                ),
                onSubmitted: (v) =>
                    Navigator.pop(ctx, (name: v, initGit: initGit)),
              ),
            ),
            const SizedBox(height: 6),
            Row(
              children: [
                Checkbox(
                  value: initGit,
                  activeColor: p.brand,
                  onChanged: (v) => setDlg(() => initGit = v ?? true),
                ),
                Expanded(
                  child: Text(
                    '初始化 Git 仓库',
                    style: TextStyle(color: p.ink2, fontSize: 12.2),
                  ),
                ),
              ],
            ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: Text('取消', style: TextStyle(color: p.ink3)),
          ),
          InkPillButton(
            palette: p,
            label: '创建',
            compact: true,
            onTap: () => Navigator.pop(ctx, (name: ctrl.text, initGit: initGit)),
          ),
        ],
      ),
    ),
  );
  ctrl.dispose();
  if (result == null || result.name.trim().isEmpty) return;
  final err = await s.createCloudWorkspace(
    result.name.trim(),
    initGit: result.initGit,
  );
  if (context.mounted) {
    Navigator.pop(context);
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(err ?? '已创建并切换到云端项目：${result.name.trim()}'),
      ),
    );
  }
}
