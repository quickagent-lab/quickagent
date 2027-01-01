import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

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
                            '手机随身对话与文档生成 · 不依赖电脑开机',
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
                if (isRemote)
                  ShadowPaperCard(
                    palette: p,
                    radius: 999,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 10,
                      vertical: 5.5,
                    ),
                    onTap: () => _openRemoteCode(initialTab: 0),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Icon(Icons.code_rounded, size: 15, color: p.ink1),
                        const SizedBox(width: 4),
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
                  )
                else
                  IconButton(
                    tooltip: '新会话',
                    visualDensity: VisualDensity.compact,
                    icon: Icon(
                      Icons.edit_note_rounded,
                      size: 23,
                      color: p.ink1,
                    ),
                    onPressed: () => s.startNewAiSession(),
                  ),
                const SizedBox(width: 6),
                InkWell(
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

          // Main canvas: Gemini-like welcome when empty, Pure-Paper editorial thread when active
          Expanded(
            child: msgs.isEmpty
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
                                : '$userName，想聊点什么？',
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
                                : '左上角打开抽屉查看全部历史会话与工作区',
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
                          ],
                        ],
                      ),
                    ),
                  )
                : ListView.separated(
                    controller: _scrollCtrl,
                    padding: const EdgeInsets.fromLTRB(18, 12, 18, 18),
                    itemCount: msgs.length + 1,
                    separatorBuilder: (_, __) => const SizedBox(height: 16),
                    itemBuilder: (_, idx) {
                      if (idx == msgs.length) {
                        return _TaskPlanBar(palette: p);
                      }
                      final m = msgs[idx];
                      if (m.isUser) {
                        return Row(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Container(
                              padding: const EdgeInsets.symmetric(
                                horizontal: 8,
                                vertical: 3,
                              ),
                              decoration: BoxDecoration(
                                color: p.bgTint,
                                borderRadius: BorderRadius.circular(999),
                              ),
                              child: Text(
                                '当前轮',
                                style: TextStyle(
                                  color: p.ink3,
                                  fontSize: 11,
                                  fontWeight: FontWeight.w500,
                                ),
                              ),
                            ),
                            const SizedBox(width: 9),
                            Expanded(
                              child: Text(
                                m.text,
                                style: TextStyle(
                                  color: p.ink1,
                                  fontSize: 14,
                                  fontWeight: FontWeight.w500,
                                  height: 1.48,
                                ),
                              ),
                            ),
                          ],
                        );
                      }
                      return _AssistantTurnBlock(
                        palette: p,
                        message: m,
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
                        onOpenDiff: (fileIndex) => _openRemoteCode(
                          initialTab: 0,
                          diffIndex: fileIndex,
                        ),
                        onDecideApproval: (decision) =>
                            s.decideApproval(m.id, decision),
                      );
                    },
                  ),
          ),

          // Clean floating borderless composer (Cloud/Remote switch lives cleanly in header)
          QaComposerBar(
            palette: p,
            controller: _inputCtrl,
            placeholder: isRemote
                ? (s.hasOnlineDesktop
                    ? '指挥 ${s.activeDesktop.name}，或 @ 引用远程源码…'
                    : '等待电脑端 QuickAgent 上线…')
                : '问问 QuickAgent…',
            mode: s.aiMode,
            contextChipLabel: s.hasOnlineDesktop
                ? '${s.activeDesktop.name} · ${s.activeDesktop.workspace} · ${s.activeDesktop.latencyMs}ms'
                : '暂无在线电脑 · 点击刷新',
            onTapContextChip: _openModeAndNodeSwitcher,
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
}

class _AssistantTurnBlock extends StatelessWidget {
  final PaperPalette palette;
  final AiTurnMessage message;
  final void Function(String title, String md) onOpenMarkdown;
  final void Function(int fileIdx) onOpenDiff;
  final ValueChanged<String> onDecideApproval;

  const _AssistantTurnBlock({
    required this.palette,
    required this.message,
    required this.onOpenMarkdown,
    required this.onOpenDiff,
    required this.onDecideApproval,
  });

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
          Text(
            message.text,
            style: TextStyle(color: p.ink2, fontSize: 13.8, height: 1.58),
          ),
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
