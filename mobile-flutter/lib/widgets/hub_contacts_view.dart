import 'package:flutter/material.dart';

import '../models/hub_models.dart';
import '../state/app_state.dart';
import '../theme/paper_tone.dart';
import 'common_widgets.dart';

/// Contacts & Colleague Discovery view inside the 聊天 tab:
/// - Search users on the same Hub server
/// - Accept / Decline incoming friend requests
/// - Send friend requests or jump straight into DM rooms
class HubContactsView extends StatefulWidget {
  final AppState state;
  final VoidCallback onOpenRoomChat;

  const HubContactsView({
    super.key,
    required this.state,
    required this.onOpenRoomChat,
  });

  @override
  State<HubContactsView> createState() => _HubContactsViewState();
}

class _HubContactsViewState extends State<HubContactsView> {
  final TextEditingController _searchCtrl = TextEditingController();

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      widget.state.searchContacts('');
    });
  }

  @override
  void dispose() {
    _searchCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final s = widget.state;
    final p = s.palette;
    final list = _searchCtrl.text.trim().isNotEmpty
        ? s.directoryResults
        : (s.directoryResults.isNotEmpty ? s.directoryResults : s.onlineUsers);

    return ListView(
      padding: const EdgeInsets.fromLTRB(14, 6, 14, 20),
      children: [
        // Search colleague bar
        ShadowPaperCard(
          palette: p,
          radius: 16,
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 3),
          child: Row(
            children: [
              Icon(Icons.search_rounded, size: 18, color: p.ink3),
              const SizedBox(width: 8),
              Expanded(
                child: TextField(
                  controller: _searchCtrl,
                  textInputAction: TextInputAction.search,
                  onSubmitted: (q) => s.searchContacts(q),
                  style: TextStyle(color: p.ink1, fontSize: 13.5),
                  decoration: InputDecoration(
                    hintText: '搜索同服同事用户名…',
                    hintStyle: TextStyle(color: p.ink3, fontSize: 13),
                    border: InputBorder.none,
                    isDense: true,
                    contentPadding: const EdgeInsets.symmetric(vertical: 10),
                  ),
                ),
              ),
              InkPillButton(
                palette: p,
                label: '搜索',
                compact: true,
                onTap: () => s.searchContacts(_searchCtrl.text),
              ),
            ],
          ),
        ),

        // Incoming Friend Requests
        if (s.friendRequests.isNotEmpty) ...[
          const SizedBox(height: 16),
          Padding(
            padding: const EdgeInsets.only(left: 4, bottom: 8),
            child: Text(
              '收到的好友申请 (${s.friendRequests.length})',
              style: TextStyle(
                color: p.ink3,
                fontSize: 12,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
          ...s.friendRequests.map(
            (req) => Padding(
              padding: const EdgeInsets.only(bottom: 10),
              child: ShadowPaperCard(
                palette: p,
                radius: 16,
                padding: const EdgeInsets.all(12),
                child: Row(
                  children: [
                    QaAvatar(
                      avatarKey: s.userAvatars[req.peerId],
                      name: req.peerName,
                      size: 38,
                    ),
                    const SizedBox(width: 11),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            req.peerName,
                            style: TextStyle(
                              color: p.ink1,
                              fontSize: 14,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                          if (req.note.isNotEmpty)
                            Text(
                              req.note,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(color: p.ink3, fontSize: 12),
                            ),
                        ],
                      ),
                    ),
                    const SizedBox(width: 8),
                    InkWell(
                      onTap: () async {
                        final msg = await s.declineFriendRequest(req.id);
                        if (context.mounted) {
                          ScaffoldMessenger.of(context)
                              .showSnackBar(SnackBar(content: Text(msg)));
                        }
                      },
                      borderRadius: BorderRadius.circular(10),
                      child: Container(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 10,
                          vertical: 6,
                        ),
                        decoration: BoxDecoration(
                          color: p.bgTint,
                          borderRadius: BorderRadius.circular(10),
                        ),
                        child: Text(
                          '忽略',
                          style: TextStyle(color: p.ink2, fontSize: 12),
                        ),
                      ),
                    ),
                    const SizedBox(width: 6),
                    InkPillButton(
                      palette: p,
                      label: '同意',
                      compact: true,
                      onTap: () async {
                        final msg = await s.acceptFriendRequest(req.id);
                        if (context.mounted) {
                          ScaffoldMessenger.of(context)
                              .showSnackBar(SnackBar(content: Text(msg)));
                          widget.onOpenRoomChat();
                        }
                      },
                    ),
                  ],
                ),
              ),
            ),
          ),
        ],

        const SizedBox(height: 16),
        Padding(
          padding: const EdgeInsets.only(left: 4, bottom: 8),
          child: Row(
            children: [
              Text(
                _searchCtrl.text.trim().isNotEmpty
                    ? '搜索结果 (${list.length})'
                    : '同服同事 (${list.length})',
                style: TextStyle(
                  color: p.ink3,
                  fontSize: 12,
                  fontWeight: FontWeight.w600,
                ),
              ),
              const Spacer(),
              if (s.directoryLoading)
                SizedBox(
                  width: 14,
                  height: 14,
                  child: CircularProgressIndicator(
                    strokeWidth: 2,
                    color: p.brand,
                  ),
                ),
            ],
          ),
        ),

        if (list.isEmpty)
          ShadowPaperCard(
            palette: p,
            radius: 16,
            padding: const EdgeInsets.symmetric(vertical: 28, horizontal: 16),
            child: Center(
              child: Text(
                '暂无匹配的同服用户，试试输入同事用户名搜索',
                style: TextStyle(color: p.ink3, fontSize: 12.8),
              ),
            ),
          )
        else
          ...list.map(
            (u) => Padding(
              padding: const EdgeInsets.only(bottom: 10),
              child: _DirectoryUserCard(
                palette: p,
                user: u,
                avatarKey: s.userAvatars[u.id],
                onTapAction: () async {
                  if (u.relation == 'friend' &&
                      u.roomId != null &&
                      u.roomId!.isNotEmpty) {
                    s.selectRoom(u.roomId!);
                    widget.onOpenRoomChat();
                    return;
                  }
                  if (u.relation == 'incoming' && u.requestId != null) {
                    final msg = await s.acceptFriendRequest(u.requestId!);
                    if (context.mounted) {
                      ScaffoldMessenger.of(context)
                          .showSnackBar(SnackBar(content: Text(msg)));
                      widget.onOpenRoomChat();
                    }
                    return;
                  }
                  final msg = await s.sendFriendRequest(u.id);
                  if (context.mounted) {
                    ScaffoldMessenger.of(context)
                        .showSnackBar(SnackBar(content: Text(msg)));
                  }
                },
              ),
            ),
          ),
      ],
    );
  }
}

