import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/hub_models.dart';
import '../state/app_state.dart';
import '../theme/paper_tone.dart';
import 'common_widgets.dart';

/// Borderless Pure-Paper bottom sheet for creating a new group chat or joining via 12-digit code.
Future<void> showCreateOrJoinGroupSheet(
  BuildContext context,
  AppState state,
) async {
  final p = state.palette;
  await showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    backgroundColor: p.bgPaper,
    shape: const RoundedRectangleBorder(
      borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
    ),
    builder: (ctx) => _CreateOrJoinGroupSheet(state: state),
  );
}

class _CreateOrJoinGroupSheet extends StatefulWidget {
  final AppState state;
  const _CreateOrJoinGroupSheet({required this.state});

  @override
  State<_CreateOrJoinGroupSheet> createState() => _CreateOrJoinGroupSheetState();
}

class _CreateOrJoinGroupSheetState extends State<_CreateOrJoinGroupSheet> {
  int _tab = 0; // 0 = 创建群聊, 1 = 群号加群
  final TextEditingController _nameCtrl = TextEditingController();
  final TextEditingController _codeCtrl = TextEditingController();
  final Set<String> _selectedIds = {};
  bool _busy = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    if (widget.state.directoryResults.isEmpty) {
      widget.state.searchContacts('');
    }
  }

  @override
  void dispose() {
    _nameCtrl.dispose();
    _codeCtrl.dispose();
    super.dispose();
  }

  Future<void> _submitCreate() async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    final res = await widget.state.createGroupChat(
      name: _nameCtrl.text.trim(),
      memberIds: _selectedIds.toList(),
    );
    if (!mounted) return;
    if (res.error != null) {
      setState(() {
        _busy = false;
        _error = res.error;
      });
      return;
    }
    Navigator.pop(context);
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(content: Text('群聊已创建')),
    );
  }

  Future<void> _submitJoin() async {
    final code = _codeCtrl.text.trim();
    if (_busy || code.isEmpty) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    final err = await widget.state.joinGroupByCode(code);
    if (!mounted) return;
    if (err != null) {
      setState(() {
        _busy = false;
        _error = err;
      });
      return;
    }
    Navigator.pop(context);
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(content: Text('已加入群聊')),
    );
  }

  @override
  Widget build(BuildContext context) {
    final s = widget.state;
    final p = s.palette;
    final candidates = s.directoryResults.isNotEmpty
        ? s.directoryResults
        : s.onlineUsers;
    final bottomInset = MediaQuery.of(context).viewInsets.bottom;

    return SafeArea(
      top: false,
      child: Padding(
        padding: EdgeInsets.fromLTRB(18, 16, 18, 18 + bottomInset),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Container(
                  padding: const EdgeInsets.all(3),
                  decoration: BoxDecoration(
                    color: p.bgTint,
                    borderRadius: BorderRadius.circular(999),
                  ),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      _segChip(p, '创建群聊', _tab == 0, () {
                        setState(() {
                          _tab = 0;
                          _error = null;
                        });
                      }),
                      _segChip(p, '群号加群', _tab == 1, () {
                        setState(() {
                          _tab = 1;
                          _error = null;
                        });
                      }),
                    ],
                  ),
                ),
                const Spacer(),
                IconButton(
                  visualDensity: VisualDensity.compact,
                  onPressed: () => Navigator.pop(context),
                  icon: Icon(Icons.close_rounded, color: p.ink3, size: 20),
                ),
              ],
            ),
            const SizedBox(height: 14),
            if (_tab == 0) ...[
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 13),
                decoration: BoxDecoration(
                  color: p.bgTint,
                  borderRadius: BorderRadius.circular(14),
                ),
                child: TextField(
                  controller: _nameCtrl,
                  style: TextStyle(color: p.ink1, fontSize: 14),
                  decoration: InputDecoration(
                    hintText: '群聊名称（可选，如 研发讨论群）',
                    hintStyle: TextStyle(color: p.ink3, fontSize: 13),
                    border: InputBorder.none,
                  ),
                ),
              ),
              if (candidates.isNotEmpty) ...[
                const SizedBox(height: 12),
                Text(
                  '顺便拉同事进群（已选 ${_selectedIds.length} 人）',
                  style: TextStyle(
                    color: p.ink2,
                    fontSize: 12.2,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                const SizedBox(height: 8),
                ConstrainedBox(
                  constraints: const BoxConstraints(maxHeight: 168),
                  child: SingleChildScrollView(
                    child: Wrap(
                      spacing: 8,
                      runSpacing: 8,
                      children: candidates.map((u) {
                        final on = _selectedIds.contains(u.id);
                        return GestureDetector(
                          onTap: () {
                            setState(() {
                              if (on) {
                                _selectedIds.remove(u.id);
                              } else {
                                _selectedIds.add(u.id);
                              }
                            });
                          },
                          child: Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 10,
                              vertical: 6,
                            ),
                            decoration: BoxDecoration(
                              color: on ? p.brandMist : p.bgTint,
                              borderRadius: BorderRadius.circular(999),
                            ),
                            child: Row(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                QaAvatar(
                                  avatarKey: s.userAvatars[u.id] ?? s.userAvatars[u.name],
                                  name: u.name,
                                  size: 20,
                                ),
                                const SizedBox(width: 6),
                                Text(
                                  u.name,
                                  style: TextStyle(
                                    color: on ? p.brandDeep : p.ink1,
                                    fontSize: 12.5,
                                    fontWeight: on ? FontWeight.w600 : FontWeight.w500,
                                  ),
                                ),
                                if (on) ...[
                                  const SizedBox(width: 4),
                                  Icon(Icons.check_rounded, size: 14, color: p.brandDeep),
                                ],
                              ],
                            ),
                          ),
                        );
                      }).toList(),
                    ),
                  ),
                ),
              ],
              if (_error != null) ...[
                const SizedBox(height: 10),
                Text(_error!, style: TextStyle(color: p.coral, fontSize: 12.5)),
              ],
              const SizedBox(height: 14),
              InkPillButton(
                palette: p,
                label: _busy ? '创建中…' : '创建群聊',
                icon: Icons.group_add_rounded,
                fullWidth: true,
                onTap: _busy ? null : _submitCreate,
              ),
            ] else ...[
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 13),
                decoration: BoxDecoration(
                  color: p.bgTint,
                  borderRadius: BorderRadius.circular(14),
                ),
                child: TextField(
                  controller: _codeCtrl,
                  keyboardType: TextInputType.number,
                  style: TextStyle(color: p.ink1, fontSize: 14.5, letterSpacing: 1),
                  decoration: InputDecoration(
                    hintText: '输入 12 位群号',
                    hintStyle: TextStyle(color: p.ink3, fontSize: 13, letterSpacing: 0),
                    border: InputBorder.none,
                  ),
                  onSubmitted: (_) => _submitJoin(),
                ),
              ),
              if (_error != null) ...[
                const SizedBox(height: 10),
                Text(_error!, style: TextStyle(color: p.coral, fontSize: 12.5)),
              ],
              const SizedBox(height: 14),
              InkPillButton(
                palette: p,
                label: _busy ? '加入中…' : '立即加入群聊',
                icon: Icons.login_rounded,
                fullWidth: true,
                onTap: _busy ? null : _submitJoin,
              ),
            ],
          ],
        ),
      ),
    );
  }

  Widget _segChip(PaperPalette p, String label, bool active, VoidCallback onTap) {
    return GestureDetector(
      onTap: onTap,
      child: AnimatedContainer(
        duration: const Duration(milliseconds: 140),
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 6),
        decoration: BoxDecoration(
          color: active ? p.bgPaper : Colors.transparent,
          borderRadius: BorderRadius.circular(999),
          boxShadow: active
              ? [
                  const BoxShadow(
                    color: Color(0x140E1A16),
                    blurRadius: 6,
                    offset: Offset(0, 1.5),
                  ),
                ]
              : const [],
        ),
        child: Text(
          label,
          style: TextStyle(
            color: active ? p.ink1 : p.ink3,
            fontSize: 13,
            fontWeight: active ? FontWeight.w700 : FontWeight.w500,
          ),
        ),
      ),
    );
  }
}

