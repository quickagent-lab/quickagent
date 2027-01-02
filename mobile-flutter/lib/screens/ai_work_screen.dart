import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_markdown_plus/flutter_markdown_plus.dart';

import '../models/ai_models.dart';
import '../state/app_state.dart';
import '../theme/paper_tone.dart';
import '../widgets/common_widgets.dart';
import '../widgets/composer_bar.dart';
import 'markdown_reader_screen.dart';
import 'remote_code_screen.dart';

/// Tab 0: AI Work (Cloud QuickAgent + Remote PC Control)
/// Gemini-style airy Pure-Paper header with left Drawer button, zero borders, soft shadows,
/// and real desktop-iced Material SVG file icons.
class AiWorkScreen extends StatefulWidget {
  final AppState state;
  final VoidCallback onOpenDrawer;

  const AiWorkScreen({
    super.key,
    required this.state,
    required this.onOpenDrawer,
  });

  @override
  State<AiWorkScreen> createState() => _AiWorkScreenState();
}

class _AiWorkScreenState extends State<AiWorkScreen> {
  final TextEditingController _inputCtrl = TextEditingController();
  final ScrollController _scrollCtrl = ScrollController();

  @override
  void dispose() {
    _inputCtrl.dispose();
    _scrollCtrl.dispose();
    super.dispose();
  }

  void _checkDraftSeed() {
    final seed = widget.state.composerDraftSeed;
    if (seed != null && seed.isNotEmpty) {
      _inputCtrl.text = seed;
      _inputCtrl.selection = TextSelection.collapsed(offset: seed.length);
      widget.state.consumeDraftSeed();
    }
  }

  void _handleSend() {
    final text = _inputCtrl.text.trim();
    if (text.isEmpty) return;
    _inputCtrl.clear();
    widget.state.sendAiPrompt(text);
    Future<void>.delayed(const Duration(milliseconds: 100), () {
      if (_scrollCtrl.hasClients) {
        _scrollCtrl.animateTo(
          _scrollCtrl.position.maxScrollExtent + 160,
          duration: const Duration(milliseconds: 220),
          curve: Curves.easeOut,
        );
      }
    });
  }

