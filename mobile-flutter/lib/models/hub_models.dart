import 'dart:convert';

class HubDevice {
  final String server;
  final String id;
  final String name;
  final String token;

  const HubDevice({
    required this.server,
    required this.id,
    required this.name,
    required this.token,
  });

  factory HubDevice.fromJson(Map<String, dynamic> j, {String? serverOverride}) {
    return HubDevice(
      server: serverOverride ?? (j['server'] as String? ?? ''),
      id: j['id'] as String? ?? '',
      name: j['name'] as String? ?? '',
      token: j['token'] as String? ?? '',
    );
  }

  Map<String, dynamic> toJson() => {
        'server': server,
        'id': id,
        'name': name,
        'token': token,
      };
}

class HubSavedProfile {
  final String label;
  final String server;
  final String name;
  final String password;
  final bool useQuickBox;
  final String vlessUri;

  const HubSavedProfile({
    this.label = '',
    required this.server,
    required this.name,
    this.password = '',
    this.useQuickBox = false,
    this.vlessUri = '',
  });

  String get displayLabel {
    if (label.isNotEmpty) return label;
    final uri = Uri.tryParse(server);
    return uri?.host ?? server;
  }

  factory HubSavedProfile.fromJson(Map<String, dynamic> j) => HubSavedProfile(
        label: j['label'] as String? ?? '',
        server: j['server'] as String? ?? '',
        name: j['name'] as String? ?? '',
        password: j['password'] as String? ?? '',
        useQuickBox: j['use_quickbox'] as bool? ?? false,
        vlessUri: j['vless_uri'] as String? ?? '',
      );

  Map<String, dynamic> toJson() => {
        'label': label,
        'server': server,
        'name': name,
        'password': password,
        'use_quickbox': useQuickBox,
        'vless_uri': vlessUri,
      };
}

class HubShareSummary {
  final String shareId;
  final String roomId;
  final String hostId;
  final String hostName;
  final String title;
  final String workspace;
  final String mode; // observe | control

  const HubShareSummary({
    required this.shareId,
    required this.roomId,
    required this.hostId,
    required this.hostName,
    required this.title,
    this.workspace = '',
    this.mode = 'observe',
  });

  factory HubShareSummary.fromJson(Map<String, dynamic> j) => HubShareSummary(
        shareId: j['share_id'] as String? ?? '',
        roomId: j['room_id'] as String? ?? '',
        hostId: j['host_id'] as String? ?? '',
        hostName: j['host_name'] as String? ?? '',
        title: j['title'] as String? ?? '',
        workspace: j['workspace'] as String? ?? '',
        mode: j['mode'] as String? ?? 'observe',
      );
}

class HubShareBlock {
  final String role;
  final String label;
  final String text;
  final String status;
  final bool streaming;

  const HubShareBlock({
    required this.role,
    this.label = '',
    this.text = '',
    this.status = '',
    this.streaming = false,
  });

  factory HubShareBlock.fromJson(Map<String, dynamic> j) => HubShareBlock(
        role: j['role'] as String? ?? 'assistant',
        label: j['label'] as String? ?? '',
        text: j['text'] as String? ?? '',
        status: j['status'] as String? ?? '',
        streaming: j['streaming'] as bool? ?? false,
      );
}

class HubShareSnapshot {
  final String title;
  final String workspace;
  final String status;
  final String hostDraft;
  final List<HubShareBlock> blocks;

  const HubShareSnapshot({
    this.title = '',
    this.workspace = '',
    this.status = '',
    this.hostDraft = '',
    this.blocks = const [],
  });

  factory HubShareSnapshot.fromJson(Map<String, dynamic> j) => HubShareSnapshot(
        title: j['title'] as String? ?? '',
        workspace: j['workspace'] as String? ?? '',
        status: j['status'] as String? ?? '',
        hostDraft: j['host_draft'] as String? ?? '',
        blocks: (j['blocks'] as List? ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(HubShareBlock.fromJson)
            .toList(),
      );
}

class HubRoom {
  final String id;
  final String name;
  final String kind;
  final bool online;
  final int members;
  final bool host;
  final bool isPrivateDrive;
  final String? peerId;
  final String myRole;
  final String ownerId;
  final String? inviteCode;
  final List<HubShareSummary> shares;

