import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:http/http.dart' as http;
import 'package:http/io_client.dart';
import 'package:path_provider/path_provider.dart';

import '../models/game_models.dart';
import '../models/hub_models.dart';

/// Real QuickAgent Hub v2 HTTP client (mirrors desktop-iced/src/kernel/hub.rs & hub_drive.rs).
/// - Pure-Dart IPv4/local detection (100% Web-safe, no dart:io InternetAddress.tryParse crash).
/// - Native platforms automatically bypass system proxy for LAN / OpenVPN private IPs.
/// - Local Web preview automatically routes through `/_hub_proxy?url=...` to avoid browser CORS errors.
class HubApiClient {
  final Map<String, _DownloadControl> _activeDownloads = {};

  /// When non-null, all Hub HTTP traffic routes through the app-local QuickBox
  /// VLESS+Reality proxy on `127.0.0.1:$quickBoxProxyPort` (never touches system VPN).
  int? quickBoxProxyPort;

  /// Pure-Dart private/local host check (works identically on Web, Android, iOS, Windows).
  static bool isPrivateOrLocalHost(String host) {
    final lower = host.replaceAll('[', '').replaceAll(']', '').toLowerCase();
    if (lower == 'localhost' ||
        lower == '::1' ||
        lower.endsWith('.local') ||
        lower.endsWith('.localhost')) {
      return true;
    }
    final parts = lower.split('.');
    if (parts.length == 4) {
      final octets = <int>[];
      for (final p in parts) {
        final v = int.tryParse(p);
        if (v == null || v < 0 || v > 255) return false;
        octets.add(v);
      }
      final a = octets[0];
      final b = octets[1];
      if (a == 127 || a == 10) return true;
      if (a == 192 && b == 168) return true;
      if (a == 172 && b >= 16 && b <= 31) return true;
      if (a == 169 && b == 254) return true;
      if (a == 100 && b >= 64 && b <= 127) return true;
    }
    return false;
  }