  Future<void> _openInlineLink(String text, String? href) async {
    final target = (href ?? '').trim();
    if (target.isEmpty) return;
    final s = widget.state;
    if (target.startsWith('http://') || target.startsWith('https://')) {
      Clipboard.setData(ClipboardData(text: target));
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('已复制链接：$target')),
      );
      return;
    }
    if (s.activeModeLive && s.activeModeOnline) {
      if (target.endsWith('/')) {
        _openRemoteCode(initialTab: 1);
        return;
      }
      final content = await s.loadRealRemoteFileContent(target);
      if (!mounted) return;
      if (content == null) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text('无法读取远程文件：$target')),
        );
        return;
      }
      final lower = target.toLowerCase();
      final isMd = lower.endsWith('.md') || lower.endsWith('.markdown');
      final body =
          isMd ? content : '```${_langForPath(target)}\n$content\n```';
      Navigator.push(
        context,
        MaterialPageRoute(
          builder: (_) => MarkdownReaderScreen(
            state: s,
            title: text.isNotEmpty ? '$text · $target' : target,
            markdown: body,
          ),
        ),
      );
    }
  }

  String _langForPath(String path) {
    final dot = path.lastIndexOf('.');
    if (dot < 0) return '';
    return switch (path.substring(dot + 1).toLowerCase()) {
      'rs' => 'rust',
      'py' => 'python',
      'js' => 'javascript',
      'ts' => 'typescript',
      'dart' => 'dart',
      'json' => 'json',
      'yaml' || 'yml' => 'yaml',
      'sh' => 'bash',
      'sql' => 'sql',
      _ => '',
    };
  }

  void _openRemoteCode({int initialTab = 0, int diffIndex = 0}) {
    Navigator.push(
      context,
      MaterialPageRoute(
        builder: (_) => RemoteCodeScreen(
          state: widget.state,
          initialTab: initialTab,
          initialDiffIndex: diffIndex,
        ),
      ),
    );
  }

  Future<void> _openCloudWorkspaceSheet() async {
    final s = widget.state;
    final p = s.palette;
    s.refreshCloudWorkspaces();
    await showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      backgroundColor: p.bgPaper,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (ctx) => AnimatedBuilder(
        animation: s,
        builder: (ctx, _) {
          final workspaces = s.cloudWorkspaces;
          final currentWs = s.activeCloudNode.workspace;
          return SafeArea(
            top: false,
            child: Padding(
              padding: const EdgeInsets.fromLTRB(20, 14, 20, 20),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Center(
                    child: Container(
                      width: 36,
                      height: 4,
                      margin: const EdgeInsets.only(bottom: 14),
                      decoration: BoxDecoration(
                        color: p.ink4.withValues(alpha: 0.5),
                        borderRadius: BorderRadius.circular(999),
                      ),
                    ),
                  ),
                  Row(
                    children: [
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              '云端项目工作区',
                              style: TextStyle(
                                color: p.ink1,
                                fontSize: 15.5,
                                fontWeight: FontWeight.w700,
                              ),
                            ),
                            Text(
                              s.hasOnlineCloud
                                  ? '${s.activeCloudNode.name} · /yunpan/workspace'
                                  : '云端服务器节点未在线',
                              style: TextStyle(color: p.ink3, fontSize: 11.8),
                            ),
                          ],
                        ),
                      ),
                      InkPillButton(
                        palette: p,
                        label: '新建项目',
                        icon: Icons.create_new_folder_outlined,
                        compact: true,
                        onTap: s.hasOnlineCloud
                            ? () {
                                Navigator.pop(ctx);
                                _promptCreateCloudProject();
                              }
                            : null,
                      ),
                    ],
                  ),
                  const SizedBox(height: 12),
                  if (!s.hasOnlineCloud)
                    Padding(
                      padding: const EdgeInsets.symmetric(vertical: 16),
                      child: Row(
                        children: [
                          Expanded(
                            child: Text(
                              '当前云端服务器未上线，请稍后刷新重试',
                              style: TextStyle(color: p.ink3, fontSize: 13),
                            ),
                          ),
                          InkPillButton(
                            palette: p,
                            label: '刷新',
                            compact: true,
                            onTap: () => s.syncRemoteNodesNow(),
                          ),
                        ],
                      ),
                    )
                  else
                    ConstrainedBox(
                      constraints: const BoxConstraints(maxHeight: 280),
                      child: ListView.separated(
                        shrinkWrap: true,
                        itemCount: workspaces.length,
                        separatorBuilder: (_, __) => const SizedBox(height: 8),
                        itemBuilder: (_, i) {
                          final ws = workspaces[i];
                          final active = ws.name == currentWs;
                          return ShadowPaperCard(
                            palette: p,
                            active: active,
                            color: active ? p.brandMist : p.bgPaper,
                            radius: 15,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 13,
                              vertical: 11,
                            ),
                            onTap: () async {
                              Navigator.pop(ctx);
                              final err = await s.switchCloudWorkspace(ws.name);
                              if (mounted) {
                                ScaffoldMessenger.of(context).showSnackBar(
                                  SnackBar(
                                    content: Text(err ?? '已切换到云端项目：${ws.name}'),
                                  ),
                                );
                              }
                            },
                            child: Row(
                              children: [
                                const QaFileIcon(
                                  'folder',
                                  size: 20,
                                  isDir: true,
                                  openDir: true,
                                ),
                                const SizedBox(width: 10),
                                Expanded(
                                  child: Column(
                                    crossAxisAlignment: CrossAxisAlignment.start,
                                    children: [
                                      Text(
                                        ws.name,
                                        style: TextStyle(
                                          color: active ? p.brandDeep : p.ink1,
                                          fontSize: 14,
                                          fontWeight: FontWeight.w600,
                                        ),
                                      ),
                                      Text(
                                        ws.isGit
                                            ? '${ws.path} · Git 仓库'
                                            : ws.path,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: TextStyle(
                                          color: p.ink3,
                                          fontSize: 11.2,
                                        ),
                                      ),
                                    ],
                                  ),
                                ),
                                if (active)
                                  Icon(
                                    Icons.check_rounded,
                                    color: p.brandDeep,
                                    size: 18,
                                  ),
                              ],
                            ),
                          );
                        },
                      ),
                    ),
                ],
              ),
            ),
          );
        },
      ),
    );
  }

  Future<void> _promptCreateCloudProject() async {
    final s = widget.state;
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
            '新建云端项目工作区',
            style: TextStyle(
              color: p.ink1,
              fontSize: 16,
              fontWeight: FontWeight.w700,
            ),
          ),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                '将在 122 服务器 /yunpan/workspace/ 下创建独立项目文件夹：',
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
                    hintText: '输入项目文件夹名（如 my-service）',
                    hintStyle: TextStyle(color: p.ink4, fontSize: 13),
                    border: InputBorder.none,
                  ),
                  onSubmitted: (v) =>
                      Navigator.pop(ctx, (name: v, initGit: initGit)),
                ),
              ),
              const SizedBox(height: 8),
              Row(
                children: [
                  Checkbox(
                    value: initGit,
                    activeColor: p.brand,
                    onChanged: (v) => setDlg(() => initGit = v ?? true),
                  ),
                  Expanded(
                    child: Text(
                      '自动初始化 Git 仓库（支持 Diff 审阅）',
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
              label: '创建并切换',
              compact: true,
              onTap: () =>
                  Navigator.pop(ctx, (name: ctrl.text, initGit: initGit)),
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
    if (mounted) {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(err ?? '已创建并切换到云端项目：${result.name.trim()}'),
        ),
      );
    }
  }

  void _openModeAndNodeSwitcher() {
    final s = widget.state;
    final p = s.palette;
    final isCloud = s.aiMode == AiWorkMode.cloud;
    showModalBottomSheet(
      context: context,
      backgroundColor: p.bgPaper,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (_) => SafeArea(
        top: false,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(20, 14, 20, 20),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Center(
                child: Container(
                  width: 36,
                  height: 4,
                  margin: const EdgeInsets.only(bottom: 14),
                  decoration: BoxDecoration(
                    color: p.ink4.withValues(alpha: 0.5),
                    borderRadius: BorderRadius.circular(999),
                  ),
                ),
              ),
              Text(
                '切换运行模式',
                style: TextStyle(
                  color: p.ink1,
                  fontSize: 15.5,
                  fontWeight: FontWeight.w700,
                ),
              ),
              const SizedBox(height: 12),
              // Option 1: Cloud QuickAgent
              ShadowPaperCard(
                palette: p,
                active: isCloud,
                color: isCloud ? p.brandMist : p.bgPaper,
                radius: 16,
                padding: const EdgeInsets.symmetric(
                  horizontal: 14,
                  vertical: 12,
                ),
                onTap: () {
                  s.setAiMode(AiWorkMode.cloud);
                  Navigator.pop(context);
                },
                child: Row(
                  children: [
                    const QaAssetIcon('assets/ui/icon_server_25d.png', size: 24),
                    const SizedBox(width: 12),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            '云端 QuickAgent',
                            style: TextStyle(
                              color: isCloud ? p.brandDeep : p.ink1,
                              fontSize: 14,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                          Text(
                            s.hasOnlineCloud
                                ? '${s.activeCloudNode.name} · 工作区 ${s.activeCloudNode.workspace} · 在线'
                                : '操作云端服务器项目 · 当前未检测到在线服务器节点',
                            style: TextStyle(color: p.ink3, fontSize: 12),
                          ),
                        ],
                      ),
                    ),
                    if (isCloud)
                      Icon(Icons.check_rounded, color: p.brandDeep, size: 19),
                  ],
                ),
              ),
              const SizedBox(height: 16),
              Text(
                '远程控制电脑',
                style: TextStyle(
                  color: p.ink3,
                  fontSize: 12,
                  fontWeight: FontWeight.w600,
                ),
              ),
              const SizedBox(height: 8),
              if (s.desktopNodes.isEmpty)
                Padding(
                  padding: const EdgeInsets.only(bottom: 10),
                  child: ShadowPaperCard(
                    palette: p,
                    color: p.bgPaper,
                    radius: 16,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 14,
                      vertical: 12,
                    ),
                    onTap: () {
                      s.setAiMode(AiWorkMode.remotePc);
                      s.syncRemoteNodesNow();
                      Navigator.pop(context);
                    },
                    child: Row(
                      children: [
                        Container(
                          width: 9,
                          height: 9,
                          decoration: BoxDecoration(
                            color: p.ink4,
                            shape: BoxShape.circle,
                          ),
                        ),
                        const SizedBox(width: 12),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                '暂无在线桌面端',
                                style: TextStyle(
                                  color: p.ink1,
                                  fontSize: 14,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                              Text(
                                '用最新电脑端 QuickAgent 登录同一 Hub 账号后自动上线',
                                style: TextStyle(color: p.ink3, fontSize: 12),
                              ),
                            ],
                          ),
                        ),
                        Icon(Icons.refresh_rounded, color: p.brandDeep, size: 18),
                      ],
                    ),
                  ),
                ),
              ...List.generate(s.desktopNodes.length, (i) {
                final node = s.desktopNodes[i];
                final selected = !isCloud && i == s.activeDesktopIdx;
                return Padding(
                  padding: const EdgeInsets.only(bottom: 10),
                  child: ShadowPaperCard(
                    palette: p,
                    active: selected,
                    color: selected ? p.brandMist : p.bgPaper,
                    radius: 16,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 14,
                      vertical: 12,
                    ),
                    onTap: () {
                      s.selectDesktopNode(i);
                      s.setAiMode(AiWorkMode.remotePc);
                      Navigator.pop(context);
                    },
                    child: Row(
                      children: [
                        Container(
                          width: 9,
                          height: 9,
                          decoration: BoxDecoration(
                            color: node.online ? p.brand : p.ink4,
                            shape: BoxShape.circle,
                          ),
                        ),
                        const SizedBox(width: 12),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                node.name,
                                style: TextStyle(
                                  color: selected ? p.brandDeep : p.ink1,
                                  fontSize: 14,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                              Text(
                                '${node.workspace} · ${node.online ? '在线 ${node.latencyMs}ms' : '离线'}',
                                style: TextStyle(color: p.ink3, fontSize: 12),
                              ),
                            ],
                          ),
                        ),
                        if (selected)
                          Icon(Icons.check_rounded, color: p.brandDeep, size: 19),
                      ],
                    ),
                  ),
                );
              }),
              if (s.activeHubShares.isNotEmpty) ...[
                const SizedBox(height: 4),
                Text(
                  '聊天实时共享会话（可接管）',
                  style: TextStyle(color: p.ink3, fontSize: 12),
                ),
                const SizedBox(height: 8),
                ...s.activeHubShares.map(
                  (sh) => ShadowPaperCard(
                    palette: p,
                    radius: 16,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 14,
                      vertical: 11,
                    ),
                    onTap: () {
                      Navigator.pop(context);
                      s.connectHubShare(sh);
                    },
                    child: Row(
                      children: [
                        const QaAssetIcon('assets/dock/hub.png', size: 22),
                        const SizedBox(width: 10),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                '${sh.hostName} · ${sh.title}',
                                style: TextStyle(
                                  color: p.ink1,
                                  fontSize: 13.5,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                              Text(
                                sh.workspace,
                                style: TextStyle(color: p.ink3, fontSize: 11.5),
                              ),
                            ],
                          ),
                        ),
                        Text(
                          '接入',
                          style: TextStyle(
                            color: p.brandDeep,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    _checkDraftSeed();
    final s = widget.state;
    final p = s.palette;
    final isRemote = s.aiMode == AiWorkMode.remotePc;
    final msgs = s.activeAiMessages;
    final userName = s.device?.name ?? '梁辰';

    return StarrySkyBackdrop(
      palette: p,
      child: Column(
        children: [
          // Gemini-inspired airy borderless top bar
          Padding(
            padding: const EdgeInsets.fromLTRB(12, 10, 14, 8),
            child: Row(
              children: [
                // Minimal two-line drawer icon (`=`) like Gemini App
                InkWell(
                  key: const Key('ai_drawer_btn'),
                  onTap: widget.onOpenDrawer,
                  borderRadius: BorderRadius.circular(12),
                  child: Padding(
                    padding: const EdgeInsets.all(8),
                    child: SizedBox(
                      width: 20,
                      height: 14,
                      child: Column(
                        mainAxisAlignment: MainAxisAlignment.spaceBetween,
                        children: [
                          Container(
                            height: 2,
                            decoration: BoxDecoration(
                              color: p.ink1,
                              borderRadius: BorderRadius.circular(2),
                            ),
                          ),
                          Container(
                            height: 2,
                            decoration: BoxDecoration(
                              color: p.ink1,
                              borderRadius: BorderRadius.circular(2),
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 4),
                // Title + Cloud / Remote PC dropdown switcher right in the header!
                Expanded(
                  child: Align(
                    alignment: Alignment.centerLeft,
                    child: InkWell(
                      key: const Key('ai_mode_switcher'),
                      onTap: _openModeAndNodeSwitcher,
                      borderRadius: BorderRadius.circular(12),
                      child: Padding(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 4,
                          vertical: 5,
                        ),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Flexible(
                              child: Text(
                                'QuickAgent',
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  color: p.ink1,
                                  fontSize: 16,
                                  fontWeight: FontWeight.w600,
                                  letterSpacing: -0.3,
                                ),
                              ),
                            ),
                            const SizedBox(width: 6),
                            Container(
                              padding: const EdgeInsets.symmetric(
                                horizontal: 8,
                                vertical: 2.5,
                              ),
                              decoration: BoxDecoration(
                                color: isRemote ? p.brandMist : p.bgTint,
                                borderRadius: BorderRadius.circular(999),
                              ),
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  if (isRemote) ...[
                                    Container(
                                      width: 6,
                                      height: 6,
                                      decoration: BoxDecoration(
                                        color: p.brand,
                                        shape: BoxShape.circle,
                                      ),
                                    ),
                                    const SizedBox(width: 4),
                                  ],
                                  Text(
                                    isRemote ? '远程' : '云端',
                                    style: TextStyle(
                                      color: isRemote ? p.brandDeep : p.ink2,
                                      fontSize: 12.5,
                                      fontWeight: FontWeight.w600,
                                    ),
                                  ),
                                  Icon(
                                    Icons.keyboard_arrow_down_rounded,
                                    size: 16,
                                    color: isRemote ? p.brandDeep : p.ink3,
                                  ),
                                ],
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 6),
                if (isRemote || s.cloudControlLive) ...[
                  ShadowPaperCard(
                    palette: p,
                    radius: 999,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 9,
                      vertical: 5,
                    ),
                    onTap: () => _openRemoteCode(initialTab: 0),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Icon(Icons.code_rounded, size: 15, color: p.ink1),
                        const SizedBox(width: 3),
                        Text(
                          '代码',
                          style: TextStyle(
                            color: p.ink1,
                            fontSize: 12,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ],
                    ),
                  ),
                  const SizedBox(width: 6),
                ],
                // Top-right 聊天 icon with live unread count badge
                InkWell(
                  key: const Key('header_chat_btn'),
                  onTap: () => s.setBottomTab(1),
                  borderRadius: BorderRadius.circular(12),
                  child: Padding(
                    padding: const EdgeInsets.all(5),
                    child: Stack(
                      clipBehavior: Clip.none,
                      children: [
                        const QaAssetIcon('assets/dock/hub.png', size: 25),
                        if (s.unreadChatBadgeCount > 0)
                          Positioned(
                            right: -6,
                            top: -5,
                            child: Container(
                              constraints: const BoxConstraints(
                                minWidth: 16,
                                minHeight: 16,
                              ),
                              padding: const EdgeInsets.symmetric(
                                horizontal: 4,
                                vertical: 1,
                              ),
                              decoration: BoxDecoration(
                                color: p.coral,
                                borderRadius: BorderRadius.circular(999),
                                boxShadow: p.cardShadow,
                              ),
                              alignment: Alignment.center,
                              child: Text(
                                s.unreadChatBadgeCount > 99
                                    ? '99+'
                                    : '${s.unreadChatBadgeCount}',
                                style: const TextStyle(
                                  color: Colors.white,
                                  fontSize: 9.5,
                                  fontWeight: FontWeight.w700,
                                  height: 1.0,
                                ),
                              ),
                            ),
                          ),
                      ],
                    ),
                  ),
                ),
                const SizedBox(width: 6),
                InkWell(
                  key: const Key('header_avatar_btn'),
                  onTap: () => s.setBottomTab(2),
                  borderRadius: BorderRadius.circular(999),
                  child: QaAvatar(
                    avatarKey: s.meAvatar,
                    name: userName,
                    size: 31,
                  ),
                ),
              ],
            ),
          ),

          // Main canvas: switching indicator, welcome, or grouped Pure-Paper editorial thread
          Expanded(
            child: s.activeModeSwitching
                ? Center(
                    child: Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 28),
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          SizedBox(
                            width: 28,
                            height: 28,
                            child: CircularProgressIndicator(
                              strokeWidth: 2.6,
                              color: p.brand,
                            ),
                          ),
                          const SizedBox(height: 14),
                          Text(
                            isRemote ? '正在切换桌面会话…' : '正在切换云端会话…',
                            style: TextStyle(
                              color: p.ink1,
                              fontSize: 15,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                          const SizedBox(height: 6),
                          Text(
                            s.activeAiSession.title,
                            textAlign: TextAlign.center,
                            maxLines: 2,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(color: p.ink3, fontSize: 12.5),
                          ),
                        ],
                      ),
                    ),
                  )
                : msgs.isEmpty
                    ? Center(
                        child: Padding(
                          padding: const EdgeInsets.symmetric(horizontal: 28),
                          child: Column(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              const QLeafLogo(size: 42),
                              const SizedBox(height: 18),
                              Text(
                                isRemote
                                    ? (s.hasOnlineDesktop
                                        ? '$userName，要控制电脑做什么？'
                                        : '暂未检测到在线电脑')
                                    : (s.hasOnlineCloud
                                        ? '$userName，要在云端服务器做什么？'
                                        : '云端服务器节点未在线'),
                                textAlign: TextAlign.center,
                                style: TextStyle(
                                  color: p.ink1,
                                  fontSize: 22,
                                  fontWeight: FontWeight.w600,
                                  letterSpacing: -0.4,
                                ),
                              ),
                              const SizedBox(height: 8),
                              Text(
                                isRemote
                                    ? (s.hasOnlineDesktop
                                        ? '当前已连 ${s.activeDesktop.name} · ${s.activeDesktop.workspace}'
                                        : '请在电脑上用最新 QuickAgent 登录同一 Hub 账号（${s.device?.server ?? ''}），上线后会自动出现在这里')
                                    : (s.hasOnlineCloud
                                        ? '当前已连 ${s.activeCloudNode.name} · 项目工作区 ${s.activeCloudNode.workspace}'
                                        : '请检查 122 服务器 quickagent-cloud-agent 与 quickagent-cloud-bridge 服务'),
                                textAlign: TextAlign.center,
                                style: TextStyle(color: p.ink3, fontSize: 12.5),
                              ),
                              if (isRemote && !s.hasOnlineDesktop && !s.demoMode) ...[
                                const SizedBox(height: 16),
                                InkPillButton(
                                  palette: p,
                                  label: '刷新在线电脑',
                                  compact: true,
                                  onTap: () => s.syncRemoteNodesNow(),
                                ),
                              ] else if (!isRemote && !s.demoMode) ...[
                                const SizedBox(height: 16),
                                Row(
                                  mainAxisAlignment: MainAxisAlignment.center,
                                  children: [
                                    if (s.hasOnlineCloud) ...[
                                      InkPillButton(
                                        palette: p,
                                        label: '切换 / 新建云端项目',
                                        icon: Icons.create_new_folder_outlined,
                                        compact: true,
                                        onTap: _openCloudWorkspaceSheet,
                                      ),
                                    ] else ...[
                                      InkPillButton(
                                        palette: p,
                                        label: '刷新云端服务器',
                                        compact: true,
                                        onTap: () => s.syncRemoteNodesNow(),
                                      ),
                                    ],
                                  ],
                                ),
                              ],
                            ],
                          ),
                        ),
                      )
                    : _buildTurnsList(s, p, msgs),
          ),

          // Live expandable Task Plan Bar (hidden on empty new chats)
          if (s.activePlanSteps.isNotEmpty && msgs.isNotEmpty)
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 4, 16, 6),
              child: _LiveTaskPlanBar(
                palette: p,
                steps: s.activePlanSteps,
              ),
            )
          else if (s.demoMode && msgs.isNotEmpty)
            Padding(
              padding: const EdgeInsets.fromLTRB(18, 2, 18, 6),
              child: _TaskPlanBar(palette: p),
            ),

          // Clean floating borderless composer (Cloud/Remote switch lives cleanly in header)
          QaComposerBar(
            palette: p,
            controller: _inputCtrl,
            placeholder: isRemote
                ? (s.hasOnlineDesktop
                    ? '指挥 ${s.activeDesktop.name}，或 @ 引用远程源码…'
                    : '等待电脑端 QuickAgent 上线…')
                : (s.hasOnlineCloud
                    ? '指挥云端服务器（${s.activeCloudNode.workspace}）跑项目或写代码…'
                    : '等待云端服务器节点上线…'),
            mode: s.aiMode,
            contextChipLabel: isRemote
                ? (s.hasOnlineDesktop
                    ? '${s.activeDesktop.name} · ${s.activeDesktop.workspace} · ${s.activeDesktop.latencyMs}ms'
                    : '暂无在线电脑 · 点击刷新')
                : (s.hasOnlineCloud
                    ? '${s.activeCloudNode.name} · ${s.activeCloudNode.workspace}'
                    : (s.demoMode ? '' : '云端服务器离线 · 点击刷新')),
            onTapContextChip: isRemote
                ? _openModeAndNodeSwitcher
                : (s.hasOnlineCloud
                    ? _openCloudWorkspaceSheet
                    : () => s.syncRemoteNodesNow()),
            permissionMode: s.permissionMode,
            onChangePermission: s.setPermissionMode,
            modelName: s.selectedModel,
            availableModels: s.availableModels,
            onChangeModel: s.setSelectedModel,
            onSend: _handleSend,
          ),
        ],
      ),
    );
  }

  Widget _buildTurnsList(
    AppState s,
    PaperPalette p,
    List<AiTurnMessage> msgs,
  ) {
    final turns = _groupIntoTurns(msgs);
    return ListView.separated(
      controller: _scrollCtrl,
      physics: const AlwaysScrollableScrollPhysics(),
      padding: const EdgeInsets.fromLTRB(18, 12, 18, 18),
      itemCount: turns.length,
      separatorBuilder: (_, __) => const SizedBox(height: 14),
      itemBuilder: (_, idx) {
        final turn = turns[idx];
        final isLatest = idx == turns.length - 1;
        return _TurnGroupCard(
          key: ValueKey('turn_${s.activeSessionId}_$idx'),
          palette: p,
          turnIndex: idx + 1,
          turn: turn,
          isLatest: isLatest,
          onOpenMarkdown: (title, md) {
            Navigator.push(
              context,
              MaterialPageRoute(
                builder: (_) => MarkdownReaderScreen(
                  state: s,
                  title: title,
                  markdown: md,
                ),
              ),
            );
          },
          onTapInlineLink: _openInlineLink,
          onOpenDiff: (fileIndex) => _openRemoteCode(
            initialTab: 0,
            diffIndex: fileIndex,
          ),
          onDecideApproval: (msgId, decision) =>
              s.decideApproval(msgId, decision),
          onRetry: () {
            final prompt = turn.userMsg?.text.trim() ?? '';
            if (prompt.isNotEmpty) {
              s.sendAiPrompt(prompt);
            } else {
              s.sendAiPrompt('继续');
            }
          },
        );
      },
    );
  }
}

class _ChatTurn {
  final AiTurnMessage? userMsg;
  final List<AiTurnMessage> toolMsgs = [];
  final List<AiTurnMessage> bodyMsgs = []; // assistant + error blocks

  _ChatTurn({this.userMsg});

  bool get hasError => bodyMsgs.any((m) => m.isError);

  String get summarySnippet {
    for (final m in bodyMsgs.reversed) {
      if (!m.isError && m.text.trim().isNotEmpty) {
        final clean = m.text
            .replaceAll(RegExp(r'```[\s\S]*?```'), '[代码块]')
            .replaceAll(RegExp(r'#+ '), '')
            .replaceAll(RegExp(r'\s+'), ' ')
            .trim();
        return clean.length > 90 ? '${clean.substring(0, 90)}…' : clean;
      }
    }
    if (hasError) {
      final err = bodyMsgs.lastWhere((m) => m.isError);
      return _parseErrorHeadline(err.text);
    }
    if (toolMsgs.isNotEmpty) {
      return '执行了 ${toolMsgs.length} 个工具步骤';
    }
    return '';
  }
}

List<_ChatTurn> _groupIntoTurns(List<AiTurnMessage> msgs) {
  final turns = <_ChatTurn>[];
  _ChatTurn? cur;
  for (final m in msgs) {
    if (m.isUser) {
      cur = _ChatTurn(userMsg: m);
      turns.add(cur);
    } else {
      cur ??= _ChatTurn();
      if (!turns.contains(cur)) turns.add(cur);
      if (m.isTool) {
        cur.toolMsgs.add(m);
      } else {
        cur.bodyMsgs.add(m);
      }
    }
  }
  return turns;
}

String _parseErrorHeadline(String raw) {
  final httpMatch = RegExp(r'HTTP\s+(\d{3})').firstMatch(raw);
  String? apiMsg;
  final brace = raw.indexOf('{');
  if (brace >= 0) {
    try {
      final decoded = jsonDecode(raw.substring(brace));
      if (decoded is Map) {
        final err = decoded['error'];
        if (err is Map && err['message'] != null) {
          apiMsg = err['message'].toString();
        } else if (decoded['message'] != null) {
          apiMsg = decoded['message'].toString();
        }
      }
    } catch (_) {}
  }
  if (httpMatch != null && apiMsg != null) {
    return '模型服务异常 (HTTP ${httpMatch.group(1)}) · $apiMsg';
  }
  if (httpMatch != null) {
    return '模型服务异常 (HTTP ${httpMatch.group(1)})';
  }
  if (apiMsg != null) return '执行错误 · $apiMsg';
  final firstLine = raw.split('\n').first.trim();
  return firstLine.length > 72 ? '${firstLine.substring(0, 72)}…' : firstLine;
}

class _TurnGroupCard extends StatefulWidget {
  final PaperPalette palette;
  final int turnIndex;
  final _ChatTurn turn;
  final bool isLatest;
  final void Function(String title, String md) onOpenMarkdown;
  final Future<void> Function(String text, String? href) onTapInlineLink;
  final void Function(int fileIdx) onOpenDiff;
  final void Function(String msgId, String decision) onDecideApproval;
  final VoidCallback onRetry;

  const _TurnGroupCard({
    super.key,
    required this.palette,
    required this.turnIndex,
    required this.turn,
    required this.isLatest,
    required this.onOpenMarkdown,
    required this.onTapInlineLink,
    required this.onOpenDiff,
    required this.onDecideApproval,
    required this.onRetry,
  });

  @override
  State<_TurnGroupCard> createState() => _TurnGroupCardState();
}

class _TurnGroupCardState extends State<_TurnGroupCard> {
  late bool _expanded;
  bool _toolsExpanded = false;

  @override
  void initState() {
    super.initState();
    // Historical turns default collapsed (showing clean summary only); latest turn expanded
    _expanded = widget.isLatest;
  }

  @override
  void didUpdateWidget(covariant _TurnGroupCard oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.isLatest && !oldWidget.isLatest) {
      _expanded = true;
    }
  }

  @override
  Widget build(BuildContext context) {
    final p = widget.palette;
    final turn = widget.turn;

    // Collapsed historical turn summary card
    if (!_expanded) {
      final promptText = turn.userMsg?.text.trim().isNotEmpty == true
          ? turn.userMsg!.text.trim()
          : '第 ${widget.turnIndex} 轮记录';
      final summary = turn.summarySnippet;
      return ShadowPaperCard(
        palette: p,
        color: p.bgPaper,
        radius: 16,
        padding: const EdgeInsets.fromLTRB(13, 10, 12, 10),
        onTap: () => setState(() => _expanded = true),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 7,
                    vertical: 2,
                  ),
                  decoration: BoxDecoration(
                    color: p.bgTint,
                    borderRadius: BorderRadius.circular(999),
                  ),
                  child: Text(
                    '历史轮',
                    style: TextStyle(
                      color: p.ink3,
                      fontSize: 10.5,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
                if (turn.hasError) ...[
                  const SizedBox(width: 6),
                  Container(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 6,
                      vertical: 2,
                    ),
                    decoration: BoxDecoration(
                      color: p.coralSoft,
                      borderRadius: BorderRadius.circular(999),
                    ),
                    child: Text(
                      '异常',
                      style: TextStyle(
                        color: p.coral,
                        fontSize: 10.5,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                ],
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    promptText,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      color: p.ink1,
                      fontSize: 13.2,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
                if (turn.toolMsgs.isNotEmpty) ...[
                  const SizedBox(width: 6),
                  Text(
                    '${turn.toolMsgs.length}步工具',
                    style: TextStyle(color: p.ink3, fontSize: 11),
                  ),
                ],
                const SizedBox(width: 4),
                Icon(
                  Icons.keyboard_arrow_down_rounded,
                  size: 17,
                  color: p.ink3,
                ),
              ],
            ),
            if (summary.isNotEmpty) ...[
              const SizedBox(height: 6),
              Text(
                summary,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  color: turn.hasError ? p.coral : p.ink3,
                  fontSize: 12.2,
                  height: 1.45,
                ),
              ),
            ],
          ],
        ),
      );
    }

    // Expanded turn (latest turn, or user tapped to expand a historical turn)
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (turn.userMsg != null) ...[
          InkWell(
            onTap: widget.isLatest
                ? null
                : () => setState(() => _expanded = false),
            borderRadius: BorderRadius.circular(10),
            child: Padding(
              padding: const EdgeInsets.symmetric(vertical: 2),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Container(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 8,
                      vertical: 3,
                    ),
                    decoration: BoxDecoration(
                      color: widget.isLatest ? p.brandMist : p.bgTint,
                      borderRadius: BorderRadius.circular(999),
                    ),
                    child: Text(
                      widget.isLatest ? '当前轮' : '收起',
                      style: TextStyle(
                        color: widget.isLatest ? p.brandDeep : p.ink3,
                        fontSize: 11,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                  const SizedBox(width: 9),
                  Expanded(
                    child: Text(
                      turn.userMsg!.text,
                      style: TextStyle(
                        color: p.ink1,
                        fontSize: 14,
                        fontWeight: FontWeight.w600,
                        height: 1.48,
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
          const SizedBox(height: 10),
        ] else if (!widget.isLatest) ...[
          Align(
            alignment: Alignment.centerRight,
            child: TextButton.icon(
              onPressed: () => setState(() => _expanded = false),
              icon: Icon(Icons.keyboard_arrow_up_rounded, size: 16, color: p.ink3),
              label: Text('收起历史', style: TextStyle(color: p.ink3, fontSize: 11.5)),
            ),
          ),
        ],

        // Grouped collapsed tool calls pill (keeps only summary visible by default)
        if (turn.toolMsgs.isNotEmpty) ...[
          _GroupedToolsPill(
            palette: p,
            tools: turn.toolMsgs,
            expanded: _toolsExpanded,
            onToggle: () => setState(() => _toolsExpanded = !_toolsExpanded),
          ),
          const SizedBox(height: 10),
        ],

        // Assistant Markdown replies & highlighted Coral Error Cards
        ...turn.bodyMsgs.map((m) {
          if (m.isError) {
            return Padding(
              padding: const EdgeInsets.only(bottom: 10),
              child: _ErrorTurnCard(
                palette: p,
                message: m,
                onRetry: widget.onRetry,
              ),
            );
          }
          return Padding(
            padding: const EdgeInsets.only(bottom: 10),
            child: _AssistantTurnBlock(
              palette: p,
              message: m,
              onOpenMarkdown: widget.onOpenMarkdown,
              onTapInlineLink: widget.onTapInlineLink,
              onOpenDiff: widget.onOpenDiff,
              onDecideApproval: (decision) =>
                  widget.onDecideApproval(m.id, decision),
            ),
          );
        }),
      ],
    );
  }
}

class _GroupedToolsPill extends StatelessWidget {
  final PaperPalette palette;
  final List<AiTurnMessage> tools;
  final bool expanded;
  final VoidCallback onToggle;

  const _GroupedToolsPill({
    required this.palette,
    required this.tools,
    required this.expanded,
    required this.onToggle,
  });

  @override
  Widget build(BuildContext context) {
    final p = palette;
    final names = tools
        .map((t) => t.heading ?? 'tool')
        .toSet()
        .take(3)
        .join(' · ');
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        ShadowPaperCard(
          palette: p,
          color: p.bgPaper,
          radius: 13,
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
          onTap: onToggle,
          child: Row(
            children: [
              Container(
                width: 6,
                height: 6,
                decoration: BoxDecoration(
                  color: p.brand,
                  shape: BoxShape.circle,
                ),
              ),
              const SizedBox(width: 8),
              Text(
                '已折叠 ${tools.length} 个执行步骤',
                style: TextStyle(
                  color: p.ink2,
                  fontSize: 12,
                  fontWeight: FontWeight.w600,
                ),
              ),
              const SizedBox(width: 6),
              Expanded(
                child: Text(
                  names,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    color: p.ink3,
                    fontSize: 11.5,
                    fontFamily: 'monospace',
                  ),
                ),
              ),
              Icon(
                expanded
                    ? Icons.keyboard_arrow_up_rounded
                    : Icons.keyboard_arrow_down_rounded,
                size: 16,
                color: p.ink3,
              ),
            ],
          ),
        ),
        if (expanded) ...[
          const SizedBox(height: 8),
          ...tools.map(
            (t) => Padding(
              padding: const EdgeInsets.only(bottom: 6),
              child: _ToolCallCollapsibleCard(palette: p, message: t),
            ),
          ),
        ],
      ],
    );
  }
}

class _ErrorTurnCard extends StatefulWidget {
  final PaperPalette palette;
  final AiTurnMessage message;
  final VoidCallback onRetry;

  const _ErrorTurnCard({
    required this.palette,
    required this.message,
    required this.onRetry,
  });

  @override
  State<_ErrorTurnCard> createState() => _ErrorTurnCardState();
}

class _ErrorTurnCardState extends State<_ErrorTurnCard> {
  bool _showRaw = false;

  @override
  Widget build(BuildContext context) {
    final p = widget.palette;
    final headline = _parseErrorHeadline(widget.message.text);
    return ShadowPaperCard(
      palette: p,
      color: p.coralSoft,
      radius: 16,
      padding: const EdgeInsets.fromLTRB(14, 12, 14, 12),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(
                Icons.error_outline_rounded,
                size: 16,
                color: p.coral,
              ),
              const SizedBox(width: 6),
              Expanded(
                child: Text(
                  headline,
                  style: TextStyle(
                    color: p.coral,
                    fontSize: 13,
                    fontWeight: FontWeight.w700,
                    height: 1.35,
                  ),
                ),
              ),
            ],
          ),
          if (_showRaw) ...[
            const SizedBox(height: 8),
            Container(
              width: double.infinity,
              padding: const EdgeInsets.all(9),
              decoration: BoxDecoration(
                color: p.bgPaper.withValues(alpha: 0.78),
                borderRadius: BorderRadius.circular(10),
              ),
              child: Text(
                widget.message.text,
                style: TextStyle(
                  color: p.ink2,
                  fontSize: 11.5,
                  fontFamily: 'monospace',
                  height: 1.4,
                ),
              ),
            ),
          ],
          const SizedBox(height: 8),
          Row(
            children: [
              InkWell(
                onTap: () => setState(() => _showRaw = !_showRaw),
                borderRadius: BorderRadius.circular(8),
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 6,
                    vertical: 3,
                  ),
                  child: Text(
                    _showRaw ? '收起详情' : '查看详情',
                    style: TextStyle(
                      color: p.coral,
                      fontSize: 11.5,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 8),
              InkWell(
                onTap: () {
                  Clipboard.setData(
                    ClipboardData(text: widget.message.text),
                  );
                  ScaffoldMessenger.of(context).showSnackBar(
                    const SnackBar(content: Text('已复制错误信息')),
                  );
                },
                borderRadius: BorderRadius.circular(8),
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 6,
                    vertical: 3,
                  ),
                  child: Text(
                    '复制错误',
                    style: TextStyle(
                      color: p.ink2,
                      fontSize: 11.5,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                ),
              ),
              const Spacer(),
              InkWell(
                onTap: widget.onRetry,
                borderRadius: BorderRadius.circular(999),
                child: Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 11,
                    vertical: 4.5,
                  ),
                  decoration: BoxDecoration(
                    color: p.coral,
                    borderRadius: BorderRadius.circular(999),
                  ),
                  child: const Text(
                    '重试',
                    style: TextStyle(
                      color: Colors.white,
                      fontSize: 11.5,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class _ToolCallCollapsibleCard extends StatefulWidget {
  final PaperPalette palette;
  final AiTurnMessage message;
  const _ToolCallCollapsibleCard({
    required this.palette,
    required this.message,
  });

  @override
  State<_ToolCallCollapsibleCard> createState() =>
      _ToolCallCollapsibleCardState();
}

class _ToolCallCollapsibleCardState extends State<_ToolCallCollapsibleCard> {
  bool _expanded = false;

  @override
  Widget build(BuildContext context) {
    final p = widget.palette;
    final label = widget.message.heading ?? '工具调用';
    return ShadowPaperCard(
      palette: p,
      color: p.bgPaper,
      radius: 14,
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 9),
      onTap: () => setState(() => _expanded = !_expanded),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Container(
                width: 6,
                height: 6,
                decoration: BoxDecoration(
                  color: p.brand,
                  shape: BoxShape.circle,
                ),
              ),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  label,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    color: p.ink2,
                    fontSize: 12.2,
                    fontWeight: FontWeight.w600,
                    fontFamily: 'monospace',
                  ),
                ),
              ),
              Icon(
                _expanded
                    ? Icons.keyboard_arrow_up_rounded
                    : Icons.keyboard_arrow_down_rounded,
                size: 16,
                color: p.ink3,
              ),
            ],
          ),
          if (_expanded) ...[
            const SizedBox(height: 8),
            Container(
              width: double.infinity,
              padding: const EdgeInsets.all(10),
              decoration: BoxDecoration(
                color: p.bgCanvas,
                borderRadius: BorderRadius.circular(10),
              ),
              child: Text(
                widget.message.text,
                style: TextStyle(
                  color: p.ink2,
                  fontSize: 11.5,
                  fontFamily: 'monospace',
                  height: 1.45,
                ),
              ),
            ),
          ],
        ],
      ),
    );
  }
}