  const HubRoom({
    required this.id,
    required this.name,
    required this.kind,
    this.online = false,
    this.members = 1,
    this.host = false,
    this.isPrivateDrive = false,
    this.peerId,
    this.myRole = 'member',
    this.ownerId = '',
    this.inviteCode,
    this.shares = const [],
  });

  bool get isPersonalDrive =>
      isPrivateDrive ||
      (kind == 'meeting' && members <= 1 && id.startsWith('drv_'));

  bool get isDirect => kind == 'direct' || kind == 'dm';

  bool get isGroupChat => !isPersonalDrive && !isDirect;

  bool get isOwner => myRole == 'owner' || (myRole.isEmpty && host);

  bool get isAdmin => myRole == 'admin';

  bool get canManageGroup => isGroupChat && (isOwner || isAdmin);

  factory HubRoom.fromJson(Map<String, dynamic> j) => HubRoom(
        id: j['id'] as String? ?? '',
        name: j['name'] as String? ?? '',
        kind: j['kind'] as String? ?? 'chat',
        online: j['online'] as bool? ?? false,
        members: (j['members'] as num?)?.toInt() ?? 1,
        host: j['host'] as bool? ?? false,
        isPrivateDrive: j['is_private_drive'] as bool? ?? false,
        peerId: j['peer_id'] as String?,
        myRole: j['my_role'] as String? ??
            ((j['host'] as bool? ?? false) ? 'owner' : 'member'),
        ownerId: j['owner_id'] as String? ?? '',
        inviteCode: j['invite_code'] as String?,
        shares: (j['shares'] as List? ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(HubShareSummary.fromJson)
            .toList(),
      );
}

class HubGroupMember {
  final String id;
  final String name;
  final String avatar;
  final String role; // owner | admin | member
  final bool online;

  const HubGroupMember({
    required this.id,
    required this.name,
    this.avatar = '',
    this.role = 'member',
    this.online = false,
  });

  factory HubGroupMember.fromJson(Map<String, dynamic> j) => HubGroupMember(
        id: j['id'] as String? ?? '',
        name: j['name'] as String? ?? '',
        avatar: j['avatar'] as String? ?? '',
        role: j['role'] as String? ?? 'member',
        online: j['online'] as bool? ?? false,
      );
}

class HubGroupDetails {
  final String roomId;
  final String name;
  final String? project;
  final String ownerId;
  final String myRole;
  final String? code;
  final int expiresAt;
  final List<HubGroupMember> members;

  const HubGroupDetails({
    required this.roomId,
    required this.name,
    this.project,
    required this.ownerId,
    required this.myRole,
    this.code,
    this.expiresAt = 0,
    this.members = const [],
  });

  bool get isOwner => myRole == 'owner';
  bool get isAdmin => myRole == 'admin';
  bool get canManage => isOwner || isAdmin;

  factory HubGroupDetails.fromJson(Map<String, dynamic> j) => HubGroupDetails(
        roomId: j['room_id'] as String? ?? '',
        name: j['name'] as String? ?? '',
        project: j['project'] as String?,
        ownerId: j['owner_id'] as String? ?? '',
        myRole: j['my_role'] as String? ?? 'member',
        code: j['code'] as String?,
        expiresAt: (j['expires_at'] as num?)?.toInt() ?? 0,
        members: (j['members'] as List? ?? const [])
            .whereType<Map<String, dynamic>>()
            .map(HubGroupMember.fromJson)
            .toList(),
      );
}

class HubAttachmentMeta {
  final String id;
  final String name;
  final String mime;
  final int size;
  final bool isImage;

  const HubAttachmentMeta({
    required this.id,
    required this.name,
    this.mime = '',
    required this.size,
    this.isImage = false,
  });

  String get ext {
    final i = name.lastIndexOf('.');
    return i >= 0 ? name.substring(i + 1).toLowerCase() : '';
  }