class _DirectoryUserCard extends StatelessWidget {
  final PaperPalette palette;
  final HubDirectoryUser user;
  final String? avatarKey;
  final VoidCallback onTapAction;

  const _DirectoryUserCard({
    required this.palette,
    required this.user,
    required this.avatarKey,
    required this.onTapAction,
  });

  @override
  Widget build(BuildContext context) {
    final p = palette;
    final (label, bg, fg, enabled) = switch (user.relation) {
      'friend' => ('发消息', p.brandMist, p.brandDeep, true),
      'outgoing' => ('待确认', p.bgTint, p.ink3, false),
      'incoming' => ('同意', p.ctaBg, p.ctaInk, true),
      _ => ('加好友', p.bgTint, p.ink1, true),
    };

    return ShadowPaperCard(
      palette: p,
      radius: 16,
      padding: const EdgeInsets.symmetric(horizontal: 13, vertical: 11),
      child: Row(
        children: [
          Stack(
            clipBehavior: Clip.none,
            children: [
              QaAvatar(avatarKey: avatarKey, name: user.name, size: 40),
              Positioned(
                right: 0,
                bottom: 0,
                child: Container(
                  width: 10,
                  height: 10,
                  decoration: BoxDecoration(
                    color: user.online ? p.brand : p.ink4,
                    shape: BoxShape.circle,
                    border: Border.all(color: p.bgPaper, width: 1.5),
                  ),
                ),
              ),
            ],
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  user.name,
                  style: TextStyle(
                    color: p.ink1,
                    fontSize: 14,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                const SizedBox(height: 2),
                Text(
                  user.online ? '当前在线' : '离线',
                  style: TextStyle(
                    color: user.online ? p.brandDeep : p.ink3,
                    fontSize: 11.5,
                  ),
                ),
              ],
            ),
          ),
          Material(
            color: bg,
            borderRadius: BorderRadius.circular(999),
            child: InkWell(
              onTap: enabled ? onTapAction : null,
              borderRadius: BorderRadius.circular(999),
              child: Padding(
                padding:
                    const EdgeInsets.symmetric(horizontal: 13, vertical: 7),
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
        ],
      ),
    );
  }
}