class _AssistantTurnBlock extends StatelessWidget {
  final PaperPalette palette;
  final AiTurnMessage message;
  final void Function(String title, String md) onOpenMarkdown;
  final Future<void> Function(String text, String? href) onTapInlineLink;
  final void Function(int fileIdx) onOpenDiff;
  final ValueChanged<String> onDecideApproval;

  const _AssistantTurnBlock({
    required this.palette,
    required this.message,
    required this.onOpenMarkdown,
    required this.onTapInlineLink,
    required this.onOpenDiff,
    required this.onDecideApproval,
  });

  MarkdownStyleSheet _markdownStyle(PaperPalette p) {
    return MarkdownStyleSheet(
      p: TextStyle(color: p.ink1, fontSize: 14, height: 1.62),
      pPadding: const EdgeInsets.only(bottom: 8),
      h1: TextStyle(
        color: p.ink1,
        fontSize: 18.5,
        fontWeight: FontWeight.w700,
        height: 1.38,
      ),
      h2: TextStyle(
        color: p.ink1,
        fontSize: 16.5,
        fontWeight: FontWeight.w700,
        height: 1.38,
      ),
      h3: TextStyle(
        color: p.ink1,
        fontSize: 15,
        fontWeight: FontWeight.w700,
        height: 1.4,
      ),
      h3Padding: const EdgeInsets.only(top: 10, bottom: 4),
      h2Padding: const EdgeInsets.only(top: 12, bottom: 4),
      strong: TextStyle(color: p.ink1, fontWeight: FontWeight.w700),
      em: TextStyle(color: p.ink2, fontStyle: FontStyle.italic),
      a: TextStyle(
        color: p.brandDeep,
        fontWeight: FontWeight.w600,
        decoration: TextDecoration.underline,
        decorationColor: p.brand.withValues(alpha: 0.45),
      ),
      listBullet: TextStyle(
        color: p.brand,
        fontSize: 14,
        fontWeight: FontWeight.w700,
      ),
      listBulletPadding: const EdgeInsets.only(right: 6),
      code: TextStyle(
        color: p.brandDeep,
        backgroundColor: p.brandMist,
        fontSize: 12.6,
        fontFamily: 'monospace',
      ),
      codeblockPadding: const EdgeInsets.all(12),
      codeblockDecoration: BoxDecoration(
        color: p.bgPaper,
        borderRadius: BorderRadius.circular(14),
        boxShadow: p.cardShadow,
      ),
      blockquotePadding: const EdgeInsets.fromLTRB(12, 8, 12, 8),
      blockquoteDecoration: BoxDecoration(
        color: p.bgTint,
        borderRadius: BorderRadius.circular(12),
      ),
      horizontalRuleDecoration: BoxDecoration(
        border: Border(top: BorderSide(color: p.hairline, width: 1)),
      ),
      tableHead: TextStyle(
        color: p.ink1,
        fontWeight: FontWeight.w600,
        fontSize: 12.5,
      ),
      tableBody: TextStyle(color: p.ink2, fontSize: 12.5),
      tableBorder: TableBorder.all(color: p.hairline, width: 0.8),
      tableCellsPadding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
    );
  }