  bool get isMarkdown => const {'md', 'markdown', 'mdx'}.contains(ext);

  Map<String, dynamic> toJson() => {
        'id': id,
        'name': name,
        'mime': mime,
        'size': size,
        'is_image': isImage,
      };

  factory HubAttachmentMeta.fromJson(Map<String, dynamic> j) => HubAttachmentMeta(
        id: j['id'] as String? ?? '',
        name: j['name'] as String? ?? 'file.bin',
        mime: j['mime'] as String? ?? '',
        size: (j['size'] as num?)?.toInt() ?? 0,
        isImage: j['is_image'] as bool? ?? false,
      );
}

const String kGameInvitePrefix = 'QA_GAME_INVITE::';
const String kDesktopGameInviteMarker = '[QA_GAME_INVITE_V1]';

class HubGameInvite {
  final String roomId;
  final String system;
  final String title;
  final String hostName;
  final String? directAddr;
  final String? directPin;

  const HubGameInvite({
    required this.roomId,
    required this.system,
    required this.title,
    required this.hostName,
    this.directAddr,
    this.directPin,
  });

  bool get isDesktopDirect => directAddr != null && directAddr!.isNotEmpty;

  String encodeMessageText() =>
      '$kGameInvitePrefix${jsonEncode({
        'room_id': roomId,
        'system': system,
        'title': title,
        'host': hostName,
      })}';

  static HubGameInvite? tryParse(String text) {
    final trimmed = text.trim();
    if (trimmed.startsWith(kGameInvitePrefix)) {
      try {
        final raw = trimmed.substring(kGameInvitePrefix.length).trim();
        final decoded = jsonDecode(raw);
        if (decoded is! Map<String, dynamic>) return null;
        final roomId = (decoded['room_id'] ?? '').toString().trim();
        if (roomId.isEmpty) return null;
        return HubGameInvite(
          roomId: roomId,
          system: (decoded['system'] ?? 'nes').toString().toLowerCase(),
          title: (decoded['title'] ?? '复古游戏联机').toString(),
          hostName: (decoded['host'] ?? '房主').toString(),
        );
      } catch (_) {
        return null;
      }
    }
    final markerIdx = trimmed.indexOf(kDesktopGameInviteMarker);
    if (markerIdx >= 0) {
      try {
        final raw =
            trimmed.substring(markerIdx + kDesktopGameInviteMarker.length).trim();
        final decoded = jsonDecode(raw);
        if (decoded is! Map<String, dynamic>) return null;
        final addr = (decoded['addr'] ?? '').toString().trim();
        if (addr.isEmpty) return null;
        return HubGameInvite(
          roomId: addr,
          system: (decoded['system'] ?? 'nes').toString().toLowerCase(),
          title: (decoded['title'] ?? '复古游戏联机').toString(),
          hostName: (decoded['host'] ?? '电脑房主').toString(),
          directAddr: addr,
          directPin: (decoded['pin'] ?? '').toString(),
        );
      } catch (_) {
        return null;
      }
    }
    return null;
  }
}

class HubStickerPayload {
  final String id;
  final String label;
  const HubStickerPayload({required this.id, required this.label});
}

class HubMail {
  final int seq;
  final String from;
  final String roomId;
  final String sender;
  final int createdAt;
  final String kind;
  final String text;
  final int? recalledAt;

  const HubMail({
    required this.seq,
    required this.from,
    required this.roomId,
    required this.sender,
    required this.createdAt,
    required this.kind,
    required this.text,
    this.recalledAt,
  });

  HubGameInvite? get gameInvite =>
      recalledAt != null ? null : HubGameInvite.tryParse(text);

  HubStickerPayload? get stickerPayload {
    if (recalledAt != null || kind != 'sticker') return null;
    try {
      final decoded = jsonDecode(text);
      if (decoded is Map<String, dynamic>) {
        final id = (decoded['id'] ?? '').toString().trim();
        if (id.isNotEmpty) {
          return HubStickerPayload(
            id: id,
            label: (decoded['label'] ?? '表情').toString(),
          );
        }
      }
    } catch (_) {}
    return null;
  }

