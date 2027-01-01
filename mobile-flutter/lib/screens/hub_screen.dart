import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/hub_models.dart';
import '../models/hub_stickers.dart';
import '../services/file_opener.dart';
import '../state/app_state.dart';
import '../theme/paper_tone.dart';
import '../widgets/common_widgets.dart';
import '../widgets/hub_contacts_view.dart';
import '../widgets/hub_group_sheet.dart';
import 'game_player_screen.dart';
import 'markdown_reader_screen.dart';

/// Tab 1: 聊天 — Messages + Room Cloud Drive + Colleague Discovery unified.
/// Borderless Pure-Paper floating shadows + real desktop-iced studio-icons / material-icons.
class HubScreen extends StatefulWidget {
  final AppState state;
  final bool miniMode;
  final VoidCallback? onExpandFullscreen;
  final VoidCallback? onCloseMini;

  const HubScreen({
    super.key,
    required this.state,
    this.miniMode = false,
    this.onExpandFullscreen,
    this.onCloseMini,
  });

  @override
  State<HubScreen> createState() => _HubScreenState();
}

class _HubScreenState extends State<HubScreen> {
  int _subTab = 0; // 0 = 消息, 1 = 云盘, 2 = 好友
  String _driveFilter = 'all';
  bool _pickerOpen = false;
  int _pickerTab = 0; // 0 = 小绿团, 1 = 寄居蟹, 2 = Emoji
  bool _sendingMsg = false;
  final TextEditingController _msgCtrl = TextEditingController();
  final ScrollController _chatScrollCtrl = ScrollController();

  @override
  void dispose() {
    _msgCtrl.dispose();
    _chatScrollCtrl.dispose();
    super.dispose();
  }

