import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_markdown_plus/flutter_markdown_plus.dart';

import '../state/app_state.dart';
import '../widgets/common_widgets.dart';

class MarkdownReaderScreen extends StatefulWidget {
  final AppState state;
  final String title;
  final String markdown;

  const MarkdownReaderScreen({
    super.key,
    required this.state,
    required this.title,
    required this.markdown,
  });

  @override
  State<MarkdownReaderScreen> createState() => _MarkdownReaderScreenState();
}

class _MarkdownReaderScreenState extends State<MarkdownReaderScreen> {
  double _fontScale = 1.0;

  List<String> get _headings => widget.markdown
      .split('\n')
      .map((l) => l.trim())
      .where((l) => l.startsWith('#'))
      .map((l) => l.replaceFirst(RegExp(r'^#+\s*'), ''))
      .toList();

  void _showToc() {
    final p = widget.state.palette;
    final heads = _headings;
    showModalBottomSheet(
      context: context,
      backgroundColor: p.bgPaper,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(20)),
      ),
      builder: (_) => Padding(
        padding: const EdgeInsets.all(18),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              '文档目录',
              style: TextStyle(
                color: p.ink1,
                fontSize: 15,
                fontWeight: FontWeight.w700,
              ),
            ),
            const SizedBox(height: 12),
            if (heads.isEmpty)
              Text('该文档没有 Markdown 标题', style: TextStyle(color: p.ink3))
            else
              ...heads.map(
                (h) => ListTile(
                  dense: true,
                  contentPadding: EdgeInsets.zero,
                  leading: Container(
                    width: 6,
                    height: 6,
                    decoration: BoxDecoration(
                      color: p.brand,
                      shape: BoxShape.circle,
                    ),
                  ),
                  title: Text(h, style: TextStyle(color: p.ink1, fontSize: 13.5)),
                  onTap: () => Navigator.pop(context),
                ),
              ),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final p = widget.state.palette;
    return Scaffold(
      backgroundColor: p.bgPaper,
      appBar: AppBar(
        backgroundColor: p.bgPaper,
        surfaceTintColor: Colors.transparent,
        elevation: 0,
        leading: IconButton(
          icon: Icon(Icons.chevron_left_rounded, color: p.ink1, size: 26),
          onPressed: () => Navigator.pop(context),
        ),
        titleSpacing: 0,
        title: Row(
          children: [
            const QaAssetIcon('assets/studio/markdown.png', size: 22),
            const SizedBox(width: 8),
            Expanded(
              child: Text(
                widget.title,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  color: p.ink1,
                  fontSize: 15,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
          ],
        ),
        actions: [
          IconButton(
            tooltip: '目录',
            icon: Icon(Icons.toc_rounded, color: p.ink2, size: 20),
            onPressed: _showToc,
          ),
          IconButton(
            tooltip: '复制原文',
            icon: Icon(Icons.copy_rounded, color: p.ink2, size: 18),
            onPressed: () {
              Clipboard.setData(ClipboardData(text: widget.markdown));
              ScaffoldMessenger.of(context).showSnackBar(
                const SnackBar(content: Text('已复制 Markdown 原文')),
              );
            },
          ),
        ],
        bottom: PreferredSize(
          preferredSize: const Size.fromHeight(1),
          child: Container(height: 1, color: p.hairline),
        ),
      ),
      body: Markdown(
        data: widget.markdown,
        selectable: true,
        padding: const EdgeInsets.fromLTRB(20, 18, 20, 32),
        styleSheet: MarkdownStyleSheet(
          p: TextStyle(
            color: p.ink1,
            fontSize: 14.5 * _fontScale,
            height: 1.68,
          ),
          h1: TextStyle(
            color: p.ink1,
            fontSize: 21 * _fontScale,
            fontWeight: FontWeight.w700,
            height: 1.35,
          ),
          h2: TextStyle(
            color: p.ink1,
            fontSize: 17 * _fontScale,
            fontWeight: FontWeight.w700,
            height: 1.4,
          ),
          h3: TextStyle(
            color: p.ink1,
            fontSize: 15 * _fontScale,
            fontWeight: FontWeight.w600,
          ),
          blockquoteDecoration: BoxDecoration(
            color: p.brandMist,
            borderRadius: const BorderRadius.only(
              topRight: Radius.circular(10),
              bottomRight: Radius.circular(10),
            ),
            border: Border(left: BorderSide(color: p.brand, width: 3)),
          ),
          blockquotePadding: const EdgeInsets.symmetric(
            horizontal: 12,
            vertical: 8,
          ),
          code: TextStyle(
            color: p.brandDeep,
            backgroundColor: p.bgCode,
            fontFamily: 'monospace',
            fontSize: 13 * _fontScale,
          ),
          codeblockDecoration: BoxDecoration(
            color: p.bgCode,
            borderRadius: BorderRadius.circular(12),
          ),
          codeblockPadding: const EdgeInsets.all(14),
          listBullet: TextStyle(color: p.brand, fontWeight: FontWeight.w700),
        ),
      ),
      bottomNavigationBar: Container(
        decoration: BoxDecoration(
          color: p.bgPaper,
          border: Border(top: BorderSide(color: p.hairline)),
        ),
        padding: const EdgeInsets.fromLTRB(16, 10, 16, 14),
        child: SafeArea(
          top: false,
          child: Row(
            children: [
              InkPillButton(
                palette: p,
                label: '交给 AI 总结',
                compact: true,
                onTap: () {
                  widget.state.queuePromptInRemoteAi(
                    '请帮我总结这篇文档的核心要点：${widget.title}',
                  );
                  Navigator.pop(context);
                },
              ),
              const Spacer(),
              _FontBtn(
                palette: p,
                label: 'A-',
                onTap: () => setState(
                  () => _fontScale = (_fontScale - 0.1).clamp(0.85, 1.4),
                ),
              ),
              const SizedBox(width: 8),
              _FontBtn(
                palette: p,
                label: 'A+',
                onTap: () => setState(
                  () => _fontScale = (_fontScale + 0.1).clamp(0.85, 1.4),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _FontBtn extends StatelessWidget {
  final dynamic palette;
  final String label;
  final VoidCallback onTap;

  const _FontBtn({
    required this.palette,
    required this.label,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(10),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 11, vertical: 6),
        decoration: BoxDecoration(
          color: palette.bgTint,
          borderRadius: BorderRadius.circular(10),
        ),
        child: Text(
          label,
          style: TextStyle(
            color: palette.ink2,
            fontSize: 12.5,
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
    );
  }
}