  HubAttachmentMeta? get attachmentMeta {
    if (kind != 'file' && kind != 'image') return null;
    try {
      final decoded = jsonDecode(text);
      if (decoded is Map<String, dynamic>) {
        return HubAttachmentMeta.fromJson(decoded);
      }
    } catch (_) {}
    return null;
  }

  factory HubMail.fromJson(Map<String, dynamic> j) => HubMail(
        seq: (j['seq'] as num?)?.toInt() ?? 0,
        from: j['from'] as String? ?? '',
        roomId: j['room_id'] as String? ?? '',
        sender: j['sender'] as String? ?? '',
        createdAt: (j['created_at'] as num?)?.toInt() ?? 0,
        kind: j['kind'] as String? ?? 'chat',
        text: j['text'] as String? ?? '',
        recalledAt: (j['recalled_at'] as num?)?.toInt(),
      );
}

class HubDriveNode {
  final String id;
  final String roomId;
  final String parentId;
  final String name;
  final bool isDir;
  final int size;
  final String mime;
  final String uploaderName;
  final int updated;

  const HubDriveNode({
    required this.id,
    required this.roomId,
    this.parentId = '',
    required this.name,
    this.isDir = false,
    this.size = 0,
    this.mime = '',
    this.uploaderName = '',
    this.updated = 0,
  });

  String get ext {
    final i = name.lastIndexOf('.');
    return i >= 0 ? name.substring(i + 1).toLowerCase() : '';
  }

  bool get isMarkdown => const {'md', 'markdown', 'mdx'}.contains(ext);

  factory HubDriveNode.fromJson(Map<String, dynamic> j) => HubDriveNode(
        id: j['id'] as String? ?? '',
        roomId: j['room_id'] as String? ?? '',
        parentId: j['parent_id'] as String? ?? '',
        name: j['name'] as String? ?? '',
        isDir: j['is_dir'] as bool? ?? false,
        size: (j['size'] as num?)?.toInt() ?? 0,
        mime: j['mime'] as String? ?? '',
        uploaderName: j['uploader_name'] as String? ?? '',
        updated: (j['updated'] as num?)?.toInt() ?? 0,
      );
}

enum HubDownloadPhase { idle, downloading, paused, completed, failed }

class HubDownloadTask {
  final String key;
  final String name;
  final int totalBytes;
  final int downloadedBytes;
  final int bytesPerSec;
  final HubDownloadPhase phase;
  final String? localPath;
  final String? error;
  final bool resumed;

  const HubDownloadTask({
    required this.key,
    required this.name,
    this.totalBytes = 0,
    this.downloadedBytes = 0,
    this.bytesPerSec = 0,
    this.phase = HubDownloadPhase.idle,
    this.localPath,
    this.error,
    this.resumed = false,
  });

  double get progress {
    if (phase == HubDownloadPhase.completed) return 1.0;
    if (totalBytes <= 0) return 0.0;
    return (downloadedBytes / totalBytes).clamp(0.0, 1.0);
  }

  HubDownloadTask copyWith({
    int? totalBytes,
    int? downloadedBytes,
    int? bytesPerSec,
    HubDownloadPhase? phase,
    String? localPath,
    String? error,
    bool? resumed,
  }) =>
      HubDownloadTask(
        key: key,
        name: name,
        totalBytes: totalBytes ?? this.totalBytes,
        downloadedBytes: downloadedBytes ?? this.downloadedBytes,
        bytesPerSec: bytesPerSec ?? this.bytesPerSec,
        phase: phase ?? this.phase,
        localPath: localPath ?? this.localPath,
        error: error,
        resumed: resumed ?? this.resumed,
      );
}

class HubDirectoryUser {
  final String id;
  final String name;
  final bool online;
  final String relation; // none | friend | outgoing | incoming
  final String? roomId;
  final String? requestId;

  const HubDirectoryUser({
    required this.id,
    required this.name,
    this.online = false,
    this.relation = 'none',
    this.roomId,
    this.requestId,
  });