  @override
  Widget build(BuildContext context) {
    final p = palette;
    final totalAdd = message.editedFiles.fold<int>(0, (s, f) => s + f.additions);
    final totalDel = message.editedFiles.fold<int>(0, (s, f) => s + f.deletions);

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (message.heading != null) ...[
          Text(
            message.heading!,
            style: TextStyle(
              color: p.ink1,
              fontSize: 15.5,
              fontWeight: FontWeight.w700,
            ),
          ),
          const SizedBox(height: 6),
        ],
        if (message.text.isNotEmpty)
          MarkdownBody(
            data: message.text,
            selectable: false,
            softLineBreak: true,
            styleSheet: _markdownStyle(p),
            onTapLink: (text, href, _) => onTapInlineLink(text, href),
          ),
        if (message.rawPayload != null) ...[
          const SizedBox(height: 6),
          _RawPayloadToggle(palette: p, raw: message.rawPayload!),
        ],
        if (message.bullets.isNotEmpty) ...[
          const SizedBox(height: 8),
          ...message.bullets.map(
            (b) => Padding(
              padding: const EdgeInsets.only(bottom: 5),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Container(
                    width: 6,
                    height: 6,
                    margin: const EdgeInsets.only(top: 7, right: 9),
                    decoration: BoxDecoration(
                      color: p.brand,
                      shape: BoxShape.circle,
                    ),
                  ),
                  Expanded(
                    child: Text(
                      b,
                      style: TextStyle(
                        color: p.ink1,
                        fontSize: 13.4,
                        height: 1.5,
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ],
        if (message.fileLinks.isNotEmpty) ...[
          const SizedBox(height: 6),
          ...message.fileLinks.map(
            (fl) => InkWell(
              onTap: fl.markdownContent == null
                  ? null
                  : () => onOpenMarkdown(fl.title, fl.markdownContent!),
              borderRadius: BorderRadius.circular(10),
              child: Padding(
                padding: const EdgeInsets.symmetric(vertical: 5, horizontal: 2),
                child: Row(
                  children: [
                    // Real desktop-iced material-icons SVG!
                    QaFileIcon(fl.title, size: 18),
                    const SizedBox(width: 8),
                    Flexible(
                      child: Text(
                        fl.title,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          color: p.brandDeep,
                          fontSize: 13.2,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ),
                    if (fl.subtitle.isNotEmpty) ...[
                      const SizedBox(width: 6),
                      Text(
                        '— ${fl.subtitle}',
                        style: TextStyle(color: p.ink3, fontSize: 12),
                      ),
                    ],
                  ],
                ),
              ),
            ),
          ),
        ],
        if (message.editedFiles.isNotEmpty) ...[
          const SizedBox(height: 12),
          ShadowPaperCard(
            palette: p,
            radius: 18,
            padding: const EdgeInsets.all(14),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    Text(
                      '已编辑 ${message.editedFiles.length} 个文件',
                      style: TextStyle(
                        color: p.ink1,
                        fontSize: 13,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                    const SizedBox(width: 8),
                    Text(
                      '+$totalAdd',
                      style: TextStyle(
                        color: p.brandDeep,
                        fontSize: 12,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                    const SizedBox(width: 5),
                    Text(
                      '-$totalDel',
                      style: TextStyle(
                        color: p.coral,
                        fontSize: 12,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                    const Spacer(),
                    InkWell(
                      onTap: () => ScaffoldMessenger.of(context).showSnackBar(
                        const SnackBar(content: Text('已向电脑端发送撤销全部改动指令')),
                      ),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Text(
                            '撤销',
                            style: TextStyle(
                              color: p.coral,
                              fontSize: 12,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                          const SizedBox(width: 3),
                          Icon(Icons.undo_rounded, size: 14, color: p.coral),
                        ],
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                ...List.generate(message.editedFiles.length, (i) {
                  final ef = message.editedFiles[i];
                  return InkWell(
                    onTap: () => onOpenDiff(i),
                    borderRadius: BorderRadius.circular(10),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        vertical: 6,
                        horizontal: 2,
                      ),
                      child: Row(
                        children: [
                          // Real desktop-iced material-icons SVG!
                          QaFileIcon(ef.path, size: 18),
                          const SizedBox(width: 9),
                          Expanded(
                            child: Text(
                              ef.path,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                color: p.ink1,
                                fontSize: 12.2,
                                fontFamily: 'monospace',
                              ),
                            ),
                          ),
                          const SizedBox(width: 6),
                          Text(
                            '+${ef.additions}',
                            style: TextStyle(
                              color: p.brandDeep,
                              fontSize: 11.5,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                          const SizedBox(width: 4),
                          Text(
                            '-${ef.deletions}',
                            style: TextStyle(
                              color: p.coral,
                              fontSize: 11.5,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                          const SizedBox(width: 8),
                          Text(
                            'Diff',
                            style: TextStyle(
                              color: p.ink3,
                              fontSize: 11.5,
                              fontWeight: FontWeight.w500,
                            ),
                          ),
                        ],
                      ),
                    ),
                  );
                }),
              ],
            ),
          ),
        ],
        if (message.approval != null) ...[
          const SizedBox(height: 12),
          _ApprovalCard(
            palette: p,
            approval: message.approval!,
            onDecide: onDecideApproval,
          ),
        ],
        const SizedBox(height: 10),
        Row(
          children: [
            InkWell(
              onTap: () {
                Clipboard.setData(ClipboardData(text: message.text));
                ScaffoldMessenger.of(context).showSnackBar(
                  const SnackBar(content: Text('已复制回复内容')),
                );
              },
              borderRadius: BorderRadius.circular(8),
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 2),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Icon(Icons.copy_rounded, size: 13, color: p.ink3),
                    const SizedBox(width: 4),
                    Text('复制', style: TextStyle(color: p.ink3, fontSize: 11.5)),
                  ],
                ),
              ),
            ),
            if (message.durationLabel != null) ...[
              const SizedBox(width: 10),
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 2.5),
                decoration: BoxDecoration(
                  color: p.brandMist,
                  borderRadius: BorderRadius.circular(999),
                ),
                child: Text(
                  message.durationLabel!,
                  style: TextStyle(
                    color: p.brandDeep,
                    fontSize: 11,
                    fontWeight: FontWeight.w500,
                  ),
                ),
              ),
            ],
          ],
        ),
      ],
    );
  }
}

class _ApprovalCard extends StatelessWidget {
  final PaperPalette palette;
  final PendingCommandApproval approval;
  final ValueChanged<String> onDecide;

  const _ApprovalCard({
    required this.palette,
    required this.approval,
    required this.onDecide,
  });

  @override
  Widget build(BuildContext context) {
    final p = palette;
    final decided = approval.decision != null;
    return ShadowPaperCard(
      palette: p,
      radius: 18,
      padding: const EdgeInsets.all(14),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(Icons.shield_outlined, size: 15, color: p.ochre),
              const SizedBox(width: 6),
              Text(
                '电脑端请求执行命令',
                style: TextStyle(
                  color: p.ochre,
                  fontSize: 12.5,
                  fontWeight: FontWeight.w700,
                ),
              ),
              const Spacer(),
              Text(
                approval.machineName,
                style: TextStyle(color: p.ink3, fontSize: 11.5),
              ),
            ],
          ),
          const SizedBox(height: 9),
          Container(
            width: double.infinity,
            padding: const EdgeInsets.symmetric(horizontal: 11, vertical: 9),
            decoration: BoxDecoration(
              color: p.bgCode,
              borderRadius: BorderRadius.circular(11),
            ),
            child: Text(
              approval.command,
              style: TextStyle(
                color: p.ink1,
                fontSize: 12.5,
                fontFamily: 'monospace',
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
          const SizedBox(height: 11),
          if (decided)
            Container(
              padding: const EdgeInsets.symmetric(horizontal: 11, vertical: 6),
              decoration: BoxDecoration(
                color: approval.decision == 'denied' ? p.coralSoft : p.brandMist,
                borderRadius: BorderRadius.circular(10),
              ),
              child: Text(
                switch (approval.decision) {
                  'once' => '已批准本次执行',
                  'session' => '已放行本会话同类命令',
                  _ => '已拒绝执行',
                },
                style: TextStyle(
                  color: approval.decision == 'denied' ? p.coral : p.brandDeep,
                  fontSize: 12,
                  fontWeight: FontWeight.w600,
                ),
              ),
            )
          else
            Row(
              children: [
                Expanded(
                  child: _AprBtn(
                    bg: p.ctaBg,
                    fg: p.ctaInk,
                    label: '允许本次',
                    onTap: () => onDecide('once'),
                  ),
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: _AprBtn(
                    bg: p.brandMist,
                    fg: p.brandDeep,
                    label: '会话放行',
                    onTap: () => onDecide('session'),
                  ),
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: _AprBtn(
                    bg: p.coralSoft,
                    fg: p.coral,
                    label: '拒绝',
                    onTap: () => onDecide('denied'),
                  ),
                ),
              ],
            ),
        ],
      ),
    );
  }
}

class _AprBtn extends StatelessWidget {
  final Color bg;
  final Color fg;
  final String label;
  final VoidCallback onTap;

  const _AprBtn({
    required this.bg,
    required this.fg,
    required this.label,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return Material(
      color: bg,
      borderRadius: BorderRadius.circular(11),
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(11),
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: 8.5),
          child: Center(
            child: Text(
              label,
              style: TextStyle(
                color: fg,
                fontSize: 12,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _RawPayloadToggle extends StatefulWidget {
  final PaperPalette palette;
  final String raw;
  const _RawPayloadToggle({required this.palette, required this.raw});

  @override
  State<_RawPayloadToggle> createState() => _RawPayloadToggleState();
}

class _RawPayloadToggleState extends State<_RawPayloadToggle> {
  bool _open = false;

  @override
  Widget build(BuildContext context) {
    final p = widget.palette;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        InkWell(
          onTap: () => setState(() => _open = !_open),
          borderRadius: BorderRadius.circular(8),
          child: Padding(
            padding: const EdgeInsets.symmetric(vertical: 3, horizontal: 2),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(
                  _open
                      ? Icons.keyboard_arrow_up_rounded
                      : Icons.keyboard_arrow_down_rounded,
                  size: 15,
                  color: p.ink3,
                ),
                const SizedBox(width: 4),
                Text(
                  _open ? '收起原始记录' : '已提取总结 · 查看原始记录',
                  style: TextStyle(color: p.ink3, fontSize: 11.5),
                ),
              ],
            ),
          ),
        ),
        if (_open)
          Container(
            width: double.infinity,
            margin: const EdgeInsets.only(top: 4),
            padding: const EdgeInsets.all(10),
            decoration: BoxDecoration(
              color: p.bgCanvas,
              borderRadius: BorderRadius.circular(10),
            ),
            child: Text(
              widget.raw,
              style: TextStyle(
                color: p.ink3,
                fontSize: 11,
                fontFamily: 'monospace',
                height: 1.4,
              ),
            ),
          ),
      ],
    );
  }
}

class _LiveTaskPlanBar extends StatefulWidget {
  final PaperPalette palette;
  final List<TaskPlanStep> steps;
  const _LiveTaskPlanBar({required this.palette, required this.steps});

  @override
  State<_LiveTaskPlanBar> createState() => _LiveTaskPlanBarState();
}

class _LiveTaskPlanBarState extends State<_LiveTaskPlanBar> {
  bool _expanded = false;

  @override
  Widget build(BuildContext context) {
    final p = widget.palette;
    final steps = widget.steps;
    final total = steps.length;
    final done = steps.where((s) => s.isDone).length;
    final blocked = steps.where((s) => s.isBlocked).length;
    final ratio = total > 0 ? done / total : 0.0;

    return ShadowPaperCard(
      palette: p,
      color: p.bgPaper,
      radius: 16,
      padding: const EdgeInsets.fromLTRB(13, 9, 11, 9),
      onTap: () => setState(() => _expanded = !_expanded),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Container(
                width: 6,
                height: 6,
                decoration: BoxDecoration(
                  color: blocked > 0 ? p.coral : p.brand,
                  shape: BoxShape.circle,
                ),
              ),
              const SizedBox(width: 7),
              Text(
                '任务计划',
                style: TextStyle(
                  color: p.ink1,
                  fontSize: 12,
                  fontWeight: FontWeight.w700,
                ),
              ),
              const SizedBox(width: 10),
              Expanded(
                child: ClipRRect(
                  borderRadius: BorderRadius.circular(999),
                  child: LinearProgressIndicator(
                    value: ratio,
                    minHeight: 4,
                    backgroundColor: p.bgTint,
                    color: blocked > 0 ? p.ochre : p.brand,
                  ),
                ),
              ),
              const SizedBox(width: 9),
              Text(
                blocked > 0
                    ? '$done/$total · $blocked 阻塞'
                    : '$done/$total 已完成',
                style: TextStyle(
                  color: blocked > 0 ? p.coral : p.ink3,
                  fontSize: 11.2,
                  fontWeight: FontWeight.w600,
                ),
              ),
              const SizedBox(width: 3),
              Icon(
                _expanded
                    ? Icons.keyboard_arrow_down_rounded
                    : Icons.keyboard_arrow_up_rounded,
                size: 16,
                color: p.ink3,
              ),
            ],
          ),
          if (_expanded) ...[
            const SizedBox(height: 8),
            ConstrainedBox(
              constraints: const BoxConstraints(maxHeight: 190),
              child: ListView.separated(
                shrinkWrap: true,
                itemCount: steps.length,
                separatorBuilder: (_, __) => const SizedBox(height: 6),
                itemBuilder: (_, idx) {
                  final st = steps[idx];
                  final Color dotColor = st.isDone
                      ? p.brand
                      : (st.isBlocked
                          ? p.coral
                          : (st.isInProgress ? p.ochre : p.ink4));
                  final IconData icon = st.isDone
                      ? Icons.check_circle_rounded
                      : (st.isBlocked
                          ? Icons.error_rounded
                          : (st.isInProgress
                              ? Icons.play_circle_filled_rounded
                              : Icons.radio_button_unchecked_rounded));
                  return Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Padding(
                        padding: const EdgeInsets.only(top: 1),
                        child: Icon(icon, size: 15, color: dotColor),
                      ),
                      const SizedBox(width: 8),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              st.title,
                              style: TextStyle(
                                color: st.isDone ? p.ink2 : p.ink1,
                                fontSize: 12.2,
                                fontWeight: st.isInProgress
                                    ? FontWeight.w600
                                    : FontWeight.w500,
                                decoration: st.isDone
                                    ? TextDecoration.lineThrough
                                    : null,
                              ),
                            ),
                            if (st.note.isNotEmpty)
                              Text(
                                st.note,
                                maxLines: 2,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  color: st.isBlocked ? p.coral : p.ink3,
                                  fontSize: 11,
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
          ],
        ],
      ),
    );
  }
}

class _TaskPlanBar extends StatelessWidget {
  final PaperPalette palette;
  const _TaskPlanBar({required this.palette});

  @override
  Widget build(BuildContext context) {
    final p = palette;
    return Padding(
      padding: const EdgeInsets.only(top: 6),
      child: Row(
        children: [
          Container(
            width: 6,
            height: 6,
            decoration: BoxDecoration(color: p.brand, shape: BoxShape.circle),
          ),
          const SizedBox(width: 7),
          Text(
            '任务计划',
            style: TextStyle(
              color: p.ink1,
              fontSize: 12,
              fontWeight: FontWeight.w600,
            ),
          ),
          const SizedBox(width: 10),
          Expanded(
            child: ClipRRect(
              borderRadius: BorderRadius.circular(999),
              child: LinearProgressIndicator(
                value: 1.0,
                minHeight: 4,
                backgroundColor: p.bgTint,
                color: p.brand,
              ),
            ),
          ),
          const SizedBox(width: 10),
          Text('5/5 已完成', style: TextStyle(color: p.ink3, fontSize: 11.5)),
        ],
      ),
    );
  }
}