  static String normalizeServer(String raw) {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) {
      throw Exception('请输入服务器地址，例如 http://192.168.99.122:41201');
    }
    final withScheme =
        trimmed.startsWith('http://') || trimmed.startsWith('https://')
            ? trimmed
            : 'http://$trimmed';
    final uri = Uri.tryParse(withScheme);
    if (uri == null || uri.host.isEmpty) {
      throw Exception('服务器地址格式无效');
    }
    return '${uri.scheme}://${uri.authority}';
  }

  Uri _endpointUri(String targetUrl) {
    if (kIsWeb &&
        (Uri.base.host == '127.0.0.1' || Uri.base.host == 'localhost')) {
      final params = <String, String>{'url': targetUrl};
      if (quickBoxProxyPort != null) {
        params['via'] = 'quickbox';
      }
      return Uri(
        scheme: Uri.base.scheme,
        host: Uri.base.host,
        port: Uri.base.hasPort ? Uri.base.port : null,
        path: '/_hub_proxy',
        queryParameters: params,
      );
    }
    return Uri.parse(targetUrl);
  }

  http.Client _buildClient(String server, {Duration? timeout}) {
    if (kIsWeb) return http.Client();
    final uri = Uri.tryParse(server);
    final ioClient = HttpClient();
    if (timeout != null) {
      ioClient.connectionTimeout = timeout;
    }
    final qbPort = quickBoxProxyPort;
    if (qbPort != null && qbPort > 0) {
      ioClient.findProxy = (_) => 'PROXY 127.0.0.1:$qbPort';
    } else if (uri != null && isPrivateOrLocalHost(uri.host)) {
      ioClient.findProxy = (_) => 'DIRECT';
    }
    return IOClient(ioClient);
  }

  Future<void> checkInfo(String server) async {
    final origin = normalizeServer(server);
    final client = _buildClient(origin, timeout: const Duration(seconds: 10));
    try {
      final resp = await client
          .get(_endpointUri('$origin/agent/hub/v2/info'))
          .timeout(const Duration(seconds: 10));
      if (resp.statusCode != 200) {
        final data = _decodeJsonMap(resp);
        throw Exception(
          data['error']?.toString() ?? '无法连接 Hub（HTTP ${resp.statusCode}）',
        );
      }
      final body = jsonDecode(utf8.decode(resp.bodyBytes));
      if (body is! Map || body['version'] != 2) {
        throw Exception('服务器不是 QuickAgent Hub v2');
      }
    } finally {
      client.close();
    }
  }

  Future<HubDevice> login({
    required String server,
    required String name,
    required String password,
  }) async {
    final origin = normalizeServer(server);
    await checkInfo(origin);
    final client = _buildClient(origin, timeout: const Duration(seconds: 12));
    try {
      final resp = await client
          .post(
            _endpointUri('$origin/agent/hub/v2/login'),
            headers: const {'Content-Type': 'application/json'},
            body: jsonEncode({
              'name': name.trim(),
              'password': password,
              'kind': 'desktop',
            }),
          )
          .timeout(const Duration(seconds: 12));
      final data = _decodeJsonMap(resp);
      if (resp.statusCode < 200 || resp.statusCode >= 300) {
        throw Exception(
          data['error']?.toString() ?? '登录失败（HTTP ${resp.statusCode}）',
        );
      }
      final device = HubDevice.fromJson(data, serverOverride: origin);
      if (device.token.isEmpty || device.id.isEmpty) {
        throw Exception('Hub 登录回执无效');
      }
      return device;
    } finally {
      client.close();
    }
  }

  Future<HubSyncPage> sync(
    HubDevice device, {
    int after = 0,
    int eventAfter = 0,
  }) async {
    final client =
        _buildClient(device.server, timeout: const Duration(seconds: 12));
    try {
      final resp = await client
          .post(
            _endpointUri('${device.server}/agent/hub/v2/sync'),
            headers: {
              'Content-Type': 'application/json',
              'Authorization': 'Bearer ${device.token}',
            },
            body: jsonEncode({'after': after, 'event_after': eventAfter}),
          )
          .timeout(const Duration(seconds: 12));
      if (resp.statusCode == 401) {
        throw const HubUnauthorizedException();
      }
      final data = _decodeJsonMap(resp);
      if (resp.statusCode < 200 || resp.statusCode >= 300) {
        throw Exception(
          data['error']?.toString() ?? '同步失败（HTTP ${resp.statusCode}）',
        );
      }
      return HubSyncPage.fromJson(data);
    } finally {
      client.close();
    }
  }

  Future<void> sendMessage(
    HubDevice device, {
    required String roomId,
    required String text,
    String kind = 'text',
  }) async {
    final client =
        _buildClient(device.server, timeout: const Duration(seconds: 12));
    try {
      final clientId = 'm_${DateTime.now().microsecondsSinceEpoch}';
      final resp = await client
          .post(
            _endpointUri('${device.server}/agent/hub/v2/messages'),
            headers: {
              'Content-Type': 'application/json',
              'Authorization': 'Bearer ${device.token}',
            },
            body: jsonEncode({
              'room_id': roomId,
              'client_id': clientId,
              'kind': kind,
              'text': text,
              'agent_id': null,
            }),
          )
          .timeout(const Duration(seconds: 12));
      if (resp.statusCode == 401) {
        throw const HubUnauthorizedException();
      }
      if (resp.statusCode < 200 || resp.statusCode >= 300) {
        final data = _decodeJsonMap(resp);
        throw Exception(
          data['error']?.toString() ?? '发送失败（HTTP ${resp.statusCode}）',
        );
      }
    } finally {
      client.close();
    }
  }

  Future<HubDriveListingResult> listDriveNodes(
    HubDevice device, {
    required String roomId,
    String parentId = '',
    String query = '',
  }) async {
    final client =
        _buildClient(device.server, timeout: const Duration(seconds: 15));
    try {
      final targetUri = Uri.parse(
        '${device.server}/agent/hub/v2/drive/${Uri.encodeComponent(roomId)}/nodes',
      ).replace(queryParameters: {
        'parent_id': parentId,
        'q': query,
        'include_trash': 'false',
      });
      final resp = await client
          .get(
            _endpointUri(targetUri.toString()),
            headers: {'Authorization': 'Bearer ${device.token}'},
          )
          .timeout(const Duration(seconds: 15));
      if (resp.statusCode == 401) {
        throw const HubUnauthorizedException();
      }
      final data = _decodeJsonMap(resp);
      if (resp.statusCode < 200 || resp.statusCode >= 300) {
        throw Exception(data['error']?.toString() ?? '读取云盘失败');
      }
      final crumbs = (data['breadcrumbs'] as List? ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(HubDriveBreadcrumb.fromJson)
          .toList();
      final nodes = (data['nodes'] as List? ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(HubDriveNode.fromJson)
          .toList();
      return HubDriveListingResult(breadcrumbs: crumbs, nodes: nodes);
    } finally {
      client.close();
    }
  }

  Future<void> driveMkdir(
    HubDevice device, {
    required String roomId,
    String parentId = '',
    required String name,
  }) async {
    await _postAuthed(device, 'drive/mkdir', {
      'room_id': roomId,
      'parent_id': parentId,
      'name': name.trim(),
    });
  }

  Future<void> driveSaveAttachment(
    HubDevice device, {
    required String roomId,
    required String attachmentId,
    required String name,
    String parentId = '',
  }) async {
    await _postAuthed(device, 'drive/save-attachment', {
      'room_id': roomId,
      'attachment_id': attachmentId,
      'parent_id': parentId,
      'name': name,
    });
  }

  Future<HubAttachmentMeta> uploadAttachmentBytes(
    HubDevice device, {
    required String roomId,
    required String fileName,
    required Uint8List bytes,
  }) async {
    if (bytes.isEmpty) throw Exception('不能上传空文件');
    final client =
        _buildClient(device.server, timeout: const Duration(seconds: 90));
    try {
      final resp = await client
          .post(
            _endpointUri('${device.server}/agent/hub/v2/attachments/upload'),
            headers: {
              'Authorization': 'Bearer ${device.token}',
              'X-Hub-Room': roomId,
              'X-Hub-Filename': Uri.encodeComponent(fileName),
              'Content-Type': 'application/octet-stream',
            },
            body: bytes,
          )
          .timeout(const Duration(seconds: 90));
      if (resp.statusCode == 401) {
        throw const HubUnauthorizedException();
      }
      final data = _decodeJsonMap(resp);
      if (resp.statusCode < 200 || resp.statusCode >= 300) {
        throw Exception(
          data['error']?.toString() ?? '上传失败（HTTP ${resp.statusCode}）',
        );
      }
      return HubAttachmentMeta.fromJson(data);
    } finally {
      client.close();
    }
  }

  Future<Uint8List> fetchAttachmentBytes(
    HubDevice device, {
    required String attachmentId,
  }) async {
    final client =
        _buildClient(device.server, timeout: const Duration(seconds: 25));
    try {
      final resp = await client
          .get(
            _endpointUri(
              '${device.server}/agent/hub/v2/attachments/${Uri.encodeComponent(attachmentId)}',
            ),
            headers: {'Authorization': 'Bearer ${device.token}'},
          )
          .timeout(const Duration(seconds: 25));
      if (resp.statusCode == 401) {
        throw const HubUnauthorizedException();
      }
      if (resp.statusCode < 200 || resp.statusCode >= 300) {
        throw Exception('图片加载失败（HTTP ${resp.statusCode}）');
      }
      return resp.bodyBytes;
    } finally {
      client.close();
    }
  }

  Future<List<HubDirectoryUser>> searchDirectory(
    HubDevice device, {
    String query = '',
  }) async {
    final data = await _postAuthed(device, 'contacts/directory', {
      'query': query.trim(),
    });
    return (data['users'] as List? ?? const [])
        .whereType<Map<String, dynamic>>()
        .map(HubDirectoryUser.fromJson)
        .toList();
  }

  Future<({String status, String? roomId})> sendFriendRequest(
    HubDevice device, {
    required String targetId,
    String note = '',
  }) async {
    final data = await _postAuthed(device, 'friends/request', {
      'target_id': targetId,
      'note': note.trim(),
    });
    return (
      status: data['status']?.toString() ?? 'pending',
      roomId: data['room_id']?.toString(),
    );
  }

  Future<String> acceptFriendRequest(
    HubDevice device, {
    required String requestId,
  }) async {
    final data = await _postAuthed(device, 'friends/accept', {
      'request_id': requestId,
    });
    return data['room_id']?.toString() ?? '';
  }

  Future<void> declineFriendRequest(
    HubDevice device, {
    required String requestId,
  }) async {
    await _postAuthed(device, 'friends/decline', {'request_id': requestId});
  }

  Future<String> updateAvatar(
    HubDevice device, {
    required String avatarSpec,
  }) async {
    final data = await _postAuthed(device, 'profile/avatar', {
      'avatar': avatarSpec,
    });
    return data['avatar']?.toString() ?? avatarSpec;
  }

  Future<void> recallMessage(
    HubDevice device, {
    required String roomId,
    required int seq,
  }) async {
    await _postAuthed(device, 'messages/recall', {
      'room_id': roomId,
      'seq': seq,
    });
  }

  Future<String> createGroup(
    HubDevice device, {
    String? name,
    List<String> memberIds = const [],
  }) async {
    final data = await _postAuthed(device, 'groups/create', {
      if (name != null && name.trim().isNotEmpty) 'name': name.trim(),
      'member_ids': memberIds,
    });
    return data['room_id']?.toString() ?? '';
  }

  Future<HubGroupDetails> getGroupMembers(
    HubDevice device, {
    required String roomId,
  }) async {
    final client =
        _buildClient(device.server, timeout: const Duration(seconds: 12));
    try {
      final resp = await client
          .get(
            _endpointUri(
              '${device.server}/agent/hub/v2/groups/${Uri.encodeComponent(roomId)}/members',
            ),
            headers: {'Authorization': 'Bearer ${device.token}'},
          )
          .timeout(const Duration(seconds: 12));
      if (resp.statusCode == 401) {
        throw const HubUnauthorizedException();
      }
      final data = _decodeJsonMap(resp);
      if (resp.statusCode < 200 || resp.statusCode >= 300) {
        throw Exception(
          data['error']?.toString() ?? '获取群成员失败（HTTP ${resp.statusCode}）',
        );
      }
      return HubGroupDetails.fromJson(data);
    } finally {
      client.close();
    }
  }

  Future<void> renameGroup(
    HubDevice device, {
    required String roomId,
    required String name,
  }) async {
    await _postAuthed(device, 'groups/rename', {
      'room_id': roomId,
      'name': name.trim(),
    });
  }

  Future<String> refreshGroupCode(
    HubDevice device, {
    required String roomId,
  }) async {
    final data = await _postAuthed(device, 'groups/refresh-code', {
      'room_id': roomId,
    });
    return data['code']?.toString() ?? '';
  }

  Future<void> inviteGroupMember(
    HubDevice device, {
    required String roomId,
    String? accountId,
    String? name,
  }) async {
    await _postAuthed(device, 'groups/invite-member', {
      'room_id': roomId,
      if (accountId != null && accountId.trim().isNotEmpty)
        'account_id': accountId.trim(),
      if (name != null && name.trim().isNotEmpty) 'name': name.trim(),
    });
  }

  Future<void> setGroupAdmin(
    HubDevice device, {
    required String roomId,
    required String targetId,
    required bool isAdmin,
  }) async {
    await _postAuthed(device, 'groups/set-admin', {
      'room_id': roomId,
      'target_id': targetId,
      'is_admin': isAdmin,
    });
  }

  Future<void> transferGroupOwner(
    HubDevice device, {
    required String roomId,
    required String targetId,
  }) async {
    await _postAuthed(device, 'groups/transfer-owner', {
      'room_id': roomId,
      'target_id': targetId,
    });
  }

  Future<void> kickGroupMember(
    HubDevice device, {
    required String roomId,
    required String targetId,
  }) async {
    await _postAuthed(device, 'groups/kick', {
      'room_id': roomId,
      'target_id': targetId,
    });
  }

  Future<void> leaveGroup(
    HubDevice device, {
    required String roomId,
  }) async {
    await _postAuthed(device, 'groups/leave', {'room_id': roomId});
  }

  Future<void> dissolveGroup(
    HubDevice device, {
    required String roomId,
  }) async {
    await _postAuthed(device, 'groups/dissolve', {'room_id': roomId});
  }

  Future<String> joinGroupByCode(
    HubDevice device, {
    required String code,
  }) async {
    final cleaned = code.trim();
    final preview = await _postAuthed(device, 'meetings/preview', {
      'code': cleaned,
    });
    final roomId = preview['room_id']?.toString() ?? '';
    final realCode = preview['code']?.toString() ?? cleaned;
    if (roomId.isEmpty) {
      throw Exception('群号无效或已过期');
    }
    await _postAuthed(device, 'meetings/accept', {
      'room_id': roomId,
      'code': realCode,
    });
    return roomId;
  }

  /// Lists personal online desktop QuickAgent nodes registered under the same Hub account.
  Future<List<Map<String, dynamic>>> listRemoteNodes(HubDevice device) async {
    final client =
        _buildClient(device.server, timeout: const Duration(seconds: 10));
    try {
      final resp = await client
          .get(
            _endpointUri('${device.server}/agent/hub/v2/remote/nodes'),
            headers: {'Authorization': 'Bearer ${device.token}'},
          )
          .timeout(const Duration(seconds: 10));
      if (resp.statusCode == 401) {
        throw const HubUnauthorizedException();
      }
      if (resp.statusCode == 404) {
        // Older Hub server without remote-control-v1 yet
        return const [];
      }
      final data = _decodeJsonMap(resp);
      if (resp.statusCode < 200 || resp.statusCode >= 300) {
        return const [];
      }
      return (data['nodes'] as List? ?? const [])
          .whereType<Map<String, dynamic>>()
          .toList();
    } finally {
      client.close();
    }
  }

  /// Creates an authenticated 2P netplay relay room on the Hub server (`games-netplay-v1`).
  Future<({String roomId, String hostName})> createNetplayRoom(
    HubDevice device, {
    required String system,
    required String title,
  }) async {
    final data = await _postAuthed(device, 'netplay/rooms', {
      'system': system,
      'title': title,
    });
    final roomId = data['room_id']?.toString() ?? '';
    if (roomId.isEmpty) {
      throw Exception('创建联机房间失败：服务器未返回 room_id');
    }
    return (
      roomId: roomId,
      hostName: data['host_name']?.toString() ?? device.name,
    );
  }

  /// Builds the WebSocket URL for a Hub 2P netplay relay room (`role`: `host` or `guest`).
  String buildNetplayWsUrl(
    HubDevice device, {
    required String roomId,
    required String role,
  }) {
    final base = device.server;
    final wsBase = base.startsWith('https://')
        ? base.replaceFirst('https://', 'wss://')
        : base.replaceFirst('http://', 'ws://');
    final rid = Uri.encodeComponent(roomId);
    final tok = Uri.encodeQueryComponent(device.token);
    return '$wsBase/agent/hub/v2/netplay/rooms/$rid/ws?role=$role&token=$tok';
  }

  /// Lists retro game ROMs hosted on the Hub server's cloud library (`games-library-v1`).
  Future<HubGamesCatalog> listGames(HubDevice device) async {
    final client =
        _buildClient(device.server, timeout: const Duration(seconds: 15));
    try {
      final resp = await client
          .get(
            _endpointUri('${device.server}/agent/hub/v2/games'),
            headers: {'Authorization': 'Bearer ${device.token}'},
          )
          .timeout(const Duration(seconds: 15));
      if (resp.statusCode == 401) {
        throw const HubUnauthorizedException();
      }
      if (resp.statusCode == 404) {
        throw Exception('服务器尚未启用云端游戏库（games-library-v1）');
      }
      final data = _decodeJsonMap(resp);
      if (resp.statusCode < 200 || resp.statusCode >= 300) {
        throw Exception(
          data['error']?.toString() ?? '获取云端游戏库失败（HTTP ${resp.statusCode}）',
        );
      }
      final hasBios = data['has_gba_bios'] == true;
      final games = (data['games'] as List? ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(HubGameItem.fromJson)
          .toList();
      return HubGamesCatalog(hasGbaBios: hasBios, games: games);
    } finally {
      client.close();
    }
  }

  /// Fetches the PNG title-screen cover screenshot for a cloud ROM (`games-covers-v1`).
  Future<Uint8List?> fetchGameCover(
    HubDevice device, {
    required String platform,
    required String file,
  }) async {
    final encodedPlat = Uri.encodeComponent(platform);
    final encodedFile = Uri.encodeComponent(file);
    final target =
        '${device.server}/agent/hub/v2/games/$encodedPlat/$encodedFile/cover';
    final client =
        _buildClient(device.server, timeout: const Duration(seconds: 10));
    try {
      final resp = await client
          .get(
            _endpointUri(target),
            headers: {'Authorization': 'Bearer ${device.token}'},
          )
          .timeout(const Duration(seconds: 10));
      if (resp.statusCode == 200 && resp.bodyBytes.isNotEmpty) {
        return resp.bodyBytes;
      }
      return null;
    } catch (_) {
      return null;
    } finally {
      client.close();
    }
  }

  /// Downloads a cloud ROM or BIOS file directly to [destPath] with HTTP Range resume.
  Future<String> downloadGameToFile({
    required HubDevice device,
    required String platform,
    required String file,
    required String destPath,
    int expectedSize = 0,
    void Function(int received, int total, int bytesPerSec)? onProgress,
  }) async {
    if (kIsWeb) {
      throw UnsupportedError('Web 预览不支持下载到本地玩游戏，请在 Android 真机打开');
    }
    final destFile = File(destPath);
    await destFile.parent.create(recursive: true);
    if (await destFile.exists()) {
      final len = await destFile.length();
      if (len > 0 && (expectedSize <= 0 || len == expectedSize)) {
        onProgress?.call(len, len, 0);
        return destPath;
      }
    }

    final partFile = File('$destPath.qapart');
    int existingLen = await partFile.exists() ? await partFile.length() : 0;

    final encodedPlat = Uri.encodeComponent(platform);
    final encodedFile = Uri.encodeComponent(file);
    final url = '${device.server}/agent/hub/v2/games/$encodedPlat/$encodedFile';

    final client =
        _buildClient(device.server, timeout: const Duration(seconds: 20));
    try {
      final req = http.Request('GET', Uri.parse(url));
      req.headers['Authorization'] = 'Bearer ${device.token}';
      if (existingLen > 0) {
        req.headers['Range'] = 'bytes=$existingLen-';
      }

      onProgress?.call(existingLen, expectedSize, 0);
      final resp = await client.send(req);

      if (resp.statusCode == 401) {
        throw const HubUnauthorizedException();
      }
      if (resp.statusCode == 416 && existingLen > 0) {
        await partFile.delete();
        return await downloadGameToFile(
          device: device,
          platform: platform,
          file: file,
          destPath: destPath,
          expectedSize: expectedSize,
          onProgress: onProgress,
        );
      }
      if (resp.statusCode < 200 || resp.statusCode >= 300) {
        throw Exception('下载游戏失败（HTTP ${resp.statusCode}）');
      }

      final resuming = resp.statusCode == 206 && existingLen > 0;
      int totalBytes = expectedSize;
      final contentRange = resp.headers['content-range'];
      if (resuming && contentRange != null && contentRange.contains('/')) {
        final parsed = int.tryParse(contentRange.split('/').last.trim());
        if (parsed != null && parsed > 0) totalBytes = parsed;
      } else if (resp.contentLength != null && resp.contentLength! > 0) {
        totalBytes =
            resuming ? existingLen + resp.contentLength! : resp.contentLength!;
      }

      int downloaded = resuming ? existingLen : 0;
      final sink = partFile.openWrite(
        mode: resuming ? FileMode.append : FileMode.writeOnly,
      );
      final sw = Stopwatch()..start();
      int lastBytes = downloaded;
      int lastMs = 0;

      try {
        await for (final chunk in resp.stream) {
          sink.add(chunk);
          downloaded += chunk.length;
          final nowMs = sw.elapsedMilliseconds;
          if (nowMs - lastMs >= 120 ||
              (totalBytes > 0 && downloaded >= totalBytes)) {
            final dt = (nowMs - lastMs).clamp(1, 60000);
            final bps = ((downloaded - lastBytes) * 1000 / dt).round();
            lastMs = nowMs;
            lastBytes = downloaded;
            onProgress?.call(
              downloaded,
              totalBytes > 0 ? totalBytes : downloaded,
              bps,
            );
          }
        }
        await sink.flush();
        await sink.close();
      } catch (e) {
        await sink.close();
        rethrow;
      }

      if (await destFile.exists()) {
        await destFile.delete();
      }
      await partFile.rename(destPath);
      onProgress?.call(downloaded, downloaded, 0);
      return destPath;
    } finally {
      client.close();
    }
  }

  /// Dispatches a real command to an online desktop QuickAgent via Hub relay.
  Future<Map<String, dynamic>> sendRemoteCommand(
    HubDevice device, {
    required String nodeId,
    required String kind,
    Map<String, dynamic> payload = const {},
    bool waitResult = false,
  }) async {
    final client =
        _buildClient(device.server, timeout: const Duration(seconds: 16));
    try {
      final resp = await client
          .post(
            _endpointUri('${device.server}/agent/hub/v2/remote/command'),
            headers: {
              'Content-Type': 'application/json',
              'Authorization': 'Bearer ${device.token}',
            },
            body: jsonEncode({
              'node_id': nodeId,
              'kind': kind,
              'payload': payload,
              'wait_result': waitResult,
            }),
          )
          .timeout(const Duration(seconds: 16));
      if (resp.statusCode == 401) {
        throw const HubUnauthorizedException();
      }
      final data = _decodeJsonMap(resp);
      if (resp.statusCode < 200 || resp.statusCode >= 300) {
        throw Exception(
          data['error']?.toString() ?? '远程指令发送失败（HTTP ${resp.statusCode}）',
        );
      }
      return data;
    } finally {
      client.close();
    }
  }

  Future<Map<String, dynamic>> _postAuthed(
    HubDevice device,
    String op,
    Map<String, dynamic> body,
  ) async {
    final client =
        _buildClient(device.server, timeout: const Duration(seconds: 12));
    try {
      final resp = await client
          .post(
            _endpointUri('${device.server}/agent/hub/v2/$op'),
            headers: {
              'Content-Type': 'application/json',
              'Authorization': 'Bearer ${device.token}',
            },
            body: jsonEncode(body),
          )
          .timeout(const Duration(seconds: 12));
      if (resp.statusCode == 401) {
        throw const HubUnauthorizedException();
      }
      final data = _decodeJsonMap(resp);
      if (resp.statusCode < 200 || resp.statusCode >= 300) {
        throw Exception(
          data['error']?.toString() ?? '请求失败（HTTP ${resp.statusCode}）',
        );
      }
      return data;
    } finally {
      client.close();
    }
  }

  Future<String> createPrivateRoom(HubDevice device, {String name = '我的私密云盘'}) async {
    final client =
        _buildClient(device.server, timeout: const Duration(seconds: 12));
    try {
      final resp = await client
          .post(
            _endpointUri('${device.server}/agent/hub/v2/drive/private-room'),
            headers: {
              'Content-Type': 'application/json',
              'Authorization': 'Bearer ${device.token}',
            },
            body: jsonEncode({'name': name}),
          )
          .timeout(const Duration(seconds: 12));
      if (resp.statusCode == 401) {
        throw const HubUnauthorizedException();
      }
      final data = _decodeJsonMap(resp);
      if (resp.statusCode < 200 || resp.statusCode >= 300) {
        throw Exception(data['error']?.toString() ?? '创建私密云盘失败');
      }
      return data['room_id']?.toString() ?? '';
    } finally {
      client.close();
    }
  }

  void pauseDownload(String key) {
    final ctrl = _activeDownloads[key];
    if (ctrl != null) {
      ctrl.paused = true;
      ctrl.client?.close();
    }
  }

  /// Real streaming HTTP Range resumable download to app cache dir (or memory on Web preview).
  Future<String?> downloadWithResume({
    required HubDevice device,
    required String key,
    required String urlPath,
    required String fileName,
    required int expectedSize,
    required void Function(HubDownloadTask update) onProgress,
  }) async {
    if (kIsWeb) {
      return _downloadOnWeb(
        device: device,
        key: key,
        urlPath: urlPath,
        fileName: fileName,
        expectedSize: expectedSize,
        onProgress: onProgress,
      );
    }

    final dir = await getApplicationDocumentsDirectory();
    final cacheDir =
        Directory('${dir.path}${Platform.pathSeparator}quickagent_hub_cache');
    await cacheDir.create(recursive: true);

    final safeName = fileName.replaceAll(RegExp(r'[\\/:*?"<>|]'), '_');
    final destPath =
        '${cacheDir.path}${Platform.pathSeparator}${key}_$safeName';
    final destFile = File(destPath);
    if (await destFile.exists()) {
      final len = await destFile.length();
      onProgress(HubDownloadTask(
        key: key,
        name: fileName,
        totalBytes: len,
        downloadedBytes: len,
        phase: HubDownloadPhase.completed,
        localPath: destPath,
      ));
      return destPath;
    }

    final partFile = File('$destPath.qapart');
    int existingLen = await partFile.exists() ? await partFile.length() : 0;

    final ctrl = _DownloadControl();
    _activeDownloads[key]?.paused = true;
    _activeDownloads[key] = ctrl;

    final client = _buildClient(device.server);
    ctrl.client = client;

    try {
      final req = http.Request('GET', Uri.parse('${device.server}$urlPath'));
      req.headers['Authorization'] = 'Bearer ${device.token}';
      if (existingLen > 0) {
        req.headers['Range'] = 'bytes=$existingLen-';
      }

      onProgress(HubDownloadTask(
        key: key,
        name: fileName,
        totalBytes: expectedSize,
        downloadedBytes: existingLen,
        resumed: existingLen > 0,
        phase: HubDownloadPhase.downloading,
      ));

      final resp = await client.send(req);
      if (resp.statusCode == 416 && existingLen > 0) {
        await partFile.delete();
        existingLen = 0;
        return await downloadWithResume(
          device: device,
          key: key,
          urlPath: urlPath,
          fileName: fileName,
          expectedSize: expectedSize,
          onProgress: onProgress,
        );
      }
      if (resp.statusCode < 200 || resp.statusCode >= 300) {
        throw Exception('下载失败（HTTP ${resp.statusCode}）');
      }

      final resuming = resp.statusCode == 206 && existingLen > 0;
      int totalBytes = expectedSize;
      final contentRange = resp.headers['content-range'];
      if (resuming && contentRange != null && contentRange.contains('/')) {
        final parsed = int.tryParse(contentRange.split('/').last.trim());
        if (parsed != null && parsed > 0) totalBytes = parsed;
      } else if (resp.contentLength != null && resp.contentLength! > 0) {
        totalBytes =
            resuming ? existingLen + resp.contentLength! : resp.contentLength!;
      }

      int downloaded = resuming ? existingLen : 0;
      final sink = partFile.openWrite(
        mode: resuming ? FileMode.append : FileMode.writeOnly,
      );

      final sw = Stopwatch()..start();
      int lastBytes = downloaded;
      int lastMs = 0;

      try {
        await for (final chunk in resp.stream) {
          if (ctrl.paused) {
            await sink.flush();
            await sink.close();
            onProgress(HubDownloadTask(
              key: key,
              name: fileName,
              totalBytes: totalBytes,
              downloadedBytes: downloaded,
              resumed: downloaded > 0,
              phase: HubDownloadPhase.paused,
            ));
            return null;
          }
          sink.add(chunk);
          downloaded += chunk.length;
          final nowMs = sw.elapsedMilliseconds;
          if (nowMs - lastMs >= 160 || downloaded >= totalBytes) {
            final dt = (nowMs - lastMs).clamp(1, 60000);
            final bps = ((downloaded - lastBytes) * 1000 / dt).round();
            lastMs = nowMs;
            lastBytes = downloaded;
            onProgress(HubDownloadTask(
              key: key,
              name: fileName,
              totalBytes: totalBytes > 0 ? totalBytes : downloaded,
              downloadedBytes: downloaded,
              bytesPerSec: bps,
              resumed: resuming,
              phase: HubDownloadPhase.downloading,
            ));
          }
        }
        await sink.flush();
        await sink.close();
      } catch (e) {
        await sink.close();
        if (ctrl.paused) {
          onProgress(HubDownloadTask(
            key: key,
            name: fileName,
            totalBytes: totalBytes,
            downloadedBytes: downloaded,
            resumed: downloaded > 0,
            phase: HubDownloadPhase.paused,
          ));
          return null;
        }
        rethrow;
      }

      await partFile.rename(destPath);
      onProgress(HubDownloadTask(
        key: key,
        name: fileName,
        totalBytes: downloaded,
        downloadedBytes: downloaded,
        phase: HubDownloadPhase.completed,
        localPath: destPath,
      ));
      return destPath;
    } catch (e) {
      if (ctrl.paused) return null;
      onProgress(HubDownloadTask(
        key: key,
        name: fileName,
        totalBytes: expectedSize,
        downloadedBytes: existingLen,
        phase: HubDownloadPhase.failed,
        error: e.toString().replaceFirst('Exception: ', ''),
      ));
      return null;
    } finally {
      client.close();
      if (_activeDownloads[key] == ctrl) {
        _activeDownloads.remove(key);
      }
    }
  }

  /// Stores downloaded UTF-8 text on Web preview so `.md` files from real Hub open directly.
  final Map<String, String> webTextCache = {};

  Future<String?> _downloadOnWeb({
    required HubDevice device,
    required String key,
    required String urlPath,
    required String fileName,
    required int expectedSize,
    required void Function(HubDownloadTask update) onProgress,
  }) async {
    final ctrl = _DownloadControl();
    _activeDownloads[key] = ctrl;
    final client = http.Client();
    ctrl.client = client;
    try {
      onProgress(HubDownloadTask(
        key: key,
        name: fileName,
        totalBytes: expectedSize,
        downloadedBytes: 0,
        phase: HubDownloadPhase.downloading,
      ));
      final req = http.Request('GET', _endpointUri('${device.server}$urlPath'));
      req.headers['Authorization'] = 'Bearer ${device.token}';
      final resp = await client.send(req);
      if (resp.statusCode < 200 || resp.statusCode >= 300) {
        throw Exception('下载失败（HTTP ${resp.statusCode}）');
      }
      final total = resp.contentLength ?? expectedSize;
      final bytes = <int>[];
      final sw = Stopwatch()..start();
      int lastBytes = 0;
      int lastMs = 0;
      await for (final chunk in resp.stream) {
        if (ctrl.paused) {
          onProgress(HubDownloadTask(
            key: key,
            name: fileName,
            totalBytes: total > 0 ? total : bytes.length,
            downloadedBytes: bytes.length,
            resumed: bytes.isNotEmpty,
            phase: HubDownloadPhase.paused,
          ));
          return null;
        }
        bytes.addAll(chunk);
        final nowMs = sw.elapsedMilliseconds;
        if (nowMs - lastMs >= 160 || (total > 0 && bytes.length >= total)) {
          final dt = (nowMs - lastMs).clamp(1, 60000);
          final bps = ((bytes.length - lastBytes) * 1000 / dt).round();
          lastMs = nowMs;
          lastBytes = bytes.length;
          onProgress(HubDownloadTask(
            key: key,
            name: fileName,
            totalBytes: total > 0 ? total : bytes.length,
            downloadedBytes: bytes.length,
            bytesPerSec: bps,
            phase: HubDownloadPhase.downloading,
          ));
        }
      }
      if (fileName.toLowerCase().endsWith('.md') ||
          fileName.toLowerCase().endsWith('.markdown') ||
          fileName.toLowerCase().endsWith('.mdx')) {
        webTextCache[key] = utf8.decode(bytes, allowMalformed: true);
      }
      onProgress(HubDownloadTask(
        key: key,
        name: fileName,
        totalBytes: bytes.length,
        downloadedBytes: bytes.length,
        phase: HubDownloadPhase.completed,
        localPath: 'web://$key',
      ));
      return 'web://$key';
    } catch (e) {
      if (ctrl.paused) return null;
      onProgress(HubDownloadTask(
        key: key,
        name: fileName,
        totalBytes: expectedSize,
        phase: HubDownloadPhase.failed,
        error: e.toString().replaceFirst('Exception: ', ''),
      ));
      return null;
    } finally {
      client.close();
      if (_activeDownloads[key] == ctrl) _activeDownloads.remove(key);
    }
  }

  Map<String, dynamic> _decodeJsonMap(http.Response resp) {
    if (resp.bodyBytes.isEmpty) return const {};
    try {
      final decoded = jsonDecode(utf8.decode(resp.bodyBytes));
      if (decoded is Map<String, dynamic>) return decoded;
    } catch (_) {}
    return const {};
  }
}

class _DownloadControl {
  bool paused = false;
  http.Client? client;
}

class HubUnauthorizedException implements Exception {
  const HubUnauthorizedException();
}