  factory HubDirectoryUser.fromJson(Map<String, dynamic> j) => HubDirectoryUser(
        id: j['id'] as String? ?? '',
        name: j['name'] as String? ?? '',
        online: j['online'] as bool? ?? false,
        relation: j['relation'] as String? ?? 'none',
        roomId: j['room_id'] as String?,
        requestId: j['request_id'] as String?,
      );
}

class HubFriendRequest {
  final String id;
  final String peerId;
  final String peerName;
  final String note;
  final bool online;

  const HubFriendRequest({
    required this.id,
    required this.peerId,
    required this.peerName,
    this.note = '',
    this.online = false,
  });

  factory HubFriendRequest.fromJson(Map<String, dynamic> j) => HubFriendRequest(
        id: j['id'] as String? ?? '',
        peerId: j['peer_id'] as String? ?? '',
        peerName: j['peer_name'] as String? ?? '',
        note: j['note'] as String? ?? '',
        online: j['online'] as bool? ?? false,
      );
}

class HubDriveBreadcrumb {
  final String id;
  final String name;

  const HubDriveBreadcrumb({required this.id, required this.name});

  factory HubDriveBreadcrumb.fromJson(Map<String, dynamic> j) =>
      HubDriveBreadcrumb(
        id: j['id'] as String? ?? '',
        name: j['name'] as String? ?? '',
      );
}

class HubDriveListingResult {
  final List<HubDriveBreadcrumb> breadcrumbs;
  final List<HubDriveNode> nodes;

  const HubDriveListingResult({
    this.breadcrumbs = const [],
    this.nodes = const [],
  });
}

class HubSyncPage {
  final List<HubRoom> rooms;
  final List<HubMail> messages;
  final int cursor;
  final bool more;
  final int eventCursor;
  final String meAvatar;
  final Map<String, String> avatars;
  final List<HubDirectoryUser> onlineUsers;
  final List<HubFriendRequest> friendRequests;
  final List<HubFriendRequest> outgoingRequests;

  const HubSyncPage({
    required this.rooms,
    required this.messages,
    required this.cursor,
    required this.more,
    required this.eventCursor,
    this.meAvatar = '',
    this.avatars = const {},
    this.onlineUsers = const [],
    this.friendRequests = const [],
    this.outgoingRequests = const [],
  });

  int get onlineUserCount => onlineUsers.length;

  factory HubSyncPage.fromJson(Map<String, dynamic> j) {
    final rawAvatars = j['avatars'];
    final avatarMap = <String, String>{};
    if (rawAvatars is Map) {
      for (final e in rawAvatars.entries) {
        if (e.key is String && e.value is String) {
          avatarMap[e.key as String] = e.value as String;
        }
      }
    }
    return HubSyncPage(
      rooms: (j['rooms'] as List? ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(HubRoom.fromJson)
          .toList(),
      messages: (j['messages'] as List? ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(HubMail.fromJson)
          .toList(),
      cursor: (j['cursor'] as num?)?.toInt() ?? 0,
      more: j['more'] as bool? ?? false,
      eventCursor: (j['event_cursor'] as num?)?.toInt() ?? 0,
      meAvatar: j['me_avatar'] as String? ?? '',
      avatars: avatarMap,
      onlineUsers: (j['online_users'] as List? ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(HubDirectoryUser.fromJson)
          .toList(),
      friendRequests: (j['friend_requests'] as List? ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(HubFriendRequest.fromJson)
          .toList(),
      outgoingRequests: (j['outgoing_requests'] as List? ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(HubFriendRequest.fromJson)
          .toList(),
    );
  }
}

String formatBytes(int bytes) {
  if (bytes < 1024) return '$bytes B';
  if (bytes < 1024 * 1024) return '${(bytes / 1024).toStringAsFixed(1)} KB';
  if (bytes < 1024 * 1024 * 1024) {
    return '${(bytes / (1024 * 1024)).toStringAsFixed(1)} MB';
  }
  return '${(bytes / (1024 * 1024 * 1024)).toStringAsFixed(2)} GB';
}