  void _scrollChatToBottom() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!_chatScrollCtrl.hasClients) return;
      _chatScrollCtrl.animateTo(
        _chatScrollCtrl.position.maxScrollExtent,
        duration: const Duration(milliseconds: 180),
        curve: Curves.easeOut,
      );
    });
  }

  Future<void> _pickAndUploadFile({bool alsoSaveToDrive = true}) async {
    final s = widget.state;
    if (s.activeRoom == null) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('请先开启私密云盘或选择一个聊天房间')),
      );
      return;
    }
    try {
      final result = await FilePicker.platform.pickFiles(withData: true);
      if (result == null || result.files.isEmpty) return;
      final picked = result.files.first;
      Uint8List? bytes = picked.bytes;
      if (bytes == null && !kIsWeb && picked.path != null) {
        bytes = await File(picked.path!).readAsBytes();
      }
      if (bytes == null) {
        if (mounted) {
          ScaffoldMessenger.of(context).showSnackBar(
            const SnackBar(content: Text('无法读取所选文件内容')),
          );
        }
        return;
      }
      final err = await s.uploadBytesToActiveRoom(
        fileName: picked.name,
        bytes: bytes,
        alsoSaveToDrive: alsoSaveToDrive,
      );
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text(err ?? '已发送：${picked.name}')),
        );
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text('选择文件失败：$e')),
        );
      }
    }
  }

  Future<void> _promptCreateFolder() async {
    final s = widget.state;
    final p = s.palette;
    final ctrl = TextEditingController();
    final name = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        backgroundColor: p.bgPaper,
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
        title: Text(
          '新建云盘文件夹',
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
              hintText: '输入文件夹名称…',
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
            label: '创建',
            compact: true,
            onTap: () => Navigator.pop(ctx, ctrl.text),
          ),
        ],
      ),
    );
    ctrl.dispose();
    if (name == null || name.trim().isEmpty) return;
    final err = await s.createDriveFolder(name);
    if (mounted) {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text(err ?? '已创建文件夹：$name')),
      );
    }
  }

  Future<void> _openRoomPicker() async {
    final s = widget.state;
    final p = s.palette;
    final hasPrivate = s.rooms.any((r) => r.isPersonalDrive);
    showModalBottomSheet(
      context: context,
      backgroundColor: p.bgPaper,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (ctx) => SafeArea(
        top: false,
        child: Padding(
          padding: const EdgeInsets.all(18),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Text(
                    '切换会话 / 云盘',
                    style: TextStyle(
                      color: p.ink1,
                      fontSize: 15.5,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                  const Spacer(),
                  Text(
                    s.hubStatus,
                    style: TextStyle(color: p.brandDeep, fontSize: 12),
                  ),
                ],
              ),
              const SizedBox(height: 12),
              if (s.device != null)
                Padding(
                  padding: const EdgeInsets.only(bottom: 10),
                  child: Row(
                    children: [
                      Expanded(
                        child: InkPillButton(
                          palette: p,
                          label: '创建 / 加入群聊',
                          icon: Icons.group_add_rounded,
                          compact: true,
                          fullWidth: true,
                          onTap: () {
                            Navigator.pop(ctx);
                            showCreateOrJoinGroupSheet(context, s);
                          },
                        ),
                      ),
                      if (!hasPrivate) ...[
                        const SizedBox(width: 8),
                        Expanded(
                          child: InkPillButton(
                            palette: p,
                            label: '开启私密云盘',
                            icon: Icons.cloud_outlined,
                            compact: true,
                            fullWidth: true,
                            onTap: () async {
                              Navigator.pop(ctx);
                              final err = await s.ensurePrivateDriveRoom();
                              if (mounted && err != null) {
                                ScaffoldMessenger.of(context)
                                    .showSnackBar(SnackBar(content: Text(err)));
                              }
                            },
                          ),
                        ),
                      ],
                    ],
                  ),
                ),
              ...s.rooms.map((r) {
                final active = r.id == s.activeRoom?.id;
                return Padding(
                  padding: const EdgeInsets.only(bottom: 8),
                  child: ShadowPaperCard(
                    palette: p,
                    active: active,
                    color: active ? p.brandMist : p.bgPaper,
                    radius: 16,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 12,
                      vertical: 10,
                    ),
                    onTap: () {
                      s.selectRoom(r.id);
                      Navigator.pop(ctx);
                    },
                    child: Row(
                      children: [
                        r.isPersonalDrive
                            ? Container(
                                width: 34,
                                height: 34,
                                alignment: Alignment.center,
                                decoration: BoxDecoration(
                                  color: p.brand,
                                  shape: BoxShape.circle,
                                ),
                                child: Text(
                                  '我',
                                  style: TextStyle(
                                    color: p.brandInk,
                                    fontWeight: FontWeight.w700,
                                    fontSize: 13,
                                  ),
                                ),
                              )
                            : QaAvatar(
                                avatarKey: s.userAvatars[r.peerId ?? r.name],
                                name: r.name,
                                size: 34,
                              ),
                        const SizedBox(width: 11),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                r.isPersonalDrive ? '我的私密云盘' : r.name,
                                style: TextStyle(
                                  color: p.ink1,
                                  fontWeight: FontWeight.w600,
                                  fontSize: 14,
                                ),
                              ),
                              Text(
                                r.isPersonalDrive
                                    ? '私密云盘 · 仅自己可见'
                                    : '${r.isDirect ? '私聊' : '群聊'} · ${r.members} 人'
                                        '${r.isGroupChat && r.isOwner ? ' · 群主' : (r.isGroupChat && r.isAdmin ? ' · 管理员' : '')}',
                                style: TextStyle(color: p.ink3, fontSize: 12),
                              ),
                            ],
                          ),
                        ),
                        if (active)
                          Icon(Icons.check_rounded, color: p.brandDeep, size: 18),
                      ],
                    ),
                  ),
                );
              }),
            ],
          ),
        ),
      ),
    );
  }

  void _showMessageMenu(HubMail m, bool isMine, HubAttachmentMeta? att) {
    final s = widget.state;
    final p = s.palette;
    if (m.recalledAt != null) return;
    showModalBottomSheet<void>(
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
            children: [
              if (att == null)
                ListTile(
                  leading: Icon(Icons.copy_rounded, color: p.ink1, size: 20),
                  title: Text('复制消息', style: TextStyle(color: p.ink1, fontSize: 14)),
                  onTap: () {
                    Clipboard.setData(ClipboardData(text: m.text));
                    Navigator.pop(ctx);
                    ScaffoldMessenger.of(context).showSnackBar(
                      const SnackBar(content: Text('已复制到剪贴板')),
                    );
                  },
                ),
              if (att != null)
                ListTile(
                  leading: Icon(Icons.cloud_done_outlined, color: p.brandDeep, size: 20),
                  title: Text(
                    '转存到本群云盘',
                    style: TextStyle(color: p.brandDeep, fontSize: 14, fontWeight: FontWeight.w600),
                  ),
                  onTap: () async {
                    Navigator.pop(ctx);
                    final err = await s.saveAttachmentToDrive(
                      roomId: m.roomId,
                      attachmentId: att.id,
                      name: att.name,
                    );
                    if (mounted) {
                      ScaffoldMessenger.of(context).showSnackBar(
                        SnackBar(content: Text(err ?? '已转存到云盘：${att.name}')),
                      );
                    }
                  },
                ),
              if (isMine)
                ListTile(
                  leading: Icon(Icons.undo_rounded, color: p.coral, size: 20),
                  title: Text(
                    '撤回消息',
                    style: TextStyle(color: p.coral, fontSize: 14, fontWeight: FontWeight.w600),
                  ),
                  onTap: () async {
                    Navigator.pop(ctx);
                    final err = await s.recallHubMessage(m.roomId, m.seq);
                    if (mounted && err != null) {
                      ScaffoldMessenger.of(context)
                          .showSnackBar(SnackBar(content: Text(err)));
                    }
                  },
                ),
            ],
          ),
        ),
      ),
    );
  }

  void _openImageLightbox(Uint8List bytes, String title) {
    Navigator.push(
      context,
      MaterialPageRoute(
        builder: (_) => Scaffold(
          backgroundColor: Colors.black,
          appBar: AppBar(
            backgroundColor: Colors.black,
            foregroundColor: Colors.white,
            title: Text(title, style: const TextStyle(fontSize: 14)),
          ),
          body: Center(
            child: InteractiveViewer(
              minScale: 0.6,
              maxScale: 4.0,
              child: Image.memory(bytes, fit: BoxFit.contain),
            ),
          ),
        ),
      ),
    );
  }

  Future<void> _handleFileAction({
    required String key,
    required String urlPath,
    required String fileName,
    required int size,
    required bool isMarkdown,
  }) async {
    final s = widget.state;
    final task = s.downloads[key];

    if (task?.phase == HubDownloadPhase.downloading) {
      s.pauseDownload(key);
      return;
    }

    String? localPath =
        task?.phase == HubDownloadPhase.completed ? task?.localPath : null;

    localPath ??= await s.downloadOrResume(
      key: key,
      urlPath: urlPath,
      fileName: fileName,
      expectedSize: size,
    );

    if (!mounted || localPath == null) return;

    if (isMarkdown) {
      final md = await s.loadMarkdownText(key, localPath, fileName);
      if (!mounted) return;
      Navigator.push(
        context,
        MaterialPageRoute(
          builder: (_) => MarkdownReaderScreen(
            state: s,
            title: fileName,
            markdown: md,
          ),
        ),
      );
      return;
    }

    final err = await ExternalFileOpener.openExternal(localPath);
    if (mounted && err != null) {
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(err)));
    }
  }

  @override
  Widget build(BuildContext context) {
    final s = widget.state;
    final p = s.palette;
    final room = s.activeRoom;

    return StarrySkyBackdrop(
      palette: p,
      bottomMist: false,
      child: Column(
        children: [
          // Borderless Top Header: Back + 消息 / 云盘 / 好友 + Avatar (or Mini-Window Expand / Close)
          Padding(
            padding: EdgeInsets.fromLTRB(
              widget.miniMode ? 10 : 6,
              widget.miniMode ? 4 : 8,
              widget.miniMode ? 8 : 12,
              widget.miniMode ? 4 : 8,
            ),
            child: Row(
              children: [
                if (!widget.miniMode) ...[
                  IconButton(
                    key: const Key('hub_back_btn'),
                    visualDensity: VisualDensity.compact,
                    tooltip: '返回 AI 工作',
                    icon: Icon(Icons.chevron_left_rounded, size: 26, color: p.ink1),
                    onPressed: () => s.setBottomTab(0),
                  ),
                  const SizedBox(width: 2),
                ],
                Container(
                  padding: const EdgeInsets.all(3),
                  decoration: BoxDecoration(
                    color: p.bgTint,
                    borderRadius: BorderRadius.circular(999),
                  ),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      _HubSeg(
                        palette: p,
                        label: '消息',
                        active: _subTab == 0,
                        onTap: () => setState(() => _subTab = 0),
                      ),
                      _HubSeg(
                        palette: p,
                        label: '云盘',
                        active: _subTab == 1,
                        onTap: () {
                          setState(() => _subTab = 1);
                          s.loadDriveForActiveRoom();
                        },
                      ),
                      _HubSeg(
                        palette: p,
                        label: '好友',
                        active: _subTab == 2,
                        badgeDot: s.friendRequests.isNotEmpty,
                        onTap: () {
                          setState(() => _subTab = 2);
                          s.searchContacts('');
                        },
                      ),
                    ],
                  ),
                ),
                const Spacer(),
                IconButton(
                  visualDensity: VisualDensity.compact,
                  tooltip: '手动同步',
                  icon: Icon(Icons.refresh_rounded, size: 18, color: p.ink2),
                  onPressed: () {
                    s.syncHubNow();
                    s.loadDriveForActiveRoom();
                    if (_subTab == 2) s.searchContacts('');
                  },
                ),
                if (widget.miniMode) ...[
                  if (widget.onExpandFullscreen != null)
                    IconButton(
                      visualDensity: VisualDensity.compact,
                      tooltip: '放大到完整聊天界面',
                      icon: Icon(
                        Icons.open_in_full_rounded,
                        size: 18,
                        color: p.brandDeep,
                      ),
                      onPressed: widget.onExpandFullscreen,
                    ),
                  if (widget.onCloseMini != null)
                    IconButton(
                      visualDensity: VisualDensity.compact,
                      tooltip: '收起小窗',
                      icon: Icon(Icons.close_rounded, size: 19, color: p.ink2),
                      onPressed: widget.onCloseMini,
                    ),
                ] else ...[
                  const SizedBox(width: 2),
                  InkWell(
                    key: const Key('hub_avatar_btn'),
                    onTap: () => s.setBottomTab(2),
                    borderRadius: BorderRadius.circular(999),
                    child: QaAvatar(
                      avatarKey: s.meAvatar,
                      name: s.device?.name ?? '梁辰',
                      size: 29,
                    ),
                  ),
                ],
              ],
            ),
          ),

          // Active room switcher pill (shown on 消息 & 云盘)
          if (_subTab != 2)
            Padding(
              padding: const EdgeInsets.fromLTRB(14, 2, 14, 8),
              child: ShadowPaperCard(
                palette: p,
                radius: 15,
                padding:
                    const EdgeInsets.symmetric(horizontal: 13, vertical: 9),
                onTap: _openRoomPicker,
                child: Row(
                  children: [
                    if (room?.isPersonalDrive ?? true)
                      Container(
                        width: 22,
                        height: 22,
                        alignment: Alignment.center,
                        decoration: BoxDecoration(
                          color: p.brand,
                          shape: BoxShape.circle,
                        ),
                        child: Text(
                          '我',
                          style: TextStyle(
                            color: p.brandInk,
                            fontSize: 10.5,
                            fontWeight: FontWeight.w700,
                          ),
                        ),
                      )
                    else
                      Icon(Icons.forum_outlined, size: 17, color: p.brandDeep),
                    const SizedBox(width: 9),
                    Expanded(
                      child: Row(
                        children: [
                          Flexible(
                            child: Text(
                              room == null
                                  ? '未选择房间'
                                  : (room.isPersonalDrive
                                      ? '我的私密云盘'
                                      : room.name),
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                color: p.ink1,
                                fontSize: 13.5,
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                          ),
                          const SizedBox(width: 4),
                          Icon(
                            Icons.keyboard_arrow_down_rounded,
                            size: 16,
                            color: p.ink3,
                          ),
                        ],
                      ),
                    ),
                    if (room != null && room.isGroupChat) ...[
                      GestureDetector(
                        onTap: () => showGroupSettingsSheet(context, s, room),
                        child: Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 9,
                            vertical: 4,
                          ),
                          decoration: BoxDecoration(
                            color: p.brandMist,
                            borderRadius: BorderRadius.circular(999),
                          ),
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              Icon(
                                Icons.group_outlined,
                                size: 13.5,
                                color: p.brandDeep,
                              ),
                              const SizedBox(width: 4),
                              Text(
                                '群管理',
                                style: TextStyle(
                                  color: p.brandDeep,
                                  fontSize: 11.5,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ] else
                      Text(
                        s.hubStatus,
                        style: TextStyle(
                          color: p.brandDeep,
                          fontSize: 11.5,
                          fontWeight: FontWeight.w500,
                        ),
                      ),
                  ],
                ),
              ),
            ),

          Expanded(
            child: switch (_subTab) {
              0 => _buildChatTimeline(s, room),
              1 => _buildCloudDrive(s, room),
              _ => HubContactsView(
                  state: s,
                  onOpenRoomChat: () => setState(() => _subTab = 0),
                ),
            },
          ),
        ],
      ),
    );
  }

  Widget _buildChatTimeline(AppState s, HubRoom? room) {
    final p = s.palette;
    final msgs = room == null ? const <HubMail>[] : s.messagesForRoom(room.id);
    final myId = s.device?.id ?? 'me';

    return Column(
      children: [
        Expanded(
          child: msgs.isEmpty
              ? Center(
                  child: Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 28),
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Text(
                          room == null
                              ? '当前服务器暂无聊天会话，可先开启私密云盘或去「好友」找同事'
                              : '暂无消息，可在下方发文字、传图片或文件',
                          textAlign: TextAlign.center,
                          style: TextStyle(color: p.ink3, fontSize: 12.8),
                        ),
                        if (room == null && s.device != null) ...[
                          const SizedBox(height: 14),
                          InkPillButton(
                            palette: p,
                            label: '开启我的私密云盘',
                            compact: true,
                            onTap: () async {
                              final err = await s.ensurePrivateDriveRoom();
                              if (mounted && err != null) {
                                ScaffoldMessenger.of(context)
                                    .showSnackBar(SnackBar(content: Text(err)));
                              }
                            },
                          ),
                        ],
                      ],
                    ),
                  ),
                )
              : ListView.separated(
                  controller: _chatScrollCtrl,
                  padding: const EdgeInsets.fromLTRB(14, 10, 14, 14),
                  itemCount: msgs.length,
                  separatorBuilder: (_, __) => const SizedBox(height: 12),
                  itemBuilder: (_, i) {
                    final m = msgs[i];
                    final isMine = m.from == myId || m.from == 'me';
                    final att = m.recalledAt == null ? m.attachmentMeta : null;
                    final gameInvite = m.gameInvite;
                    final sticker = m.stickerPayload;
                    final avatar = QaAvatar(
                      avatarKey: isMine
                          ? s.meAvatar
                          : (s.userAvatars[m.from] ?? s.userAvatars[m.sender]),
                      name: m.sender,
                      size: 32,
                    );

                    Widget bubble;
                    if (att != null && (m.kind == 'image' || att.isImage)) {
                      final imgBytes = s.imageBytesCache[att.id];
                      if (imgBytes == null && s.device != null) {
                        WidgetsBinding.instance.addPostFrameCallback((_) {
                          s.ensureImageLoaded(att.id);
                        });
                      }
                      bubble = ShadowPaperCard(
                        palette: p,
                        radius: 16,
                        padding: const EdgeInsets.all(4),
                        onTap: imgBytes == null
                            ? null
                            : () => _openImageLightbox(imgBytes, att.name),
                        child: ClipRRect(
                          borderRadius: BorderRadius.circular(13),
                          child: imgBytes != null
                              ? ConstrainedBox(
                                  constraints: const BoxConstraints(
                                    maxWidth: 210,
                                    maxHeight: 210,
                                  ),
                                  child: Image.memory(
                                    imgBytes,
                                    fit: BoxFit.cover,
                                  ),
                                )
                              : SizedBox(
                                  width: 140,
                                  height: 110,
                                  child: Center(
                                    child: CircularProgressIndicator(
                                      strokeWidth: 2,
                                      color: p.brand,
                                    ),
                                  ),
                                ),
                        ),
                      );
                    } else if (att != null) {
                      final task = s.downloads[att.id];
                      bubble = _HubFileCard(
                        palette: p,
                        isMine: isMine,
                        fileName: att.name,
                        sizeBytes: att.size,
                        isMarkdown: att.isMarkdown,
                        task: task,
                        onAction: () => _handleFileAction(
                          key: att.id,
                          urlPath:
                              '/agent/hub/v2/attachments/${Uri.encodeComponent(att.id)}',
                          fileName: att.name,
                          size: att.size,
                          isMarkdown: att.isMarkdown,
                        ),
                      );
                    } else if (sticker != null) {
                      final def = lookupHubSticker(sticker.id);
                      bubble = def != null
                          ? Padding(
                              padding: const EdgeInsets.symmetric(vertical: 2),
                              child: Image.asset(
                                def.assetPath,
                                width: widget.miniMode ? 84 : 112,
                                height: widget.miniMode ? 84 : 112,
                                fit: BoxFit.contain,
                              ),
                            )
                          : ShadowPaperCard(
                              palette: p,
                              color: isMine ? p.bgUser : p.bgPaper,
                              radius: 16,
                              padding: const EdgeInsets.symmetric(
                                horizontal: 12,
                                vertical: 8,
                              ),
                              child: Text(
                                '[表情] ${sticker.label}',
                                style: TextStyle(color: p.ink2, fontSize: 13),
                              ),
                            );
                    } else if (gameInvite != null) {
                      final isMyActiveHost = s.gameSession.isHostingNetplay &&
                          s.gameSession.netplayRoomId == gameInvite.roomId;
                      bubble = ShadowPaperCard(
                        palette: p,
                        radius: 18,
                        padding: const EdgeInsets.all(13),
                        onTap: () {
                          if (!gameInvite.isDesktopDirect && s.device == null) {
                            ScaffoldMessenger.of(context).showSnackBar(
                              const SnackBar(
                                content: Text('请先登录 122 Hub 服务器再加入 2P 联机'),
                              ),
                            );
                            return;
                          }
                          if (widget.miniMode && widget.onCloseMini != null) {
                            widget.onCloseMini!();
                          }
                          Navigator.of(context).push(
                            MaterialPageRoute<void>(
                              builder: (_) => isMyActiveHost
                                  ? GamePlayerScreen(
                                      state: s,
                                      palette: p,
                                      resumeActive: true,
                                    )
                                  : gameInvite.isDesktopDirect
                                      ? GamePlayerScreen(
                                          state: s,
                                          palette: p,
                                          joinDirectDesktop: (
                                            hostAddr: gameInvite.directAddr!,
                                            pin: gameInvite.directPin ?? '',
                                          ),
                                        )
                                      : GamePlayerScreen(
                                          state: s,
                                          palette: p,
                                          joinInvite: gameInvite,
                                        ),
                            ),
                          );
                        },
                        child: ConstrainedBox(
                          constraints: const BoxConstraints(maxWidth: 236),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Row(
                                children: [
                                  const QaAssetIcon(
                                    'assets/studio/nes.png',
                                    size: 32,
                                  ),
                                  const SizedBox(width: 9),
                                  Expanded(
                                    child: Column(
                                      crossAxisAlignment:
                                          CrossAxisAlignment.start,
                                      children: [
                                        Text(
                                          gameInvite.title,
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                          style: TextStyle(
                                            color: p.ink1,
                                            fontSize: 13.8,
                                            fontWeight: FontWeight.w700,
                                          ),
                                        ),
                                        const SizedBox(height: 2),
                                        Text(
                                          gameInvite.isDesktopDirect
                                              ? '${gameInvite.hostName} · 电脑局域网 2P 房'
                                              : '${gameInvite.hostName} 邀请你 2P 双打联机',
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
                                ],
                              ),
                              const SizedBox(height: 10),
                              Container(
                                width: double.infinity,
                                padding: const EdgeInsets.symmetric(
                                  vertical: 7.5,
                                ),
                                decoration: BoxDecoration(
                                  color: p.brandMist,
                                  borderRadius: BorderRadius.circular(999),
                                ),
                                alignment: Alignment.center,
                                child: Text(
                                  isMyActiveHost
                                      ? '回到我的 1P 房间'
                                      : '点击加入 2P 联机',
                                  style: TextStyle(
                                    color: p.brandDeep,
                                    fontSize: 12.2,
                                    fontWeight: FontWeight.w700,
                                  ),
                                ),
                              ),
                            ],
                          ),
                        ),
                      );
                    } else {
                      bubble = ShadowPaperCard(
                        palette: p,
                        color: isMine ? p.bgUser : p.bgPaper,
                        radius: 16,
                        padding: const EdgeInsets.symmetric(
                          horizontal: 13,
                          vertical: 10,
                        ),
                        child: Text(
                          m.recalledAt != null ? '已撤回一条消息' : m.text,
                          style: TextStyle(
                            color: m.recalledAt != null ? p.ink3 : p.ink1,
                            fontSize: 13.5,
                            height: 1.48,
                          ),
                        ),
                      );
                    }

                    return GestureDetector(
                      onLongPress: () => _showMessageMenu(m, isMine, att),
                      child: Row(
                        mainAxisAlignment: isMine
                            ? MainAxisAlignment.end
                            : MainAxisAlignment.start,
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          if (!isMine) ...[avatar, const SizedBox(width: 8)],
                          Flexible(
                            child: Column(
                              crossAxisAlignment: isMine
                                  ? CrossAxisAlignment.end
                                  : CrossAxisAlignment.start,
                              children: [
                                if (!isMine)
                                  Padding(
                                    padding: const EdgeInsets.only(
                                      left: 2,
                                      bottom: 3,
                                    ),
                                    child: Text(
                                      m.sender,
                                      style: TextStyle(
                                        color: p.ink3,
                                        fontSize: 11,
                                      ),
                                    ),
                                  ),
                                bubble,
                              ],
                            ),
                          ),
                          if (isMine) ...[const SizedBox(width: 8), avatar],
                        ],
                      ),
                    );
                  },
                ),
        ),
        if (s.uploadingFile)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 4),
            child: Row(
              children: [
                SizedBox(
                  width: 13,
                  height: 13,
                  child: CircularProgressIndicator(
                    strokeWidth: 2,
                    color: p.brand,
                  ),
                ),
                const SizedBox(width: 8),
                Text(
                  '正在上传文件到聊天与云盘…',
                  style: TextStyle(color: p.brandDeep, fontSize: 12),
                ),
              ],
            ),
          ),
        // Floating shadow chat input pill with file/image upload & sticker/emoji picker
        Padding(
          padding: EdgeInsets.fromLTRB(
            14,
            4,
            14,
            _pickerOpen ? 6 : 12,
          ),
          child: Container(
            padding: const EdgeInsets.fromLTRB(8, 6, 6, 6),
            decoration: BoxDecoration(
              color: p.bgPaper,
              borderRadius: BorderRadius.circular(999),
              boxShadow: p.floatShadow,
            ),
            child: Row(
              children: [
                InkWell(
                  key: const Key('hub_upload_btn'),
                  onTap: s.uploadingFile ? null : () => _pickAndUploadFile(),
                  borderRadius: BorderRadius.circular(999),
                  child: Container(
                    width: 34,
                    height: 34,
                    decoration: BoxDecoration(
                      color: p.bgTint,
                      shape: BoxShape.circle,
                    ),
                    child: Icon(Icons.add_rounded, size: 20, color: p.ink2),
                  ),
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: TextField(
                    controller: _msgCtrl,
                    onTap: () {
                      if (_pickerOpen) setState(() => _pickerOpen = false);
                    },
                    onSubmitted: (_) => _sendMsg(),
                    style: TextStyle(color: p.ink1, fontSize: 13.5),
                    decoration: InputDecoration(
                      hintText: '输入消息…',
                      hintStyle: TextStyle(color: p.ink3, fontSize: 12.8),
                      border: InputBorder.none,
                      isDense: true,
                      contentPadding: const EdgeInsets.symmetric(vertical: 8),
                    ),
                  ),
                ),
                InkWell(
                  key: const Key('hub_sticker_btn'),
                  onTap: () {
                    FocusScope.of(context).unfocus();
                    setState(() => _pickerOpen = !_pickerOpen);
                  },
                  borderRadius: BorderRadius.circular(999),
                  child: Container(
                    width: 34,
                    height: 34,
                    decoration: BoxDecoration(
                      color: _pickerOpen ? p.brandMist : Colors.transparent,
                      shape: BoxShape.circle,
                    ),
                    child: Icon(
                      Icons.sentiment_satisfied_alt_rounded,
                      size: 21,
                      color: _pickerOpen ? p.brandDeep : p.ink2,
                    ),
                  ),
                ),
                const SizedBox(width: 4),
                Material(
                  color: _sendingMsg ? p.ink4 : p.ctaBg,
                  shape: const CircleBorder(),
                  child: InkWell(
                    onTap: _sendingMsg ? null : _sendMsg,
                    customBorder: const CircleBorder(),
                    child: Padding(
                      padding: const EdgeInsets.all(8.5),
                      child: Icon(
                        Icons.arrow_upward_rounded,
                        size: 16,
                        color: p.ctaInk,
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
        if (_pickerOpen) _buildStickerEmojiPicker(s, p),
      ],
    );
  }

  Widget _buildStickerEmojiPicker(AppState s, PaperPalette p) {
    final stickers =
        _pickerTab == 0 ? kSproutyStickers : kHermitCrabStickers;
    final panelH = widget.miniMode ? 148.0 : 228.0;

    return Container(
      height: panelH,
      margin: const EdgeInsets.fromLTRB(12, 0, 12, 10),
      decoration: BoxDecoration(
        color: p.bgPaper,
        borderRadius: BorderRadius.circular(20),
        boxShadow: p.floatShadow,
      ),
      clipBehavior: Clip.antiAlias,
      child: Column(
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(10, 7, 10, 5),
            child: Row(
              children: [
                _HubSeg(
                  palette: p,
                  label: '小绿团',
                  active: _pickerTab == 0,
                  onTap: () => setState(() => _pickerTab = 0),
                ),
                const SizedBox(width: 4),
                _HubSeg(
                  palette: p,
                  label: '寄居蟹',
                  active: _pickerTab == 1,
                  onTap: () => setState(() => _pickerTab = 1),
                ),
                const SizedBox(width: 4),
                _HubSeg(
                  palette: p,
                  label: 'Emoji',
                  active: _pickerTab == 2,
                  onTap: () => setState(() => _pickerTab = 2),
                ),
                const Spacer(),
                GestureDetector(
                  onTap: () => setState(() => _pickerOpen = false),
                  child: Icon(
                    Icons.keyboard_arrow_down_rounded,
                    size: 20,
                    color: p.ink3,
                  ),
                ),
              ],
            ),
          ),
          Expanded(
            child: _pickerTab == 2
                ? GridView.builder(
                    padding: const EdgeInsets.fromLTRB(10, 2, 10, 10),
                    gridDelegate:
                        const SliverGridDelegateWithFixedCrossAxisCount(
                      crossAxisCount: 8,
                      mainAxisSpacing: 4,
                      crossAxisSpacing: 4,
                    ),
                    itemCount: kHubQuickEmojis.length,
                    itemBuilder: (_, i) {
                      final emo = kHubQuickEmojis[i];
                      return InkWell(
                        borderRadius: BorderRadius.circular(10),
                        onTap: () => _insertEmoji(emo),
                        child: Center(
                          child: Text(
                            emo,
                            style: const TextStyle(fontSize: 21),
                          ),
                        ),
                      );
                    },
                  )
                : GridView.builder(
                    padding: const EdgeInsets.fromLTRB(10, 2, 10, 10),
                    gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
                      crossAxisCount: widget.miniMode ? 5 : 4,
                      mainAxisSpacing: 8,
                      crossAxisSpacing: 8,
                      childAspectRatio: 0.88,
                    ),
                    itemCount: stickers.length,
                    itemBuilder: (_, i) {
                      final st = stickers[i];
                      return InkWell(
                        borderRadius: BorderRadius.circular(14),
                        onTap: () => _sendSticker(st),
                        child: Column(
                          mainAxisAlignment: MainAxisAlignment.center,
                          children: [
                            Expanded(
                              child: Padding(
                                padding: const EdgeInsets.all(2),
                                child: Image.asset(
                                  st.assetPath,
                                  fit: BoxFit.contain,
                                ),
                              ),
                            ),
                            Text(
                              st.label,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                color: p.ink3,
                                fontSize: 10,
                              ),
                            ),
                          ],
                        ),
                      );
                    },
                  ),
          ),
        ],
      ),
    );
  }

  void _insertEmoji(String emo) {
    final text = _msgCtrl.text;
    final sel = _msgCtrl.selection;
    final start = sel.isValid ? sel.start : text.length;
    final end = sel.isValid ? sel.end : text.length;
    final next = text.replaceRange(start, end, emo);
    _msgCtrl.value = TextEditingValue(
      text: next,
      selection: TextSelection.collapsed(offset: start + emo.length),
    );
  }

  Future<void> _sendSticker(HubStickerDef st) async {
    if (_sendingMsg) return;
    setState(() {
      _sendingMsg = true;
      _pickerOpen = false;
    });
    final err = await widget.state.sendHubSticker(id: st.id, label: st.label);
    if (!mounted) return;
    setState(() => _sendingMsg = false);
    if (err != null) {
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(err)));
    } else {
      _scrollChatToBottom();
    }
  }

  Future<void> _sendMsg() async {
    final txt = _msgCtrl.text.trim();
    if (txt.isEmpty || _sendingMsg) return;
    _msgCtrl.clear();
    setState(() => _sendingMsg = true);
    final err = await widget.state.sendHubText(txt);
    if (!mounted) return;
    setState(() => _sendingMsg = false);
    if (err != null) {
      _msgCtrl.text = txt;
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(err)));
    } else {
      _scrollChatToBottom();
    }
  }

  Widget _buildCloudDrive(AppState s, HubRoom? room) {
    final p = s.palette;
    final filtered = s.driveNodes.where((n) {
      if (n.isDir) return _driveFilter == 'all';
      if (_driveFilter == 'md') return n.isMarkdown;
      if (_driveFilter == 'office') {
        return const {'pdf', 'doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx'}
            .contains(n.ext);
      }
      if (_driveFilter == 'downloaded') {
        return s.downloads[n.id]?.phase == HubDownloadPhase.completed;
      }
      return true;
    }).toList();

    return Column(
      children: [
        // Breadcrumbs + Drive quick actions (Upload / New Folder)
        Padding(
          padding: const EdgeInsets.fromLTRB(14, 0, 14, 6),
          child: Row(
            children: [
              Expanded(
                child: SingleChildScrollView(
                  scrollDirection: Axis.horizontal,
                  child: Row(
                    children: [
                      InkWell(
                        onTap: () => s.openDriveFolder(''),
                        borderRadius: BorderRadius.circular(8),
                        child: Padding(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 4,
                            vertical: 4,
                          ),
                          child: Text(
                            '根目录',
                            style: TextStyle(
                              color: s.driveParentId.isEmpty
                                  ? p.brandDeep
                                  : p.ink3,
                              fontSize: 12,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                        ),
                      ),
                      ...s.driveBreadcrumbs.map(
                        (b) => Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(Icons.chevron_right_rounded,
                                size: 15, color: p.ink4),
                            InkWell(
                              onTap: () => s.openDriveFolder(b.id),
                              child: Padding(
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 3,
                                  vertical: 4,
                                ),
                                child: Text(
                                  b.name,
                                  style: TextStyle(
                                    color: p.brandDeep,
                                    fontSize: 12,
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
              ),
              const SizedBox(width: 6),
              InkWell(
                onTap: _promptCreateFolder,
                borderRadius: BorderRadius.circular(999),
                child: Container(
                  padding:
                      const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
                  decoration: BoxDecoration(
                    color: p.bgTint,
                    borderRadius: BorderRadius.circular(999),
                  ),
                  child: Text(
                    '+ 文件夹',
                    style: TextStyle(
                      color: p.ink2,
                      fontSize: 11.5,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 6),
              InkPillButton(
                palette: p,
                label: '上传',
                compact: true,
                onTap: s.uploadingFile ? null : () => _pickAndUploadFile(),
              ),
            ],
          ),
        ),
        SizedBox(
          height: 42,
          child: ListView(
            scrollDirection: Axis.horizontal,
            padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 5),
            children: [
              _FilterChip(
                palette: p,
                label: '全部',
                active: _driveFilter == 'all',
                onTap: () => setState(() => _driveFilter = 'all'),
              ),
              _FilterChip(
                palette: p,
                label: 'Markdown',
                active: _driveFilter == 'md',
                onTap: () => setState(() => _driveFilter = 'md'),
              ),
              _FilterChip(
                palette: p,
                label: 'Office / PDF',
                active: _driveFilter == 'office',
                onTap: () => setState(() => _driveFilter = 'office'),
              ),
              _FilterChip(
                palette: p,
                label: '已下载',
                active: _driveFilter == 'downloaded',
                onTap: () => setState(() => _driveFilter = 'downloaded'),
              ),
            ],
          ),
        ),
        Expanded(
          child: s.driveLoading
              ? Center(child: CircularProgressIndicator(color: p.brand))
              : filtered.isEmpty
                  ? Center(
                      child: Text(
                        s.driveError ?? '当前云盘目录下暂无文件，点右上角「上传」试试',
                        style: TextStyle(color: p.ink3, fontSize: 13),
                      ),
                    )
                  : ListView.separated(
                      padding: const EdgeInsets.fromLTRB(14, 8, 14, 16),
                      itemCount: filtered.length,
                      separatorBuilder: (_, __) => const SizedBox(height: 11),
                      itemBuilder: (_, i) {
                        final node = filtered[i];
                        if (node.isDir) {
                          return ShadowPaperCard(
                            palette: p,
                            radius: 16,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 13,
                              vertical: 12,
                            ),
                            onTap: () => s.openDriveFolder(node.id),
                            child: Row(
                              children: [
                                const QaFileIcon(
                                  'folder',
                                  size: 30,
                                  isDir: true,
                                ),
                                const SizedBox(width: 12),
                                Expanded(
                                  child: Text(
                                    node.name,
                                    style: TextStyle(
                                      color: p.ink1,
                                      fontSize: 13.8,
                                      fontWeight: FontWeight.w600,
                                    ),
                                  ),
                                ),
                                Icon(Icons.chevron_right_rounded,
                                    size: 18, color: p.ink3),
                              ],
                            ),
                          );
                        }
                        final task = s.downloads[node.id];
                        return _HubFileCard(
                          palette: p,
                          isMine: false,
                          fileName: node.name,
                          sizeBytes: node.size,
                          isMarkdown: node.isMarkdown,
                          task: task,
                          onAction: () => _handleFileAction(
                            key: node.id,
                            urlPath:
                                '/agent/hub/v2/drive/files/${Uri.encodeComponent(node.id)}',
                            fileName: node.name,
                            size: node.size,
                            isMarkdown: node.isMarkdown,
                          ),
                        );
                      },
                    ),
        ),
      ],
    );
  }
}

class _HubFileCard extends StatelessWidget {
  final PaperPalette palette;
  final bool isMine;
  final String fileName;
  final int sizeBytes;
  final bool isMarkdown;
  final HubDownloadTask? task;
  final VoidCallback onAction;

  const _HubFileCard({
    required this.palette,
    required this.isMine,
    required this.fileName,
    required this.sizeBytes,
    required this.isMarkdown,
    required this.task,
    required this.onAction,
  });

  bool get _hasStudio25dIcon {
    final i = fileName.lastIndexOf('.');
    final ext = i >= 0 ? fileName.substring(i + 1).toLowerCase() : '';
    return const {
      'pdf', 'ppt', 'pptx', 'doc', 'docx', 'xls', 'xlsx', 'csv',
      'md', 'markdown', 'mdx', 'nes', 'db', 'sqlite', 'sqlite3', 'qdesign',
    }.contains(ext);
  }

  @override
  Widget build(BuildContext context) {
    final p = palette;
    final phase = task?.phase ?? HubDownloadPhase.idle;
    final pct = ((task?.progress ?? 0) * 100).round();

    String actionLabel;
    Color actionBg;
    Color actionFg;
    switch (phase) {
      case HubDownloadPhase.downloading:
        actionLabel = '暂停';
        actionBg = p.coralSoft;
        actionFg = p.coral;
      case HubDownloadPhase.paused:
        actionLabel = '继续 $pct%';
        actionBg = p.brandMist;
        actionFg = p.brandDeep;
      case HubDownloadPhase.completed:
        actionLabel = isMarkdown ? '阅读' : '外部打开';
        actionBg = isMine ? p.bgPaper : p.brandMist;
        actionFg = p.brandDeep;
      case HubDownloadPhase.failed:
        actionLabel = '重试';
        actionBg = p.coralSoft;
        actionFg = p.coral;
      case HubDownloadPhase.idle:
        actionLabel = isMarkdown ? '下载阅读' : '下载';
        actionBg = isMine ? p.bgPaper : p.bgTint;
        actionFg = isMine ? p.brandDeep : p.ink2;
    }

    final showBar = phase == HubDownloadPhase.downloading ||
        phase == HubDownloadPhase.paused;

    return ShadowPaperCard(
      palette: p,
      color: isMine ? p.bgUser : p.bgPaper,
      radius: 16,
      padding: const EdgeInsets.all(12),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              _hasStudio25dIcon
                  ? QaAssetIcon(studioIconForFileName(fileName), size: 36)
                  : QaFileIcon(fileName, size: 32),
              const SizedBox(width: 11),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      fileName,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        color: p.ink1,
                        fontSize: 13.2,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                    const SizedBox(height: 2),
                    Text(
                      '${formatBytes(sizeBytes)}${isMarkdown ? ' · 内置解析' : phase == HubDownloadPhase.completed ? ' · 已下载' : ''}',
                      style: TextStyle(color: p.ink3, fontSize: 11.5),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 8),
              Material(
                color: actionBg,
                borderRadius: BorderRadius.circular(11),
                child: InkWell(
                  onTap: onAction,
                  borderRadius: BorderRadius.circular(11),
                  child: Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 11,
                      vertical: 6.5,
                    ),
                    child: Text(
                      actionLabel,
                      style: TextStyle(
                        color: actionFg,
                        fontSize: 11.5,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                ),
              ),
            ],
          ),
          if (showBar && task != null) ...[
            const SizedBox(height: 9),
            ClipRRect(
              borderRadius: BorderRadius.circular(999),
              child: LinearProgressIndicator(
                value: task!.progress,
                minHeight: 4.5,
                backgroundColor: p.bgPaper,
                color: phase == HubDownloadPhase.paused ? p.ochre : p.brand,
              ),
            ),
            const SizedBox(height: 4),
            Row(
              children: [
                Expanded(
                  child: Text(
                    phase == HubDownloadPhase.paused
                        ? '已暂停 $pct% · ${formatBytes(task!.downloadedBytes)} / ${formatBytes(task!.totalBytes)} · 可续传'
                        : '$pct% · ${formatBytes(task!.downloadedBytes)} / ${formatBytes(task!.totalBytes)}',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      color: phase == HubDownloadPhase.paused
                          ? p.ochre
                          : p.brandDeep,
                      fontSize: 10.8,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                ),
                if (task!.bytesPerSec > 0) ...[
                  const SizedBox(width: 8),
                  Text(
                    '${formatBytes(task!.bytesPerSec)}/s',
                    style: TextStyle(
                      color: p.brandDeep,
                      fontSize: 10.8,
                      fontFamily: 'monospace',
                    ),
                  ),
                ],
              ],
            ),
          ],
          if (phase == HubDownloadPhase.failed && task?.error != null) ...[
            const SizedBox(height: 6),
            Text(
              task!.error!,
              style: TextStyle(color: p.coral, fontSize: 11),
            ),
          ],
        ],
      ),
    );
  }
}

class _HubSeg extends StatelessWidget {
  final PaperPalette palette;
  final String label;
  final bool active;
  final bool badgeDot;
  final VoidCallback onTap;

  const _HubSeg({
    required this.palette,
    required this.label,
    required this.active,
    this.badgeDot = false,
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
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              label,
              style: TextStyle(
                color: active ? palette.ink1 : palette.ink3,
                fontSize: 12.5,
                fontWeight: active ? FontWeight.w600 : FontWeight.w500,
              ),
            ),
            if (badgeDot) ...[
              const SizedBox(width: 4),
              Container(
                width: 6,
                height: 6,
                decoration: BoxDecoration(
                  color: palette.coral,
                  shape: BoxShape.circle,
                ),
              ),
            ],
          ],
        ),
      ),
    );
  }
}

class _FilterChip extends StatelessWidget {
  final PaperPalette palette;
  final String label;
  final bool active;
  final VoidCallback onTap;

  const _FilterChip({
    required this.palette,
    required this.label,
    required this.active,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(right: 8),
      child: Container(
        decoration: BoxDecoration(
          color: active ? palette.ctaBg : palette.bgPaper,
          borderRadius: BorderRadius.circular(999),
          boxShadow: palette.cardShadow,
        ),
        child: Material(
          color: Colors.transparent,
          borderRadius: BorderRadius.circular(999),
          child: InkWell(
            onTap: onTap,
            borderRadius: BorderRadius.circular(999),
            child: Padding(
              padding:
                  const EdgeInsets.symmetric(horizontal: 13, vertical: 5.5),
              child: Text(
                label,
                style: TextStyle(
                  color: active ? palette.ctaInk : palette.ink2,
                  fontSize: 12,
                  fontWeight: active ? FontWeight.w600 : FontWeight.w500,
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
