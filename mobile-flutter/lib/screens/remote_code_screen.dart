import 'package:flutter/material.dart';

import '../models/ai_models.dart';
import '../state/app_state.dart';
import '../theme/paper_tone.dart';
import '../widgets/common_widgets.dart';

/// Combined Remote Code Viewer (borderless Pure-Paper + real desktop-iced Material SVG file icons):
/// - Tab 0: Single-column Unified Diff (mobile-friendly, zero horizontal squeeze)
/// - Tab 1: On-demand Remote Workspace File Tree & Read-Only Source with line-select-to-ask-AI
class RemoteCodeScreen extends StatefulWidget {
  final AppState state;
  final int initialTab;
  final int initialDiffIndex;

  const RemoteCodeScreen({
    super.key,
    required this.state,
    this.initialTab = 0,
    this.initialDiffIndex = 0,
  });

  @override
  State<RemoteCodeScreen> createState() => _RemoteCodeScreenState();
}

class _RemoteCodeScreenState extends State<RemoteCodeScreen> {
  late int _tab;
  late int _diffIdx;
  int _fileIdx = 0;
  bool _softWrap = true;
  String _search = '';
  final Set<int> _selectedLines = {5};

  @override
  void initState() {
    super.initState();
    _tab = widget.initialTab;
    _diffIdx = widget.initialDiffIndex;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (widget.state.remoteControlLive) {
        if (_tab == 0) {
          widget.state.refreshRealRemoteDiff();
        } else {
          widget.state.refreshRealRemoteFiles();
        }
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final s = widget.state;
    final p = s.palette;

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
        title: Container(
          padding: const EdgeInsets.all(3),
          decoration: BoxDecoration(
            color: p.bgTint,
            borderRadius: BorderRadius.circular(999),
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              _SegBtn(
                palette: p,
                label: '改动 Diff (${s.remoteEditedFiles.length})',
                active: _tab == 0,
                onTap: () => setState(() => _tab = 0),
              ),
              _SegBtn(
                palette: p,
                label: '工作区文件',
                active: _tab == 1,
                onTap: () {
                  setState(() => _tab = 1);
                  if (s.remoteControlLive) {
                    s.refreshRealRemoteFiles(query: _search);
                  }
                },
              ),
            ],
          ),
        ),
        actions: [
          if (_tab == 0)
            Padding(
              padding: const EdgeInsets.only(right: 12),
              child: InkWell(
                onTap: () => setState(() => _softWrap = !_softWrap),
                borderRadius: BorderRadius.circular(999),
                child: Container(
                  padding:
                      const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
                  decoration: BoxDecoration(
                    color: _softWrap ? p.brandMist : p.bgTint,
                    borderRadius: BorderRadius.circular(999),
                  ),
                  child: Text(
                    _softWrap ? '自动换行' : '横向滚动',
                    style: TextStyle(
                      color: _softWrap ? p.brandDeep : p.ink2,
                      fontSize: 11.5,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
              ),
            ),
        ],
      ),
      body: _tab == 0 ? _buildDiffView(s) : _buildFileTreeView(s),
    );
  }

  Widget _buildDiffView(AppState s) {
    final p = s.palette;
    final files = s.remoteEditedFiles;
    if (files.isEmpty) {
      return Center(child: Text('当前没有未提交改动', style: TextStyle(color: p.ink3)));
    }
    final active = files[_diffIdx.clamp(0, files.length - 1)];

    return Column(
      children: [
        SizedBox(
          height: 46,
          child: ListView.separated(
            scrollDirection: Axis.horizontal,
            padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 6),
            itemCount: files.length,
            separatorBuilder: (_, __) => const SizedBox(width: 8),
            itemBuilder: (_, i) {
              final f = files[i];
              final on = i == _diffIdx;
              return ShadowPaperCard(
                palette: p,
                active: on,
                color: on ? p.brandMist : p.bgPaper,
                radius: 11,
                padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
                onTap: () => setState(() => _diffIdx = i),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    QaFileIcon(f.path, size: 16),
                    const SizedBox(width: 6),
                    Text(
                      f.fileName,
                      style: TextStyle(
                        color: on ? p.brandDeep : p.ink2,
                        fontSize: 12,
                        fontWeight: on ? FontWeight.w600 : FontWeight.w500,
                        fontFamily: 'monospace',
                      ),
                    ),
                    const SizedBox(width: 6),
                    Text(
                      '+${f.additions}',
                      style: TextStyle(
                        color: p.brandDeep,
                        fontSize: 11,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                    const SizedBox(width: 3),
                    Text(
                      '-${f.deletions}',
                      style: TextStyle(
                        color: p.coral,
                        fontSize: 11,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ],
                ),
              );
            },
          ),
        ),
        Container(
          width: double.infinity,
          margin: const EdgeInsets.fromLTRB(14, 4, 14, 4),
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 7),
          decoration: BoxDecoration(
            color: p.bgTint,
            borderRadius: BorderRadius.circular(10),
          ),
          child: Text(
            active.path,
            style: TextStyle(
              color: p.ink2,
              fontSize: 11.5,
              fontFamily: 'monospace',
            ),
          ),
        ),
        Expanded(
          child: ListView.builder(
            padding: const EdgeInsets.symmetric(vertical: 6),
            itemCount: active.diffLines.length,
            itemBuilder: (_, idx) {
              final line = active.diffLines[idx];
              if (line.kind == DiffLineKind.header) {
                return Container(
                  margin: const EdgeInsets.only(top: 4, bottom: 2),
                  padding: const EdgeInsets.symmetric(
                    horizontal: 14,
                    vertical: 6,
                  ),
                  color: p.bgCode,
                  child: Text(
                    line.text,
                    style: TextStyle(
                      color: p.ink3,
                      fontSize: 11.5,
                      fontFamily: 'monospace',
                    ),
                  ),
                );
              }
              final bg = switch (line.kind) {
                DiffLineKind.add => p.diffAddBg,
                DiffLineKind.del => p.diffDelBg,
                _ => Colors.transparent,
              };
              final fg = switch (line.kind) {
                DiffLineKind.add => p.brandDeep,
                DiffLineKind.del => p.coral,
                _ => p.ink2,
              };
              return Container(
                color: bg,
                padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 3),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    SizedBox(
                      width: 28,
                      child: Text(
                        line.lineNo,
                        textAlign: TextAlign.right,
                        style: TextStyle(
                          color: line.kind == DiffLineKind.context ? p.ink4 : fg,
                          fontSize: 11.5,
                          fontFamily: 'monospace',
                        ),
                      ),
                    ),
                    const SizedBox(width: 10),
                    Expanded(
                      child: Text(
                        line.text,
                        softWrap: _softWrap,
                        style: TextStyle(
                          color: fg,
                          fontSize: 12,
                          height: 1.55,
                          fontFamily: 'monospace',
                        ),
                      ),
                    ),
                  ],
                ),
              );
            },
          ),
        ),
        Container(
          padding: const EdgeInsets.fromLTRB(14, 10, 14, 14),
          decoration: BoxDecoration(
            color: p.bgPaper,
            boxShadow: [
              BoxShadow(
                color: Colors.black.withValues(alpha: 0.05),
                blurRadius: 16,
                offset: const Offset(0, -4),
              ),
            ],
          ),
          child: SafeArea(
            top: false,
            child: Row(
              children: [
                Expanded(
                  child: InkPillButton(
                    palette: p,
                    label: '引用此 Diff 问电脑 AI',
                    fullWidth: true,
                    onTap: () {
                      s.queuePromptInRemoteAi(
                        '请帮我复查 ${active.path} 的本次改动是否还有边界遗漏',
                      );
                      Navigator.pop(context);
                    },
                  ),
                ),
                const SizedBox(width: 10),
                InkWell(
                  onTap: () => ScaffoldMessenger.of(context).showSnackBar(
                    SnackBar(content: Text('已向电脑端发送撤销请求：${active.fileName}')),
                  ),
                  borderRadius: BorderRadius.circular(999),
                  child: Container(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 16,
                      vertical: 12,
                    ),
                    decoration: BoxDecoration(
                      color: p.coralSoft,
                      borderRadius: BorderRadius.circular(999),
                    ),
                    child: Text(
                      '撤销',
                      style: TextStyle(
                        color: p.coral,
                        fontSize: 13,
                        fontWeight: FontWeight.w600,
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
  }

  Widget _buildFileTreeView(AppState s) {
    final p = s.palette;
    final filtered = s.remoteWorkspaceFiles
        .where((f) =>
            _search.isEmpty ||
            f.path.toLowerCase().contains(_search.toLowerCase()))
        .toList();
    final activeFile = filtered.isEmpty
        ? null
        : filtered[_fileIdx.clamp(0, filtered.length - 1)];

    final sortedLines = _selectedLines.toList()..sort();
    final lineLabel = sortedLines.isEmpty
        ? '点击任意代码行可选中引用'
        : '已选中 ${activeFile?.fileName ?? ''}:L${sortedLines.first}${sortedLines.length > 1 ? '-L${sortedLines.last}' : ''}';

    return Column(
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(14, 10, 14, 8),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              ShadowPaperCard(
                palette: p,
                radius: 14,
                padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 2),
                child: Row(
                  children: [
                    Icon(Icons.search_rounded, size: 17, color: p.ink3),
                    const SizedBox(width: 8),
                    Expanded(
                      child: TextField(
                        onChanged: (v) => setState(() {
                          _search = v;
                          _fileIdx = 0;
                        }),
                        style: TextStyle(color: p.ink1, fontSize: 13),
                        decoration: InputDecoration(
                          hintText: '搜索 ${s.activeDesktop.workspace} 文件名…',
                          hintStyle: TextStyle(color: p.ink3, fontSize: 12.5),
                          border: InputBorder.none,
                          isDense: true,
                          contentPadding:
                              const EdgeInsets.symmetric(vertical: 10),
                        ),
                      ),
                    ),
                    Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 8,
                        vertical: 3,
                      ),
                      decoration: BoxDecoration(
                        color: p.brandMist,
                        borderRadius: BorderRadius.circular(999),
                      ),
                      child: Text(
                        '按需拉取',
                        style: TextStyle(
                          color: p.brandDeep,
                          fontSize: 10.5,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 10),
              SingleChildScrollView(
                scrollDirection: Axis.horizontal,
                child: Row(
                  children: List.generate(filtered.length, (i) {
                    final f = filtered[i];
                    final on = i == _fileIdx;
                    return Padding(
                      padding: const EdgeInsets.only(right: 8, bottom: 4),
                      child: ShadowPaperCard(
                        palette: p,
                        active: on,
                        color: on ? p.brandMist : p.bgPaper,
                        radius: 11,
                        padding: const EdgeInsets.symmetric(
                          horizontal: 10,
                          vertical: 6,
                        ),
                        onTap: () {
                          setState(() {
                            _fileIdx = i;
                            _selectedLines.clear();
                          });
                          if (s.remoteControlLive && f.lines.isEmpty) {
                            s.loadRealRemoteFileContent(f.path);
                          }
                        },
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            QaFileIcon(f.path, size: 16),
                            const SizedBox(width: 6),
                            Text(
                              f.fileName,
                              style: TextStyle(
                                color: on ? p.brandDeep : p.ink2,
                                fontSize: 12,
                                fontWeight:
                                    on ? FontWeight.w600 : FontWeight.w500,
                                fontFamily: 'monospace',
                              ),
                            ),
                          ],
                        ),
                      ),
                    );
                  }),
                ),
              ),
            ],
          ),
        ),
        if (activeFile != null)
          Container(
            width: double.infinity,
            margin: const EdgeInsets.symmetric(horizontal: 14),
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 7),
            decoration: BoxDecoration(
              color: p.bgTint,
              borderRadius: BorderRadius.circular(10),
            ),
            child: Text(
              activeFile.path,
              style: TextStyle(
                color: p.ink2,
                fontSize: 11.5,
                fontFamily: 'monospace',
              ),
            ),
          ),
        Expanded(
          child: activeFile == null
              ? Center(child: Text('无匹配文件', style: TextStyle(color: p.ink3)))
              : ListView.builder(
                  padding: const EdgeInsets.symmetric(vertical: 8),
                  itemCount: activeFile.lines.length,
                  itemBuilder: (_, idx) {
                    final lineNo = idx + 1;
                    final selected = _selectedLines.contains(lineNo);
                    return InkWell(
                      onTap: () => setState(() {
                        if (selected) {
                          _selectedLines.remove(lineNo);
                        } else {
                          _selectedLines.add(lineNo);
                        }
                      }),
                      child: Container(
                        color: selected ? p.brandMist : Colors.transparent,
                        padding: const EdgeInsets.symmetric(
                          horizontal: 12,
                          vertical: 4,
                        ),
                        child: Row(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            SizedBox(
                              width: 28,
                              child: Text(
                                '$lineNo',
                                textAlign: TextAlign.right,
                                style: TextStyle(
                                  color: selected ? p.brand : p.ink4,
                                  fontSize: 11.5,
                                  fontWeight: selected
                                      ? FontWeight.w700
                                      : FontWeight.w400,
                                  fontFamily: 'monospace',
                                ),
                              ),
                            ),
                            const SizedBox(width: 12),
                            Expanded(
                              child: Text(
                                activeFile.lines[idx],
                                style: TextStyle(
                                  color: selected ? p.brandDeep : p.ink1,
                                  fontSize: 12.2,
                                  height: 1.6,
                                  fontWeight: selected
                                      ? FontWeight.w600
                                      : FontWeight.w400,
                                  fontFamily: 'monospace',
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                    );
                  },
                ),
        ),
        Container(
          padding: const EdgeInsets.fromLTRB(14, 10, 14, 14),
          decoration: BoxDecoration(
            color: p.bgPaper,
            boxShadow: [
              BoxShadow(
                color: Colors.black.withValues(alpha: 0.05),
                blurRadius: 16,
                offset: const Offset(0, -4),
              ),
            ],
          ),
          child: SafeArea(
            top: false,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: [
                Row(
                  children: [
                    Text(
                      lineLabel,
                      style: TextStyle(
                        color: sortedLines.isEmpty ? p.ink3 : p.brandDeep,
                        fontSize: 12,
                        fontWeight: FontWeight.w600,
                        fontFamily: sortedLines.isEmpty ? null : 'monospace',
                      ),
                    ),
                    const Spacer(),
                    Text(
                      '只读浏览',
                      style: TextStyle(color: p.ink3, fontSize: 11),
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                InkPillButton(
                  palette: p,
                  label: '引用选中行让电脑 AI 修改',
                  fullWidth: true,
                  onTap: activeFile == null
                      ? null
                      : () {
                          final range = sortedLines.isEmpty
                              ? activeFile.path
                              : '${activeFile.path}:L${sortedLines.first}${sortedLines.length > 1 ? '-L${sortedLines.last}' : ''}';
                          s.queuePromptInRemoteAi('请修改 `$range`：');
                          Navigator.pop(context);
                        },
                ),
              ],
            ),
          ),
        ),
      ],
    );
  }
}

class _SegBtn extends StatelessWidget {
  final PaperPalette palette;
  final String label;
  final bool active;
  final VoidCallback onTap;

  const _SegBtn({
    required this.palette,
    required this.label,
    required this.active,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(999),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 5.5),
        decoration: BoxDecoration(
          color: active ? palette.bgPaper : Colors.transparent,
          borderRadius: BorderRadius.circular(999),
          boxShadow: active ? palette.cardShadow : null,
        ),
        child: Text(
          label,
          style: TextStyle(
            color: active ? palette.ink1 : palette.ink3,
            fontSize: 12.5,
            fontWeight: active ? FontWeight.w600 : FontWeight.w500,
          ),
        ),
      ),
    );
  }
}