/// Borderless Pure-Paper bottom sheet for Group Settings:
/// Rename, Invite Code, Pull Colleague In, Member List with Owner/Admin management,
/// Transfer Owner, Kick, Leave Group, and Dissolve Group.
Future<void> showGroupSettingsSheet(
  BuildContext context,
  AppState state,
  HubRoom room,
) async {
  final p = state.palette;
  await showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    backgroundColor: p.bgPaper,
    shape: const RoundedRectangleBorder(
      borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
    ),
    builder: (ctx) => _GroupSettingsSheet(state: state, room: room),
  );
}

class _GroupSettingsSheet extends StatefulWidget {
  final AppState state;
  final HubRoom room;
  const _GroupSettingsSheet({required this.state, required this.room});

  @override
  State<_GroupSettingsSheet> createState() => _GroupSettingsSheetState();
}

class _GroupSettingsSheetState extends State<_GroupSettingsSheet> {
  HubGroupDetails? _details;
  bool _loading = true;
  bool _busy = false;
  String? _error;
  final TextEditingController _inviteCtrl = TextEditingController();

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void dispose() {
    _inviteCtrl.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      final d = await widget.state.fetchGroupDetails(widget.room.id);
      if (!mounted) return;
      setState(() {
        _details = d;
        _loading = false;
      });
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _loading = false;
        _error = e.toString().replaceFirst('Exception: ', '');
      });
    }
  }

  void _toast(String msg) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(msg)));
  }

  Future<void> _promptRename() async {
    final p = widget.state.palette;
    final ctrl = TextEditingController(
      text: _details?.project ?? _details?.name ?? widget.room.name,
    );
    final next = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        backgroundColor: p.bgPaper,
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
        title: Text(
          '修改群聊名称',
          style: TextStyle(color: p.ink1, fontSize: 16, fontWeight: FontWeight.w700),
        ),
        content: Container(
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
              hintText: '输入新的群聊名称…',
              hintStyle: TextStyle(color: p.ink3, fontSize: 13),
              border: InputBorder.none,
            ),
            onSubmitted: (v) => Navigator.pop(ctx, v),
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: Text('取消', style: TextStyle(color: p.ink3)),
          ),
          InkPillButton(
            palette: p,
            label: '保存',
            compact: true,
            onTap: () => Navigator.pop(ctx, ctrl.text),
          ),
        ],
      ),
    );
    ctrl.dispose();
    if (next == null || next.trim().isEmpty) return;
    setState(() => _busy = true);
    final err = await widget.state.renameGroupChat(widget.room.id, next.trim());
    if (!mounted) return;
    setState(() => _busy = false);
    if (err != null) {
      _toast(err);
    } else {
      _toast('群聊名称已更新');
      await _load();
    }
  }

  Future<void> _inviteByName() async {
    final name = _inviteCtrl.text.trim();
    if (name.isEmpty || _busy) return;
    setState(() => _busy = true);
    final err = await widget.state.inviteMemberToGroup(widget.room.id, name: name);
    if (!mounted) return;
    setState(() => _busy = false);
    if (err != null) {
      _toast(err);
    } else {
      _inviteCtrl.clear();
      _toast('已将 $name 加入群聊');
      await _load();
    }
  }

  Future<void> _refreshCode() async {
    if (_busy) return;
    setState(() => _busy = true);
    final res = await widget.state.refreshGroupInviteCode(widget.room.id);
    if (!mounted) return;
    setState(() => _busy = false);
    if (res.error != null) {
      _toast(res.error!);
    } else {
      _toast('群号已刷新（7 天有效）');
      await _load();
    }
  }

  Future<bool> _confirmDanger(String title, String body, String confirmText) async {
    final p = widget.state.palette;
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        backgroundColor: p.bgPaper,
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
        title: Text(
          title,
          style: TextStyle(color: p.coral, fontSize: 16, fontWeight: FontWeight.w700),
        ),
        content: Text(body, style: TextStyle(color: p.ink2, fontSize: 13.5, height: 1.5)),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text('取消', style: TextStyle(color: p.ink3)),
          ),
          TextButton(
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(
              confirmText,
              style: TextStyle(color: p.coral, fontWeight: FontWeight.w700),
            ),
          ),
        ],
      ),
    );
    return ok == true;
  }

  Future<void> _openMemberActions(HubGroupMember m, String myRole) async {
    final p = widget.state.palette;
    final isOwner = myRole == 'owner';
    final canKick = (isOwner && m.role != 'owner') ||
        (myRole == 'admin' && m.role == 'member');
    if (!isOwner && !canKick) return;

    await showModalBottomSheet<void>(
      context: context,
      backgroundColor: p.bgPaper,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(22)),
      ),
      builder: (ctx) => SafeArea(
        top: false,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 14, 16, 16),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
                child: Text(
                  '管理成员 · ${m.name}',
                  style: TextStyle(
                    color: p.ink1,
                    fontSize: 15,
                    fontWeight: FontWeight.w700,
                  ),
                ),
              ),
              if (isOwner && m.role != 'owner')
                ListTile(
                  leading: Icon(
                    m.role == 'admin'
                        ? Icons.remove_moderator_outlined
                        : Icons.admin_panel_settings_outlined,
                    color: p.brandDeep,
                  ),
                  title: Text(
                    m.role == 'admin' ? '取消管理员' : '设为管理员',
                    style: TextStyle(color: p.ink1, fontSize: 14),
                  ),
                  onTap: () async {
                    Navigator.pop(ctx);
                    final err = await widget.state.setGroupAdmin(
                      widget.room.id,
                      m.id,
                      m.role != 'admin',
                    );
                    if (err != null) {
                      _toast(err);
                    } else {
                      _toast(m.role == 'admin' ? '已取消管理员' : '已设为管理员');
                      await _load();
                    }
                  },
                ),
              if (isOwner && m.role != 'owner')
                ListTile(
                  leading: Icon(Icons.swap_horiz_rounded, color: p.ochre),
                  title: Text(
                    '转让群主给 ${m.name}',
                    style: TextStyle(color: p.ink1, fontSize: 14),
                  ),
                  subtitle: Text(
                    '转让后你自动变为管理员',
                    style: TextStyle(color: p.ink3, fontSize: 12),
                  ),
                  onTap: () async {
                    Navigator.pop(ctx);
                    final yes = await _confirmDanger(
                      '确认转让群主？',
                      '将把群主权限转让给「${m.name}」，转让后你将变为管理员。',
                      '确认转让',
                    );
                    if (!yes) return;
                    final err = await widget.state.transferGroupOwner(
                      widget.room.id,
                      m.id,
                    );
                    if (err != null) {
                      _toast(err);
                    } else {
                      _toast('已将群主转让给 ${m.name}');
                      await _load();
                    }
                  },
                ),
              if (canKick)
                ListTile(
                  leading: Icon(Icons.person_remove_outlined, color: p.coral),
                  title: Text(
                    '移出群聊',
                    style: TextStyle(
                      color: p.coral,
                      fontSize: 14,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                  onTap: () async {
                    Navigator.pop(ctx);
                    final yes = await _confirmDanger(
                      '移出成员',
                      '确定将「${m.name}」移出本群吗？',
                      '确认移出',
                    );
                    if (!yes) return;
                    final err = await widget.state.kickGroupMember(
                      widget.room.id,
                      m.id,
                    );
                    if (err != null) {
                      _toast(err);
                    } else {
                      _toast('已移出 ${m.name}');
                      await _load();
                    }
                  },
                ),
            ],
          ),
        ),
      ),
    );
  }

  Future<void> _handleDissolve() async {
    final yes = await _confirmDanger(
      '永久解散群聊？',
      '解散后本群所有消息、群云盘记录和成员关系将被永久清空且无法恢复。如需保留群聊，可先将群主转让给其他成员。',
      '确认解散',
    );
    if (!yes) return;
    setState(() => _busy = true);
    final err = await widget.state.dissolveGroupChat(widget.room.id);
    if (!mounted) return;
    setState(() => _busy = false);
    if (err != null) {
      _toast(err);
      return;
    }
    Navigator.pop(context);
    _toast('群聊已解散');
  }

  Future<void> _handleLeave() async {
    final yes = await _confirmDanger(
      '退出群聊？',
      '退出后你将不再收到本群消息。',
      '确认退出',
    );
    if (!yes) return;
    setState(() => _busy = true);
    final err = await widget.state.leaveGroupChat(widget.room.id);
    if (!mounted) return;
    setState(() => _busy = false);
    if (err != null) {
      _toast(err);
      return;
    }
    Navigator.pop(context);
    _toast('已退出群聊');
  }

  @override
  Widget build(BuildContext context) {
    final s = widget.state;
    final p = s.palette;
    final myId = s.device?.id ?? 'me';
    final d = _details;
    final myRole = d?.myRole ?? widget.room.myRole;
    final isOwner = myRole == 'owner' || widget.room.isOwner;
    final canManage = isOwner || myRole == 'admin' || widget.room.isAdmin;
    final maxH = MediaQuery.of(context).size.height * 0.82;

    return SafeArea(
      top: false,
      child: ConstrainedBox(
        constraints: BoxConstraints(maxHeight: maxH),
        child: Padding(
          padding: EdgeInsets.fromLTRB(
            18,
            16,
            18,
            16 + MediaQuery.of(context).viewInsets.bottom,
          ),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              // Header: Group name + Role badge + Rename button
              Row(
                children: [
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          children: [
                            Flexible(
                              child: Text(
                                d?.name ?? widget.room.name,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  color: p.ink1,
                                  fontSize: 16,
                                  fontWeight: FontWeight.w700,
                                ),
                              ),
                            ),
                            const SizedBox(width: 8),
                            _roleBadge(p, myRole),
                          ],
                        ),
                        const SizedBox(height: 2),
                        Text(
                          '${d?.members.length ?? widget.room.members} 名群成员',
                          style: TextStyle(color: p.ink3, fontSize: 12),
                        ),
                      ],
                    ),
                  ),
                  if (canManage)
                    IconButton(
                      tooltip: '修改群名',
                      onPressed: _busy ? null : _promptRename,
                      icon: Icon(Icons.edit_outlined, size: 19, color: p.brandDeep),
                    ),
                  IconButton(
                    tooltip: '关闭',
                    onPressed: () => Navigator.pop(context),
                    icon: Icon(Icons.close_rounded, size: 20, color: p.ink3),
                  ),
                ],
              ),
              const SizedBox(height: 10),
              Expanded(
                child: _loading
                    ? Center(
                        child: CircularProgressIndicator(
                          strokeWidth: 2.2,
                          color: p.brand,
                        ),
                      )
                    : _error != null
                        ? Center(
                            child: Column(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                Text(_error!, style: TextStyle(color: p.coral, fontSize: 13)),
                                const SizedBox(height: 10),
                                InkPillButton(
                                  palette: p,
                                  label: '重试',
                                  compact: true,
                                  onTap: _load,
                                ),
                              ],
                            ),
                          )
                        : ListView(
                            shrinkWrap: true,
                            children: [
                              if (canManage) ...[
                                ShadowPaperCard(
                                  palette: p,
                                  color: p.bgTint,
                                  radius: 16,
                                  padding: const EdgeInsets.all(12),
                                  child: Column(
                                    crossAxisAlignment: CrossAxisAlignment.start,
                                    children: [
                                      Row(
                                        children: [
                                          Text(
                                            '群号邀请',
                                            style: TextStyle(
                                              color: p.ink1,
                                              fontSize: 13,
                                              fontWeight: FontWeight.w700,
                                            ),
                                          ),
                                          const Spacer(),
                                          GestureDetector(
                                            onTap: _busy ? null : _refreshCode,
                                            child: Text(
                                              '刷新群号',
                                              style: TextStyle(
                                                color: p.brandDeep,
                                                fontSize: 12,
                                                fontWeight: FontWeight.w600,
                                              ),
                                            ),
                                          ),
                                        ],
                                      ),
                                      const SizedBox(height: 8),
                                      if (d?.code != null && d!.code!.isNotEmpty)
                                        GestureDetector(
                                          onTap: () {
                                            Clipboard.setData(ClipboardData(text: d.code!));
                                            _toast('已复制群号：${d.code}');
                                          },
                                          child: Container(
                                            width: double.infinity,
                                            padding: const EdgeInsets.symmetric(
                                              horizontal: 12,
                                              vertical: 8,
                                            ),
                                            decoration: BoxDecoration(
                                              color: p.brandMist,
                                              borderRadius: BorderRadius.circular(10),
                                            ),
                                            child: Row(
                                              children: [
                                                Expanded(
                                                  child: Text(
                                                    d.code!,
                                                    style: TextStyle(
                                                      color: p.brandDeep,
                                                      fontSize: 15,
                                                      fontWeight: FontWeight.w700,
                                                      letterSpacing: 1.2,
                                                    ),
                                                  ),
                                                ),
                                                Icon(
                                                  Icons.copy_rounded,
                                                  size: 16,
                                                  color: p.brandDeep,
                                                ),
                                              ],
                                            ),
                                          ),
                                        )
                                      else
                                        Text(
                                          '群号已失效，点击右上角「刷新群号」生成新的 7 天有效群号',
                                          style: TextStyle(color: p.ink3, fontSize: 12),
                                        ),
                                      const SizedBox(height: 10),
                                      Row(
                                        children: [
                                          Expanded(
                                            child: Container(
                                              padding: const EdgeInsets.symmetric(horizontal: 11),
                                              decoration: BoxDecoration(
                                                color: p.bgPaper,
                                                borderRadius: BorderRadius.circular(12),
                                              ),
                                              child: TextField(
                                                controller: _inviteCtrl,
                                                style: TextStyle(color: p.ink1, fontSize: 13.2),
                                                decoration: InputDecoration(
                                                  hintText: '输入同事账号直接拉入群',
                                                  hintStyle: TextStyle(color: p.ink3, fontSize: 12.2),
                                                  border: InputBorder.none,
                                                  isDense: true,
                                                  contentPadding: const EdgeInsets.symmetric(vertical: 9),
                                                ),
                                                onSubmitted: (_) => _inviteByName(),
                                              ),
                                            ),
                                          ),
                                          const SizedBox(width: 8),
                                          InkPillButton(
                                            palette: p,
                                            label: '拉入',
                                            compact: true,
                                            onTap: _busy ? null : _inviteByName,
                                          ),
                                        ],
                                      ),
                                    ],
                                  ),
                                ),
                                const SizedBox(height: 14),
                              ],
                              Text(
                                '群成员（点击成员可管理权限）',
                                style: TextStyle(
                                  color: p.ink2,
                                  fontSize: 12.5,
                                  fontWeight: FontWeight.w700,
                                ),
                              ),
                              const SizedBox(height: 8),
                              ...(d?.members ?? const <HubGroupMember>[]).map((m) {
                                final isMe = m.id == myId;
                                final manageable = !isMe &&
                                    ((isOwner && m.role != 'owner') ||
                                        (myRole == 'admin' && m.role == 'member'));
                                return Padding(
                                  padding: const EdgeInsets.only(bottom: 7),
                                  child: ShadowPaperCard(
                                    palette: p,
                                    color: p.bgPaper,
                                    radius: 14,
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 12,
                                      vertical: 9,
                                    ),
                                    onTap: manageable
                                        ? () => _openMemberActions(m, myRole)
                                        : null,
                                    child: Row(
                                      children: [
                                        QaAvatar(
                                          avatarKey: m.avatar.isNotEmpty
                                              ? m.avatar
                                              : (s.userAvatars[m.id] ?? s.userAvatars[m.name]),
                                          name: m.name,
                                          size: 34,
                                        ),
                                        const SizedBox(width: 10),
                                        Expanded(
                                          child: Column(
                                            crossAxisAlignment: CrossAxisAlignment.start,
                                            children: [
                                              Row(
                                                children: [
                                                  Flexible(
                                                    child: Text(
                                                      isMe ? '${m.name}（我）' : m.name,
                                                      overflow: TextOverflow.ellipsis,
                                                      style: TextStyle(
                                                        color: p.ink1,
                                                        fontSize: 13.8,
                                                        fontWeight: FontWeight.w600,
                                                      ),
                                                    ),
                                                  ),
                                                  if (m.online) ...[
                                                    const SizedBox(width: 6),
                                                    Container(
                                                      width: 7,
                                                      height: 7,
                                                      decoration: BoxDecoration(
                                                        color: p.brand,
                                                        shape: BoxShape.circle,
                                                      ),
                                                    ),
                                                  ],
                                                ],
                                              ),
                                              Text(
                                                m.online ? '在线' : '离线',
                                                style: TextStyle(color: p.ink3, fontSize: 11.5),
                                              ),
                                            ],
                                          ),
                                        ),
                                        _roleBadge(p, m.role),
                                        if (manageable) ...[
                                          const SizedBox(width: 4),
                                          Icon(
                                            Icons.more_horiz_rounded,
                                            size: 18,
                                            color: p.ink3,
                                          ),
                                        ],
                                      ],
                                    ),
                                  ),
                                );
                              }),
                              const SizedBox(height: 12),
                              // Danger zone: Dissolve (owner) or Leave (non-owner)
                              GestureDetector(
                                onTap: _busy
                                    ? null
                                    : (isOwner ? _handleDissolve : _handleLeave),
                                child: Container(
                                  width: double.infinity,
                                  padding: const EdgeInsets.symmetric(vertical: 12),
                                  alignment: Alignment.center,
                                  decoration: BoxDecoration(
                                    color: p.coralSoft,
                                    borderRadius: BorderRadius.circular(14),
                                  ),
                                  child: Text(
                                    isOwner ? '解散群聊' : '退出群聊',
                                    style: TextStyle(
                                      color: p.coral,
                                      fontSize: 14,
                                      fontWeight: FontWeight.w700,
                                    ),
                                  ),
                                ),
                              ),
                              if (isOwner)
                                Padding(
                                  padding: const EdgeInsets.only(top: 6),
                                  child: Text(
                                    '如需保留群聊并离开，请先点击成员将其设为新群主。',
                                    textAlign: TextAlign.center,
                                    style: TextStyle(color: p.ink3, fontSize: 11.2),
                                  ),
                                ),
                            ],
                          ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _roleBadge(PaperPalette p, String role) {
    if (role == 'owner') {
      return Container(
        padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2.5),
        decoration: BoxDecoration(
          color: p.brandMist,
          borderRadius: BorderRadius.circular(999),
        ),
        child: Text(
          '群主',
          style: TextStyle(
            color: p.brandDeep,
            fontSize: 11,
            fontWeight: FontWeight.w700,
          ),
        ),
      );
    }
    if (role == 'admin') {
      return Container(
        padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2.5),
        decoration: BoxDecoration(
          color: p.ochreSoft,
          borderRadius: BorderRadius.circular(999),
        ),
        child: Text(
          '管理员',
          style: TextStyle(
            color: p.ochre,
            fontSize: 11,
            fontWeight: FontWeight.w700,
          ),
        ),
      );
    }
    return const SizedBox.shrink();
  }
}
