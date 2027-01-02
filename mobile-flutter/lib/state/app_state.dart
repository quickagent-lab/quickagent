import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../models/ai_models.dart';
import '../models/hub_models.dart';
import '../services/active_game_session.dart';
import '../services/hub_client.dart';
import '../services/hub_share_service.dart';
import '../services/quickbox_service.dart';
import '../services/storage_service.dart';
import '../theme/paper_tone.dart';

class AppState extends ChangeNotifier {
  final StorageService _storage = StorageService();
  final HubApiClient hubApi = HubApiClient();
  final QuickBoxService quickBox = QuickBoxService();
  final ActiveGameSession gameSession = ActiveGameSession();
  late final HubShareGuestClient shareClient;

  // QuickBox built-in encrypted VLESS+Reality tunnel (app-local proxy, no system VPN conflict)
  bool quickBoxEnabled = false;
  String quickBoxUri = '';
  bool quickBoxBusy = false;
  QuickBoxSnapshot get quickBoxState => quickBox.snapshot;
  VlessEndpoint? get parsedQuickBox => VlessEndpoint.tryParse(quickBoxUri);

  bool initialized = false;
  PaperTone tone = PaperTone.pureWhite;
  PaperPalette get palette => tone.palette;

  // Navigation
  int bottomTabIndex = 0; // 0 = AI 工作, 1 = Hub, 2 = 我的

  // Auth & multi-server profiles
  bool rememberLogin = true;
  List<HubSavedProfile> savedProfiles = [];
  HubDevice? device;
  bool demoMode = false;
  bool loginBusy = false;
  String? loginError;

  // Hub Chat + Room Drive
  bool hubSyncing = false;
  String hubStatus = '未连接';
  int _syncCursor = 0;
  int _eventCursor = 0;
  int _lastReadHubSeq = 0;
  bool _hubInitialSynced = false;
  int unreadHubMessages = 0;
  int get unreadChatBadgeCount => unreadHubMessages + friendRequests.length;
  Timer? _syncTimer;
  String meAvatar = '';
  Map<String, String> userAvatars = {};
  List<HubRoom> rooms = [];
  String? activeRoomId;
  final Map<String, List<HubMail>> _messagesByRoom = {};
  List<HubDirectoryUser> onlineUsers = [];
  List<HubDirectoryUser> directoryResults = [];
  bool directoryLoading = false;
  List<HubFriendRequest> friendRequests = [];
  List<HubDriveBreadcrumb> driveBreadcrumbs = [];
  String driveParentId = '';
  List<HubDriveNode> driveNodes = [];
  bool driveLoading = false;
  String? driveError;
  bool uploadingFile = false;
  final Map<String, HubDownloadTask> downloads = {};
  final Map<String, Uint8List> imageBytesCache = {};
  final Set<String> _imageFetching = {};
  final Map<String, String> demoMarkdownBodies = {};

  // AI Work (Cloud + Remote PC) with Drawer session history
  AiWorkMode aiMode = AiWorkMode.cloud;
  AiPermissionMode permissionMode = AiPermissionMode.ask;
  String selectedModel = 'gpt-6.3-astra';
  String? composerDraftSeed;
  List<String> availableModels = [
    'gpt-6.3-astra',
    'claude-sonnet-4.6',
    'gemini-3.1-pro',
    'deepseek-r1',
  ];
  final Map<String, String> _remoteModelProvider = {};

  List<RemoteDesktopNode> cloudNodes = const [];
  int activeCloudIdx = 0;
  bool cloudControlLive = false;
  bool cloudSwitching = false;
  List<TaskPlanStep> cloudPlanSteps = [];
  List<CloudWorkspaceInfo> cloudWorkspaces = [];
  String? _pendingCloudSwitchTaskId;
  DateTime? _pendingCloudSwitchUntil;
  DateTime? _pendingCloudSendUntil;
  String _pendingCloudSendBaseline = '';
  String _lastCloudStreamSig = '';
  String _lastCloudFingerprint = '';
  final Map<String, List<AiTurnMessage>> _cachedCloudMsgs = {};
  final Map<String, List<TaskPlanStep>> _cachedCloudPlans = {};
  final Map<String, String> _cloudModelProvider = {};

  List<RemoteDesktopNode> desktopNodes = const [
    RemoteDesktopNode(
      id: 'pc-win11',
      name: 'Win11 台式机',
      workspace: 'codex-workspace-mcp',
      online: true,
      latencyMs: 14,
    ),
    RemoteDesktopNode(
      id: 'pc-mac',
      name: 'MacBook Pro',
      workspace: 'ai-ppt-server',
      online: false,
      latencyMs: 0,
    ),
  ];
  int activeDesktopIdx = 0;
  bool remoteControlLive = false;
  bool remoteSwitching = false;
  bool remoteDiffLoading = false;
  bool remoteFilesLoading = false;
  String? remoteRpcError;
  List<String> remoteFilePaths = [];
  List<TaskPlanStep> remotePlanSteps = [];
  String? _pendingSwitchTaskId;
  DateTime? _pendingSwitchUntil;
  DateTime? _pendingRemoteSendUntil;
  String _pendingRemoteSendBaseline = '';
  String _lastRemoteStreamSig = '';
  String _lastRemoteFingerprint = '';
  final Map<String, List<AiTurnMessage>> _cachedRemoteMsgs = {};
  final Map<String, List<TaskPlanStep>> _cachedRemotePlans = {};
  HubShareSnapshot? liveShareSnapshot;
  String? liveShareStatus;
  bool liveShareCanControl = false;

  final List<AiChatSession> aiSessions = [];
  late String activeCloudSessionId;
  late String activeRemoteSessionId;

  final List<EditedFileChange> remoteEditedFiles = [];
  final List<RemoteWorkspaceFile> remoteWorkspaceFiles = [];

  AppState() {
    shareClient = HubShareGuestClient(
      onSnapshot: (snap) {
        liveShareSnapshot = snap;
        notifyListeners();
      },
      onStatus: (status, canControl) {
        liveShareStatus = status;
        liveShareCanControl = canControl;
        notifyListeners();
      },
      onClosed: (reason) {
        liveShareStatus = reason;
        liveShareCanControl = false;
        notifyListeners();
      },
    );
    _seedInitialAiContent();
  }

  bool get isLoggedIn => device != null || demoMode;

  bool get hasOnlineCloud => cloudNodes.any((n) => n.online);

  bool get hasOnlineDesktop => desktopNodes.any((n) => n.online);

  RemoteDesktopNode get activeCloudNode => cloudNodes.isEmpty
      ? const RemoteDesktopNode(
          id: 'cloud_none',
          nodeKind: 'cloud',
          name: '云端服务器未在线',
          workspace: 'default',
          workspaceRoot: '/yunpan/workspace',
          online: false,
          latencyMs: 0,
        )
      : cloudNodes[activeCloudIdx.clamp(0, cloudNodes.length - 1)];

  RemoteDesktopNode get activeDesktop => desktopNodes.isEmpty
      ? const RemoteDesktopNode(
          id: 'none',
          name: '暂无在线电脑',
          workspace: '等待桌面端上线',
          online: false,
          latencyMs: 0,
        )
      : desktopNodes[activeDesktopIdx.clamp(0, desktopNodes.length - 1)];

  RemoteDesktopNode get activeModeNode =>
      aiMode == AiWorkMode.cloud ? activeCloudNode : activeDesktop;

  bool get activeModeLive =>
      aiMode == AiWorkMode.cloud ? cloudControlLive : remoteControlLive;

  bool get activeModeOnline =>
      aiMode == AiWorkMode.cloud ? hasOnlineCloud : hasOnlineDesktop;

  List<TaskPlanStep> get activePlanSteps =>
      aiMode == AiWorkMode.cloud ? cloudPlanSteps : remotePlanSteps;

  bool get activeModeSwitching =>
      aiMode == AiWorkMode.cloud ? cloudSwitching : remoteSwitching;

  HubRoom? get activeRoom {
    if (rooms.isEmpty) return null;
    for (final r in rooms) {
      if (r.id == activeRoomId) return r;
    }
    return rooms.first;
  }

  List<HubMail> messagesForRoom(String roomId) =>
      _messagesByRoom[roomId] ?? const [];

  String get activeSessionId =>
      aiMode == AiWorkMode.cloud ? activeCloudSessionId : activeRemoteSessionId;

  AiChatSession get activeAiSession {
    final targetId = activeSessionId;
    for (final s in aiSessions) {
      if (s.id == targetId && s.mode == aiMode) return s;
    }
    if (aiMode == AiWorkMode.remotePc) {
      return AiChatSession(
        id: 'remote_empty',
        title: '远程电脑',
        workspace: activeDesktop.workspace,
        model: selectedModel,
        timeLabel: '',
        mode: AiWorkMode.remotePc,
        messages: const [],
      );
    }
    return AiChatSession(
      id: 'cloud_empty',
      title: '云端对话',
      workspace: activeCloudNode.workspace,
      model: selectedModel,
      timeLabel: '',
      mode: AiWorkMode.cloud,
      messages: const [],
    );
  }

  List<AiTurnMessage> get activeAiMessages => activeAiSession.messages;

  List<AiChatSession> sessionsForMode(AiWorkMode mode) =>
      aiSessions.where((s) => s.mode == mode).toList();

  List<HubShareSummary> get activeHubShares =>
      rooms.expand((r) => r.shares).toList();

  Future<void> init() async {
    tone = await _storage.loadTone();
    rememberLogin = await _storage.loadRememberLogin();
    savedProfiles = await _storage.loadProfiles();
    quickBoxEnabled = await _storage.loadQuickBoxEnabled();
    quickBoxUri = await _storage.loadQuickBoxUri();
    device = await _storage.loadActiveDevice();
    if (device != null) {
      _clearDemoRemoteData();
    }
    initialized = true;
    notifyListeners();
    if (device != null) {
      if (quickBoxEnabled && quickBoxUri.isNotEmpty) {
        await connectQuickBox();
      }
      startHubSync();
    }
  }

  void _clearDemoRemoteData() {
    cloudNodes = [];
    activeCloudIdx = 0;
    cloudControlLive = false;
    cloudSwitching = false;
    cloudPlanSteps = [];
    cloudWorkspaces = [];
    _pendingCloudSwitchTaskId = null;
    _pendingCloudSwitchUntil = null;
    _lastCloudFingerprint = '';
    _cachedCloudMsgs.clear();
    _cachedCloudPlans.clear();

    desktopNodes = [];
    activeDesktopIdx = 0;
    remoteControlLive = false;
    remoteSwitching = false;
    _pendingSwitchTaskId = null;
    _pendingSwitchUntil = null;
    _lastRemoteFingerprint = '';
    _cachedRemoteMsgs.clear();
    _cachedRemotePlans.clear();
    remotePlanSteps = [];
    remoteEditedFiles.clear();
    remoteWorkspaceFiles.clear();
    remoteFilePaths = [];
    aiSessions.removeWhere(
      (s) => s.mode == AiWorkMode.remotePc || s.id == 'cloud_1' || s.id == 'cloud_2',
    );
    activeRemoteSessionId = '';
    if (activeCloudSessionId == 'cloud_1' || activeCloudSessionId == 'cloud_2') {
      activeCloudSessionId = '';
    }
  }

  Future<void> setQuickBoxEnabled(bool value) async {
    quickBoxEnabled = value;
    await _storage.saveQuickBoxEnabled(value);
    if (!value) {
      await disconnectQuickBox();
    } else {
      notifyListeners();
    }
  }

  Future<void> setQuickBoxUri(String uri) async {
    quickBoxUri = uri.trim();
    await _storage.saveQuickBoxUri(quickBoxUri);
    notifyListeners();
  }

  Future<bool> connectQuickBox({String? overrideUri}) async {
    final target = (overrideUri ?? quickBoxUri).trim();
    if (target.isEmpty) {
      quickBox.snapshot = const QuickBoxSnapshot(
        status: QuickBoxStatus.error,
        message: '请先粘贴 QuickBox 的 vless:// 链接',
      );
      notifyListeners();
      return false;
    }
    quickBoxUri = target;
    quickBoxEnabled = true;
    quickBoxBusy = true;
    await _storage.saveQuickBoxUri(target);
    await _storage.saveQuickBoxEnabled(true);
    notifyListeners();

    final snap = await quickBox.connect(target);
    quickBoxBusy = false;
    hubApi.quickBoxProxyPort = snap.isConnected ? snap.localProxyPort : null;
    notifyListeners();
    return snap.isConnected;
  }

  Future<void> disconnectQuickBox() async {
    await quickBox.disconnect();
    hubApi.quickBoxProxyPort = null;
    notifyListeners();
  }

  Future<void> setTone(PaperTone next) async {
    tone = next;
    notifyListeners();
    await _storage.saveTone(next);
  }

  Future<void> setRememberLogin(bool value) async {
    rememberLogin = value;
    notifyListeners();
    await _storage.saveRememberLogin(value);
  }

  void setBottomTab(int idx) {
    bottomTabIndex = idx;
    if (idx == 1) {
      markHubRead();
    }
    notifyListeners();
  }

  void markHubRead() {
    unreadHubMessages = 0;
    if (_syncCursor > _lastReadHubSeq) {
      _lastReadHubSeq = _syncCursor;
    }
    notifyListeners();
  }

  void setAiMode(AiWorkMode mode) {
    aiMode = mode;
    notifyListeners();
  }

  void setPermissionMode(AiPermissionMode mode) {
    permissionMode = mode;
    if (activeModeLive && device != null) {
      final wire = switch (mode) {
        AiPermissionMode.ask => 'ask',
        AiPermissionMode.workspace => 'auto_project',
        AiPermissionMode.full => 'full_auto',
      };
      hubApi.sendRemoteCommand(
        device!,
        nodeId: activeModeNode.id,
        kind: 'set_permission',
        payload: {'mode': wire},
      );
    }
    notifyListeners();
  }

  void setSelectedModel(String model) {
    selectedModel = model;
    if (activeModeLive && device != null) {
      final prov = aiMode == AiWorkMode.cloud
          ? (_cloudModelProvider[model] ?? _remoteModelProvider[model] ?? '')
          : (_remoteModelProvider[model] ?? _cloudModelProvider[model] ?? '');
      hubApi.sendRemoteCommand(
        device!,
        nodeId: activeModeNode.id,
        kind: 'set_model',
        payload: {
          'model': model,
          'provider': prov,
        },
      );
    }
    notifyListeners();
  }

  void selectCloudNode(int idx) {
    if (cloudNodes.isEmpty) {
      activeCloudIdx = 0;
      notifyListeners();
      return;
    }
    activeCloudIdx = idx.clamp(0, cloudNodes.length - 1);
    notifyListeners();
  }

  void selectDesktopNode(int idx) {
    if (desktopNodes.isEmpty) {
      activeDesktopIdx = 0;
      notifyListeners();
      return;
    }
    activeDesktopIdx = idx.clamp(0, desktopNodes.length - 1);
    notifyListeners();
  }

  RemoteDesktopNode _parseRemoteNode(Map<String, dynamic> n) {
    final nid = n['node_id']?.toString() ?? '';
    final isCloud = n['node_kind']?.toString() == 'cloud' ||
        nid.startsWith('cloud-');
    final kind = isCloud ? 'cloud' : 'desktop';
    final wsList = (n['workspaces'] as List? ?? const [])
        .whereType<Map<String, dynamic>>()
        .map(CloudWorkspaceInfo.fromJson)
        .where((w) => w.name.isNotEmpty)
        .toList();
    return RemoteDesktopNode(
      id: nid.isNotEmpty ? nid : (isCloud ? 'cloud' : 'pc'),
      nodeKind: kind,
      name: n['name']?.toString() ??
          (isCloud ? '云端服务器' : '桌面 QuickAgent'),
      workspace: n['workspace']?.toString() ?? 'default',
      workspaceRoot: n['workspace_root']?.toString() ??
          (isCloud ? '/yunpan/workspace' : ''),
      online: n['online'] as bool? ?? true,
      latencyMs: 12,
      workspaces: wsList,
    );
  }

  Future<void> syncRemoteNodesNow() async {
    final d = device;
    if (d == null) return;
    try {
      final rawNodes = await hubApi.listRemoteNodes(d);
      final rawCloud = rawNodes
          .where((n) =>
              n['node_kind']?.toString() == 'cloud' ||
              (n['node_id']?.toString().startsWith('cloud-') ?? false))
          .toList();
      final rawDesktop = rawNodes
          .where((n) =>
              n['node_kind']?.toString() != 'cloud' &&
              !(n['node_id']?.toString().startsWith('cloud-') ?? false))
          .toList();

      bool anyChanged = false;

      if (rawCloud.isEmpty) {
        if (cloudControlLive || cloudNodes.isNotEmpty) {
          cloudNodes = [];
          activeCloudIdx = 0;
          cloudControlLive = false;
          cloudSwitching = false;
          cloudPlanSteps = [];
          cloudWorkspaces = [];
          _lastCloudFingerprint = '';
          anyChanged = true;
        }
      } else {
        final wasOffline = !cloudControlLive;
        cloudControlLive = true;
        cloudNodes = rawCloud.map(_parseRemoteNode).toList();
        if (activeCloudIdx >= cloudNodes.length) activeCloudIdx = 0;
        if (cloudNodes[activeCloudIdx].workspaces.isNotEmpty) {
          cloudWorkspaces = cloudNodes[activeCloudIdx].workspaces;
        }
        if (_applyLiveNodeSnapshot(rawCloud[activeCloudIdx], isCloud: true)) {
          anyChanged = true;
        }
        if (wasOffline || cloudWorkspaces.isEmpty) {
          refreshCloudWorkspaces();
        }
      }

      if (rawDesktop.isEmpty) {
        if (remoteControlLive || desktopNodes.isNotEmpty) {
          desktopNodes = [];
          activeDesktopIdx = 0;
          remoteControlLive = false;
          remoteSwitching = false;
          remotePlanSteps = [];
          _lastRemoteFingerprint = '';
          anyChanged = true;
        }
      } else {
        remoteControlLive = true;
        desktopNodes = rawDesktop.map(_parseRemoteNode).toList();
        if (activeDesktopIdx >= desktopNodes.length) activeDesktopIdx = 0;
        if (_applyLiveNodeSnapshot(rawDesktop[activeDesktopIdx], isCloud: false)) {
          anyChanged = true;
        }
      }

      if (anyChanged) {
        notifyListeners();
      }
    } catch (_) {}
  }

  Future<void> refreshCloudWorkspaces() async {
    if (!cloudControlLive || device == null) return;
    try {
      final res = await hubApi.sendRemoteCommand(
        device!,
        nodeId: activeCloudNode.id,
        kind: 'list_workspaces',
        waitResult: true,
      );
      if (res['ok'] == true && res['data'] is Map<String, dynamic>) {
        final raw = res['data']['workspaces'] as List? ?? const [];
        cloudWorkspaces = raw
            .whereType<Map<String, dynamic>>()
            .map(CloudWorkspaceInfo.fromJson)
            .where((w) => w.name.isNotEmpty)
            .toList();
        notifyListeners();
      }
    } catch (_) {}
  }

  Future<String?> createCloudWorkspace(String name, {bool initGit = false}) async {
    final clean = name.trim();
    if (clean.isEmpty) return '请输入项目文件夹名称';
    if (!cloudControlLive || device == null) return '云端服务器节点未在线';
    try {
      final res = await hubApi.sendRemoteCommand(
        device!,
        nodeId: activeCloudNode.id,
        kind: 'create_workspace',
        payload: {'name': clean, 'init_git': initGit},
        waitResult: true,
      );
      if (res['ok'] == true) {
        if (res['data'] is Map<String, dynamic>) {
          final raw = res['data']['workspaces'] as List? ?? const [];
          if (raw.isNotEmpty) {
            cloudWorkspaces = raw
                .whereType<Map<String, dynamic>>()
                .map(CloudWorkspaceInfo.fromJson)
                .where((w) => w.name.isNotEmpty)
                .toList();
          }
        }
        activeCloudSessionId = '';
        cloudPlanSteps = [];
        _pendingCloudSendUntil = null;
        _pendingCloudSendBaseline = '';
        _lastCloudStreamSig = '';
        _lastCloudFingerprint = '';
        remoteEditedFiles.clear();
        remoteWorkspaceFiles.clear();
        await syncRemoteNodesNow();
        notifyListeners();
        return null;
      }
      return res['error']?.toString() ?? '创建云端工作区失败';
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  Future<String?> switchCloudWorkspace(String name) async {
    final clean = name.trim();
    if (clean.isEmpty) return '工作区名称无效';
    if (!cloudControlLive || device == null) return '云端服务器节点未在线';
    try {
      final res = await hubApi.sendRemoteCommand(
        device!,
        nodeId: activeCloudNode.id,
        kind: 'switch_workspace',
        payload: {'name': clean},
        waitResult: true,
      );
      if (res['ok'] == true) {
        activeCloudSessionId = '';
        cloudPlanSteps = [];
        _pendingCloudSendUntil = null;
        _pendingCloudSendBaseline = '';
        _lastCloudStreamSig = '';
        _lastCloudFingerprint = '';
        remoteEditedFiles.clear();
        remoteWorkspaceFiles.clear();
        await syncRemoteNodesNow();
        notifyListeners();
        return null;
      }
      return res['error']?.toString() ?? '切换云端工作区失败';
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  static bool _looksLikeErrorText(String text) {
    final t = text.trimLeft();
    if (t.isEmpty) return false;
    final lower = t.toLowerCase();
    return lower.startsWith('model returned http ') ||
        lower.startsWith('http 5') ||
        lower.startsWith('http 4') ||
        lower.startsWith('api error') ||
        lower.startsWith('stream error') ||
        lower.startsWith('error:') ||
        lower.contains('"type":"api_error"') ||
        lower.contains('"error":{"message"');
  }

  /// Extracts clean Markdown from serialized JSON payloads that wrap an
  /// `"assistant_summary":"..."` field (e.g. archivist/subagent handoff records).
  static (String text, String? rawPayload) _unwrapAssistantPayload(String raw) {
    final idx = raw.indexOf('"assistant_summary"');
    if (idx < 0) return (raw, null);
    final colon = raw.indexOf(':', idx + 19);
    if (colon < 0) return (raw, null);
    final quoteStart = raw.indexOf('"', colon + 1);
    if (quoteStart < 0) return (raw, null);
    final buf = StringBuffer();
    var i = quoteStart + 1;
    var escaped = false;
    while (i < raw.length) {
      final ch = raw[i];
      if (escaped) {
        switch (ch) {
          case 'n':
            buf.write('\n');
          case 'r':
            break;
          case 't':
            buf.write('  ');
          case '"':
            buf.write('"');
          case '\\':
            buf.write('\\');
          default:
            buf.write(ch);
        }
        escaped = false;
      } else if (ch == '\\') {
        escaped = true;
      } else if (ch == '"') {
        break;
      } else {
        buf.write(ch);
      }
      i++;
    }
    final summary = buf.toString().trim();
    if (summary.length < 8) return (raw, null);
    return (summary, raw);
  }

  static List<TaskPlanStep> _parseStructuredPlan(dynamic rawPlan) {
    if (rawPlan is! List) return const [];
    final out = <TaskPlanStep>[];
    for (final item in rawPlan) {
      if (item is! Map) continue;
      final title = item['title']?.toString().trim() ?? '';
      if (title.isEmpty) continue;
      out.add(TaskPlanStep(
        id: item['id']?.toString() ?? '',
        title: title,
        status: item['status']?.toString() ?? 'pending',
        note: item['note']?.toString() ?? '',
        substeps: _parseStructuredPlan(item['substeps']),
      ));
    }
    return out;
  }

  /// Fallback extractor: reconstructs live task plan steps from `plan_set` and
  /// `plan_update` tool blocks when talking to an older desktop build.
  static List<TaskPlanStep> _extractPlanFromBlocks(List rawBlocks) {
    final stepsById = <String, TaskPlanStep>{};
    final order = <String>[];
    void upsertStep(Map m) {
      final title = m['title']?.toString().trim() ?? '';
      final id = m['id']?.toString().trim() ?? title;
      if (id.isEmpty && title.isEmpty) return;
      final existing = stepsById[id];
      final step = TaskPlanStep(
        id: id,
        title: title.isNotEmpty ? title : (existing?.title ?? id),
        status: m['status']?.toString().trim().isNotEmpty == true
            ? m['status'].toString().trim()
            : (existing?.status ?? 'pending'),
        note: m['note']?.toString().trim().isNotEmpty == true
            ? m['note'].toString().trim()
            : (existing?.note ?? ''),
      );
      if (!stepsById.containsKey(id)) {
        order.add(id);
      }
      stepsById[id] = step;
    }

    for (final b in rawBlocks) {
      if (b is! Map) continue;
      final label = b['label']?.toString() ?? '';
      if (label != 'plan_set' && label != 'plan_update') continue;
      final text = b['text']?.toString() ?? '';
      if (text.trim().isEmpty) continue;
      try {
        final decoded = jsonDecode(text);
        if (decoded is Map) {
          if (label == 'plan_set' && decoded['steps'] is List) {
            stepsById.clear();
            order.clear();
            for (final s in decoded['steps'] as List) {
              if (s is Map) upsertStep(s);
            }
          } else if (label == 'plan_update' && decoded['step'] is Map) {
            upsertStep(decoded['step'] as Map);
          }
          continue;
        }
      } catch (_) {}
      // Tolerant regex fallback when tool preview was truncated mid-JSON
      final objRe = RegExp(r'\{[^{}]*"title"\s*:\s*"[^"]+"[^{}]*\}');
      for (final match in objRe.allMatches(text)) {
        try {
          final m = jsonDecode(match.group(0)!);
          if (m is Map) upsertStep(m);
        } catch (_) {}
      }
    }
    return [for (final k in order) if (stepsById[k] != null) stepsById[k]!];
  }

  bool _applyLiveNodeSnapshot(Map<String, dynamic> raw, {required bool isCloud}) {
    final mode = isCloud ? AiWorkMode.cloud : AiWorkMode.remotePc;
    final nodeName = raw['name']?.toString() ?? (isCloud ? '云端服务器' : '桌面端');
    final nodeWs = raw['workspace']?.toString() ?? 'default';
    final activeTid = raw['active_task_id']?.toString() ?? '';
    final rawBlocks = raw['blocks'] as List? ?? const [];
    final rawApproval = raw['pending_approval'];
    final rawSessions = raw['sessions'] as List? ?? const [];
    final rawPlan = raw['plan'];
    final rawModel = raw['model']?.toString().trim() ?? '';
    final rawModels = raw['models'] as List? ?? const [];
    final rawWorkspaces = raw['workspaces'] as List? ?? const [];

    // Guard against stale heartbeat bouncing the user back to the previous session
    final pendingTid = isCloud ? _pendingCloudSwitchTaskId : _pendingSwitchTaskId;
    final pendingUntil = isCloud ? _pendingCloudSwitchUntil : _pendingSwitchUntil;
    if (pendingTid != null) {
      if (activeTid == pendingTid) {
        if (isCloud) {
          _pendingCloudSwitchTaskId = null;
          _pendingCloudSwitchUntil = null;
          cloudSwitching = false;
        } else {
          _pendingSwitchTaskId = null;
          _pendingSwitchUntil = null;
          remoteSwitching = false;
        }
      } else if (pendingUntil != null && DateTime.now().isBefore(pendingUntil)) {
        return false;
      } else {
        if (isCloud) {
          _pendingCloudSwitchTaskId = null;
          _pendingCloudSwitchUntil = null;
          cloudSwitching = false;
        } else {
          _pendingSwitchTaskId = null;
          _pendingSwitchUntil = null;
          remoteSwitching = false;
        }
      }
    }

    final lastText = rawBlocks.isNotEmpty && rawBlocks.last is Map
        ? ((rawBlocks.last as Map)['text']?.toString() ?? '')
        : '';
    final streamSig = '$activeTid|${rawBlocks.length}|${lastText.hashCode}';

    // Guard against stale pre-send snapshot wiping newly submitted optimistic
    // messages (which caused a flash back to the empty/pre-send state).
    final pendingSendUntil =
        isCloud ? _pendingCloudSendUntil : _pendingRemoteSendUntil;
    final pendingSendBaseline =
        isCloud ? _pendingCloudSendBaseline : _pendingRemoteSendBaseline;
    if (pendingSendUntil != null) {
      if (DateTime.now().isBefore(pendingSendUntil) &&
          streamSig == pendingSendBaseline) {
        return false;
      }
      if (isCloud) {
        _pendingCloudSendUntil = null;
        _pendingCloudSendBaseline = '';
      } else {
        _pendingRemoteSendUntil = null;
        _pendingRemoteSendBaseline = '';
      }
    }

    final fingerprint =
        '$nodeWs|$streamSig|${rawSessions.length}|${rawPlan is List ? rawPlan.length : 0}|$rawModel|${rawModels.length}|${rawWorkspaces.length}|${rawApproval != null}';
    final prevFp = isCloud ? _lastCloudFingerprint : _lastRemoteFingerprint;
    final switchingNow = isCloud ? cloudSwitching : remoteSwitching;
    if (fingerprint == prevFp && !switchingNow) {
      return false;
    }
    if (isCloud) {
      _lastCloudStreamSig = streamSig;
      _lastCloudFingerprint = fingerprint;
    } else {
      _lastRemoteStreamSig = streamSig;
      _lastRemoteFingerprint = fingerprint;
    }

    // Sync real model catalog for the active mode (or when available)
    final modelProviderMap = isCloud ? _cloudModelProvider : _remoteModelProvider;
    final syncedModels = <String>[];
    modelProviderMap.clear();
    for (final rm in rawModels) {
      if (rm is Map) {
        final mid = rm['model_id']?.toString().trim() ?? '';
        final pid = rm['provider_id']?.toString().trim() ?? '';
        if (mid.isNotEmpty) {
          if (!syncedModels.contains(mid)) syncedModels.add(mid);
          if (pid.isNotEmpty) modelProviderMap[mid] = pid;
        }
      } else if (rm is String && rm.trim().isNotEmpty) {
        final mid = rm.trim();
        if (!syncedModels.contains(mid)) syncedModels.add(mid);
      }
    }
    String activeSessionModel = '';
    for (final rs in rawSessions) {
      if (rs is! Map) continue;
      final m = rs['model']?.toString().trim() ?? '';
      final tid = rs['task_id']?.toString() ?? '';
      if (m.isNotEmpty && !syncedModels.contains(m)) {
        syncedModels.add(m);
      }
      if (tid == activeTid && m.isNotEmpty) {
        activeSessionModel = m;
      }
    }
    if (aiMode == mode) {
      if (syncedModels.isNotEmpty) {
        availableModels = syncedModels;
      }
      final nextModel = rawModel.isNotEmpty ? rawModel : activeSessionModel;
      if (nextModel.isNotEmpty) {
        if (!availableModels.contains(nextModel)) {
          availableModels = [nextModel, ...availableModels];
        }
        selectedModel = nextModel;
      }
    }

    // Extract real live task plan
    final nextPlan = rawBlocks.isEmpty
        ? <TaskPlanStep>[]
        : (() {
            final structuredPlan = _parseStructuredPlan(rawPlan);
            return structuredPlan.isNotEmpty
                ? structuredPlan
                : _extractPlanFromBlocks(rawBlocks);
          })();
    if (isCloud) {
      cloudPlanSteps = nextPlan;
    } else {
      remotePlanSteps = nextPlan;
    }

    PendingCommandApproval? approval;
    if (rawApproval is Map<String, dynamic> &&
        (rawApproval['call_id']?.toString().isNotEmpty ?? false)) {
      approval = PendingCommandApproval(
        id: rawApproval['call_id'].toString(),
        machineName: nodeName,
        command: rawApproval['command']?.toString() ??
            rawApproval['tool']?.toString() ??
            '执行受控工具',
        reason: rawApproval['reason']?.toString() ?? '',
      );
    }

    final liveMsgs = <AiTurnMessage>[];
    for (var i = 0; i < rawBlocks.length; i++) {
      final b = rawBlocks[i];
      if (b is! Map<String, dynamic>) continue;
      final role = b['role']?.toString() ?? 'assistant';
      final status = b['status']?.toString() ?? '';
      final rawText = b['text']?.toString() ?? '';
      if (rawText.trim().isEmpty) continue;
      final isUser = role == 'user';
      final isTool = role == 'tool';
      final isErr =
          !isUser && (role == 'error' || status == 'error' || _looksLikeErrorText(rawText));
      final (cleanText, rawPayload) = (!isTool && !isErr)
          ? _unwrapAssistantPayload(rawText)
          : (rawText, null);
      final isLast = i == rawBlocks.length - 1;
      liveMsgs.add(AiTurnMessage(
        id: 'live_${isCloud ? "c" : "r"}_${activeTid}_$i',
        isUser: isUser,
        isTool: isTool,
        isError: isErr,
        status: status,
        heading: (isTool || isErr) ? b['label']?.toString() : null,
        text: cleanText,
        rawPayload: rawPayload,
        approval: isLast && !isUser ? approval : null,
        timestamp: DateTime.now(),
      ));
    }
    if (approval != null && (liveMsgs.isEmpty || liveMsgs.last.approval == null)) {
      liveMsgs.add(AiTurnMessage(
        id: 'live_appr_${approval.id}',
        isUser: false,
        heading: '$nodeName 等待你审批',
        text: approval.reason.isEmpty ? '节点请求执行以下操作：' : approval.reason,
        approval: approval,
        timestamp: DateTime.now(),
      ));
    }

    final cachedMsgsMap = isCloud ? _cachedCloudMsgs : _cachedRemoteMsgs;
    final cachedPlansMap = isCloud ? _cachedCloudPlans : _cachedRemotePlans;
    if (activeTid.isNotEmpty) {
      cachedMsgsMap[activeTid] = List<AiTurnMessage>.from(liveMsgs);
      cachedPlansMap[activeTid] = List<TaskPlanStep>.from(nextPlan);
    }

    aiSessions.removeWhere((s) => s.mode == mode);
    if (rawSessions.isNotEmpty) {
      for (final rs in rawSessions) {
        if (rs is! Map<String, dynamic>) continue;
        final tid = rs['task_id']?.toString() ?? '';
        final title = rs['title']?.toString() ?? '未命名会话';
        if (tid.isEmpty) continue;
        if ((tid.startsWith('task_archivist_') ||
                tid.startsWith('archivist_') ||
                title.trim() == 'Blueprint Archivist') &&
            tid != activeTid) {
          continue;
        }
        final isCur = tid == activeTid;
        aiSessions.add(AiChatSession(
          id: tid,
          title: title,
          workspace: rs['workspace']?.toString() ?? nodeWs,
          model: rs['model']?.toString() ?? selectedModel,
          timeLabel: rs['status']?.toString() == 'running'
              ? '运行中'
              : (isCloud ? '云端' : '电脑端'),
          mode: mode,
          messages: isCur
              ? liveMsgs
              : List<AiTurnMessage>.from(cachedMsgsMap[tid] ?? const []),
        ));
      }
      if (isCloud) {
        activeCloudSessionId = activeTid;
      } else {
        activeRemoteSessionId = activeTid;
      }
    } else if (activeTid.isNotEmpty || liveMsgs.isNotEmpty) {
      final fallbackId = isCloud ? 'cloud_live_main' : 'remote_live_main';
      aiSessions.add(AiChatSession(
        id: fallbackId,
        title: '$nodeName · $nodeWs',
        workspace: nodeWs,
        model: selectedModel,
        timeLabel: '实时',
        mode: mode,
        messages: liveMsgs,
      ));
      if (isCloud) {
        activeCloudSessionId = fallbackId;
      } else {
        activeRemoteSessionId = fallbackId;
      }
    } else {
      if (isCloud) {
        activeCloudSessionId = '';
      } else {
        activeRemoteSessionId = '';
      }
    }
    return true;
  }

  Future<void> refreshRealRemoteDiff() async {
    if (!activeModeLive || device == null) return;
    remoteDiffLoading = true;
    remoteRpcError = null;
    notifyListeners();
    try {
      final res = await hubApi.sendRemoteCommand(
        device!,
        nodeId: activeModeNode.id,
        kind: 'get_diff',
        waitResult: true,
      );
      if (res['ok'] == true && res['data'] is Map<String, dynamic>) {
        final rawFiles = res['data']['files'] as List? ?? const [];
        remoteEditedFiles
          ..clear()
          ..addAll(rawFiles.whereType<Map<String, dynamic>>().map((f) {
            final path = f['path']?.toString() ?? '';
            final ext = path.contains('.')
                ? path.substring(path.lastIndexOf('.') + 1)
                : 'file';
            final lines = (f['diff_lines'] as List? ?? const [])
                .whereType<Map<String, dynamic>>()
                .map((l) => DiffHunkLine(
                      switch (l['kind']?.toString()) {
                        'header' => DiffLineKind.header,
                        'add' => DiffLineKind.add,
                        'del' => DiffLineKind.del,
                        _ => DiffLineKind.context,
                      },
                      l['line_no']?.toString() ?? '',
                      l['text']?.toString() ?? '',
                    ))
                .toList();
            return EditedFileChange(
              path: path,
              badge: ext,
              additions: (f['additions'] as num?)?.toInt() ?? 0,
              deletions: (f['deletions'] as num?)?.toInt() ?? 0,
              diffLines: lines,
            );
          }));
      } else {
        remoteRpcError = res['error']?.toString() ?? '获取 Diff 失败';
      }
    } catch (e) {
      remoteRpcError = e.toString().replaceFirst('Exception: ', '');
    } finally {
      remoteDiffLoading = false;
      notifyListeners();
    }
  }

  Future<void> refreshRealRemoteFiles({String query = ''}) async {
    if (!activeModeLive || device == null) return;
    remoteFilesLoading = true;
    remoteRpcError = null;
    notifyListeners();
    try {
      final res = await hubApi.sendRemoteCommand(
        device!,
        nodeId: activeModeNode.id,
        kind: 'list_files',
        payload: {'query': query},
        waitResult: true,
      );
      if (res['ok'] == true && res['data'] is Map<String, dynamic>) {
        final paths = (res['data']['files'] as List? ?? const [])
            .map((e) => e.toString())
            .toList();
        remoteFilePaths = paths;
        remoteWorkspaceFiles
          ..clear()
          ..addAll(paths.take(25).map((p) {
            final ext =
                p.contains('.') ? p.substring(p.lastIndexOf('.') + 1) : 'file';
            return RemoteWorkspaceFile(path: p, badge: ext, lines: const []);
          }));
        if (remoteWorkspaceFiles.isNotEmpty) {
          await loadRealRemoteFileContent(remoteWorkspaceFiles.first.path);
        }
      }
    } catch (e) {
      remoteRpcError = e.toString().replaceFirst('Exception: ', '');
    } finally {
      remoteFilesLoading = false;
      notifyListeners();
    }
  }

  Future<String?> loadRealRemoteFileContent(String relPath) async {
    if (!activeModeLive || device == null) return null;
    try {
      final res = await hubApi.sendRemoteCommand(
        device!,
        nodeId: activeModeNode.id,
        kind: 'read_file',
        payload: {'path': relPath},
        waitResult: true,
      );
      if (res['ok'] == true && res['data'] is Map<String, dynamic>) {
        final lines = (res['data']['lines'] as List? ?? const [])
            .map((e) => e.toString())
            .toList();
        final idx = remoteWorkspaceFiles.indexWhere((f) => f.path == relPath);
        if (idx >= 0) {
          remoteWorkspaceFiles[idx] = RemoteWorkspaceFile(
            path: relPath,
            badge: remoteWorkspaceFiles[idx].badge,
            lines: lines,
          );
          notifyListeners();
        }
        return lines.join('\n');
      }
    } catch (_) {}
    return null;
  }

  void selectAiSession(AiChatSession session) {
    aiMode = session.mode;
    final isCloud = session.mode == AiWorkMode.cloud;
    final changed = isCloud
        ? activeCloudSessionId != session.id
        : activeRemoteSessionId != session.id;
    if (isCloud) {
      activeCloudSessionId = session.id;
    } else {
      activeRemoteSessionId = session.id;
    }
    final live = isCloud ? cloudControlLive : remoteControlLive;
    final targetNodeId = isCloud ? activeCloudNode.id : activeDesktop.id;
    if (live && device != null && changed) {
      if (isCloud) {
        _pendingCloudSendUntil = null;
        _pendingCloudSendBaseline = '';
        _pendingCloudSwitchTaskId = session.id;
        _pendingCloudSwitchUntil = DateTime.now().add(const Duration(seconds: 12));
        final hasCached = (_cachedCloudMsgs[session.id]?.isNotEmpty ?? false);
        cloudSwitching = !hasCached;
        _lastCloudFingerprint = '';
        cloudPlanSteps = _cachedCloudPlans[session.id] ?? [];
      } else {
        _pendingRemoteSendUntil = null;
        _pendingRemoteSendBaseline = '';
        _pendingSwitchTaskId = session.id;
        _pendingSwitchUntil = DateTime.now().add(const Duration(seconds: 12));
        final hasCached = (_cachedRemoteMsgs[session.id]?.isNotEmpty ?? false);
        remoteSwitching = !hasCached;
        _lastRemoteFingerprint = '';
        remotePlanSteps = _cachedRemotePlans[session.id] ?? [];
      }
      notifyListeners();
      hubApi
          .sendRemoteCommand(
            device!,
            nodeId: targetNodeId,
            kind: 'switch_session',
            payload: {'task_id': session.id},
          )
          .whenComplete(() {
        for (final ms in const [250, 600, 1100, 1800, 2800, 4200, 6500, 9000]) {
          Future<void>.delayed(Duration(milliseconds: ms), () {
            final pending = isCloud ? _pendingCloudSwitchTaskId : _pendingSwitchTaskId;
            if (pending == session.id) {
              syncRemoteNodesNow();
            }
          });
        }
      });
      return;
    }
    notifyListeners();
  }

  void startNewAiSession({AiWorkMode? forMode}) {
    final mode = forMode ?? aiMode;
    aiMode = mode;
    final isCloud = mode == AiWorkMode.cloud;
    final id = 's_${DateTime.now().microsecondsSinceEpoch}';
    final created = AiChatSession(
      id: id,
      title: isCloud ? '新云端对话' : '新远程任务',
      workspace: isCloud ? activeCloudNode.workspace : activeDesktop.workspace,
      model: selectedModel,
      timeLabel: '刚刚',
      mode: mode,
      messages: [],
    );
    aiSessions.insert(0, created);
    if (isCloud) {
      activeCloudSessionId = id;
      cloudPlanSteps = [];
      cloudSwitching = false;
      _pendingCloudSendUntil = null;
      _pendingCloudSendBaseline = '';
      _lastCloudStreamSig = '';
      _lastCloudFingerprint = '';
      if (cloudControlLive && device != null) {
        _pendingCloudSwitchTaskId = '';
        _pendingCloudSwitchUntil = DateTime.now().add(const Duration(seconds: 8));
        hubApi
            .sendRemoteCommand(
              device!,
              nodeId: activeCloudNode.id,
              kind: 'new_session',
            )
            .whenComplete(() {
          for (final ms in const [300, 800, 1600]) {
            Future<void>.delayed(Duration(milliseconds: ms), () {
              if (_pendingCloudSwitchTaskId == '') {
                syncRemoteNodesNow();
              }
            });
          }
        });
      }
    } else {
      activeRemoteSessionId = id;
      remotePlanSteps = [];
      remoteSwitching = false;
      _pendingRemoteSendUntil = null;
      _pendingRemoteSendBaseline = '';
      _lastRemoteStreamSig = '';
      _lastRemoteFingerprint = '';
      if (remoteControlLive && device != null) {
        _pendingSwitchTaskId = '';
        _pendingSwitchUntil = DateTime.now().add(const Duration(seconds: 8));
        hubApi
            .sendRemoteCommand(
              device!,
              nodeId: activeDesktop.id,
              kind: 'new_session',
            )
            .whenComplete(() {
          for (final ms in const [300, 800, 1600]) {
            Future<void>.delayed(Duration(milliseconds: ms), () {
              if (_pendingSwitchTaskId == '') {
                syncRemoteNodesNow();
              }
            });
          }
        });
      }
    }
    notifyListeners();
  }

  void queuePromptInRemoteAi(String prompt) {
    aiMode = AiWorkMode.remotePc;
    bottomTabIndex = 0;
    composerDraftSeed = prompt;
    notifyListeners();
  }

  void consumeDraftSeed() {
    composerDraftSeed = null;
  }

  Future<bool> login({
    required String server,
    required String name,
    required String password,
    bool? useQuickBox,
    String? vlessUri,
  }) async {
    loginBusy = true;
    loginError = null;
    notifyListeners();
    try {
      final wantQb = useQuickBox ?? quickBoxEnabled;
      final qbLink = (vlessUri ?? quickBoxUri).trim();
      if (wantQb) {
        if (qbLink.isEmpty) {
          throw Exception('已开启 QuickBox 加密通道，请粘贴 vless:// 链接');
        }
        final connected = await connectQuickBox(overrideUri: qbLink);
        if (!connected) {
          throw Exception(
            quickBoxState.message.isNotEmpty
                ? quickBoxState.message
                : 'QuickBox 加密通道未能建立',
          );
        }
      } else {
        hubApi.quickBoxProxyPort = null;
      }

      final logged = await hubApi.login(
        server: server,
        name: name,
        password: password,
      );
      device = logged;
      demoMode = false;
      _clearDemoRemoteData();
      _syncCursor = 0;
      _eventCursor = 0;
      _lastReadHubSeq = 0;
      _hubInitialSynced = false;
      unreadHubMessages = 0;
      meAvatar = '';
      userAvatars = {};
      rooms = [];
      activeRoomId = null;
      _messagesByRoom.clear();
      await _storage.saveActiveDevice(logged);
      if (rememberLogin) {
        _upsertProfile(
          HubSavedProfile(
            label: wantQb
                ? (parsedQuickBox?.displayLabel ?? 'QuickBox 加密服')
                : '',
            server: logged.server,
            name: logged.name,
            password: password,
            useQuickBox: wantQb,
            vlessUri: wantQb ? qbLink : '',
          ),
        );
        await _storage.saveProfiles(savedProfiles);
      }
      hubStatus = wantQb ? '已连接 · QuickBox 加密' : '已连接';
      loginBusy = false;
      notifyListeners();
      startHubSync();
      return true;
    } catch (e) {
      loginError = e.toString().replaceFirst('Exception: ', '');
      loginBusy = false;
      notifyListeners();
      return false;
    }
  }

  void enterDemoMode() {
    demoMode = true;
    device = null;
    desktopNodes = const [
      RemoteDesktopNode(
        id: 'pc-win11',
        name: 'Win11 台式机',
        workspace: 'codex-workspace-mcp',
        online: true,
        latencyMs: 14,
      ),
      RemoteDesktopNode(
        id: 'pc-mac',
        name: 'MacBook Pro',
        workspace: 'ai-ppt-server',
        online: false,
        latencyMs: 0,
      ),
    ];
    aiSessions.clear();
    remoteEditedFiles.clear();
    remoteWorkspaceFiles.clear();
    _seedInitialAiContent();
    loginError = null;
    hubStatus = '演示模式（随时可切真服）';
    unreadHubMessages = 3;
    _seedDemoHubData();
    notifyListeners();
  }

  Future<void> logout() async {
    _syncTimer?.cancel();
    _syncTimer = null;
    shareClient.disconnect();
    device = null;
    demoMode = false;
    rooms = [];
    _messagesByRoom.clear();
    driveNodes = [];
    hubStatus = '未连接';
    await _storage.saveActiveDevice(null);
    notifyListeners();
  }

  void _upsertProfile(HubSavedProfile next) {
    savedProfiles = [
      next,
      ...savedProfiles.where(
        (p) => !(p.server == next.server && p.name == next.name),
      ),
    ];
  }

  void startHubSync() {
    _syncTimer?.cancel();
    syncHubNow();
    _syncTimer = Timer.periodic(const Duration(seconds: 4), (_) {
      syncHubNow();
    });
  }

  Future<void> syncHubNow() async {
    final d = device;
    if (d == null || hubSyncing) return;
    hubSyncing = true;
    try {
      final page = await hubApi.sync(
        d,
        after: _syncCursor,
        eventAfter: _eventCursor,
      );
      rooms = page.rooms;
      meAvatar = page.meAvatar;
      userAvatars = page.avatars;
      onlineUsers = page.onlineUsers;
      friendRequests = page.friendRequests;
      var newlyArrivedFromOthers = 0;
      for (final m in page.messages) {
        final list = _messagesByRoom.putIfAbsent(m.roomId, () => []);
        final idx = list.indexWhere((x) => x.seq == m.seq);
        if (idx >= 0) {
          list[idx] = m;
        } else {
          list.add(m);
          if (_hubInitialSynced &&
              bottomTabIndex != 1 &&
              m.from != d.id &&
              m.seq > _lastReadHubSeq &&
              m.recalledAt == null) {
            newlyArrivedFromOthers++;
          }
        }
      }
      for (final list in _messagesByRoom.values) {
        list.sort((a, b) => a.seq.compareTo(b.seq));
      }
      _syncCursor = page.cursor;
      _eventCursor = page.eventCursor;
      if (!_hubInitialSynced) {
        _hubInitialSynced = true;
        _lastReadHubSeq = _syncCursor;
      } else if (bottomTabIndex == 1) {
        unreadHubMessages = 0;
        _lastReadHubSeq = _syncCursor;
      } else if (newlyArrivedFromOthers > 0) {
        unreadHubMessages += newlyArrivedFromOthers;
      }
      hubStatus = '已连接 · ${page.onlineUserCount} 人在线';

      if (activeRoomId == null && rooms.isNotEmpty) {
        final privateDrive = rooms.where((r) => r.isPersonalDrive).toList();
        activeRoomId =
            privateDrive.isNotEmpty ? privateDrive.first.id : rooms.first.id;
        loadDriveForActiveRoom();
      }
      // Also poll real online personal desktop nodes under this same Hub account
      await syncRemoteNodesNow();
    } on HubUnauthorizedException {
      await logout();
      loginError = '登录已过期，请重新登录';
    } catch (_) {
      hubStatus = '重连中…';
    } finally {
      hubSyncing = false;
      notifyListeners();
    }
  }

  void selectRoom(String roomId) {
    activeRoomId = roomId;
    driveParentId = '';
    driveBreadcrumbs = [];
    notifyListeners();
    loadDriveForActiveRoom();
  }

  Future<String?> ensurePrivateDriveRoom() async {
    final d = device;
    if (d == null) return '当前为演示模式';
    try {
      final roomId = await hubApi.createPrivateRoom(d);
      if (roomId.isNotEmpty) {
        activeRoomId = roomId;
        driveParentId = '';
        driveBreadcrumbs = [];
      }
      await syncHubNow();
      await loadDriveForActiveRoom();
      return null;
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  Future<void> searchContacts(String query) async {
    if (demoMode) {
      final q = query.trim().toLowerCase();
      directoryResults = onlineUsers
          .where((u) => q.isEmpty || u.name.toLowerCase().contains(q))
          .toList();
      notifyListeners();
      return;
    }
    final d = device;
    if (d == null) return;
    directoryLoading = true;
    notifyListeners();
    try {
      directoryResults = await hubApi.searchDirectory(d, query: query);
    } catch (_) {
    } finally {
      directoryLoading = false;
      notifyListeners();
    }
  }

  Future<String> sendFriendRequest(String targetId, {String note = ''}) async {
    if (demoMode) return '演示模式：已模拟发送好友申请';
    final d = device;
    if (d == null) return '未登录';
    try {
      final res = await hubApi.sendFriendRequest(d, targetId: targetId, note: note);
      await syncHubNow();
      await searchContacts('');
      if (res.roomId != null && res.roomId!.isNotEmpty) {
        selectRoom(res.roomId!);
        return '已建立私聊会话';
      }
      return res.status == 'accepted' ? '已成为好友' : '已发送好友申请';
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  Future<String> acceptFriendRequest(String requestId) async {
    if (demoMode) return '演示模式：已同意';
    final d = device;
    if (d == null) return '未登录';
    try {
      final roomId = await hubApi.acceptFriendRequest(d, requestId: requestId);
      await syncHubNow();
      if (roomId.isNotEmpty) selectRoom(roomId);
      return '已添加好友并打开聊天';
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  Future<String> declineFriendRequest(String requestId) async {
    if (demoMode) return '演示模式：已忽略';
    final d = device;
    if (d == null) return '未登录';
    try {
      await hubApi.declineFriendRequest(d, requestId: requestId);
      await syncHubNow();
      return '已忽略该好友申请';
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  Future<String?> updateMyAvatar(String avatarSpec) async {
    if (demoMode) {
      meAvatar = avatarSpec;
      notifyListeners();
      return null;
    }
    final d = device;
    if (d == null) return '未登录';
    try {
      final saved = await hubApi.updateAvatar(d, avatarSpec: avatarSpec);
      meAvatar = saved;
      userAvatars[d.id] = saved;
      notifyListeners();
      return null;
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  Future<String?> recallHubMessage(String roomId, int seq) async {
    if (demoMode) {
      final list = _messagesByRoom[roomId];
      if (list != null) {
        final idx = list.indexWhere((m) => m.seq == seq);
        if (idx >= 0) {
          final old = list[idx];
          list[idx] = HubMail(
            seq: old.seq,
            from: old.from,
            roomId: old.roomId,
            sender: old.sender,
            createdAt: old.createdAt,
            kind: old.kind,
            text: '',
            recalledAt: DateTime.now().millisecondsSinceEpoch ~/ 1000,
          );
          notifyListeners();
        }
      }
      return null;
    }
    final d = device;
    if (d == null) return '未登录';
    try {
      await hubApi.recallMessage(d, roomId: roomId, seq: seq);
      await syncHubNow();
      return null;
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  Future<({String? roomId, String? error})> createGroupChat({
    String? name,
    List<String> memberIds = const [],
  }) async {
    final d = device;
    if (d == null) return (roomId: null, error: '当前未登录 Hub 服务器');
    try {
      final roomId = await hubApi.createGroup(
        d,
        name: name,
        memberIds: memberIds,
      );
      if (roomId.isNotEmpty) {
        activeRoomId = roomId;
        driveParentId = '';
        driveBreadcrumbs = [];
      }
      await syncHubNow();
      return (roomId: roomId, error: null);
    } catch (e) {
      return (roomId: null, error: e.toString().replaceFirst('Exception: ', ''));
    }
  }

  Future<String?> joinGroupByCode(String code) async {
    final d = device;
    if (d == null) return '当前未登录 Hub 服务器';
    try {
      final roomId = await hubApi.joinGroupByCode(d, code: code);
      if (roomId.isNotEmpty) {
        activeRoomId = roomId;
      }
      await syncHubNow();
      return null;
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  Future<HubGroupDetails> fetchGroupDetails(String roomId) async {
    final d = device;
    if (d == null) {
      return HubGroupDetails(
        roomId: roomId,
        name: activeRoom?.name ?? '演示群聊',
        ownerId: 'me',
        myRole: 'owner',
        members: const [
          HubGroupMember(id: 'me', name: '梁辰', role: 'owner', online: true),
          HubGroupMember(id: 'zhaowh', name: 'zhaowh', role: 'admin', online: true),
          HubGroupMember(id: 'mahaiqing', name: 'mahaiqing', role: 'member', online: true),
        ],
      );
    }
    return hubApi.getGroupMembers(d, roomId: roomId);
  }

  Future<String?> renameGroupChat(String roomId, String name) async {
    final d = device;
    if (d == null) return '当前未登录 Hub 服务器';
    try {
      await hubApi.renameGroup(d, roomId: roomId, name: name);
      await syncHubNow();
      return null;
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  Future<({String? code, String? error})> refreshGroupInviteCode(String roomId) async {
    final d = device;
    if (d == null) return (code: null, error: '当前未登录 Hub 服务器');
    try {
      final code = await hubApi.refreshGroupCode(d, roomId: roomId);
      await syncHubNow();
      return (code: code, error: null);
    } catch (e) {
      return (code: null, error: e.toString().replaceFirst('Exception: ', ''));
    }
  }

  Future<String?> inviteMemberToGroup(String roomId, {String? accountId, String? name}) async {
    final d = device;
    if (d == null) return '当前未登录 Hub 服务器';
    try {
      await hubApi.inviteGroupMember(
        d,
        roomId: roomId,
        accountId: accountId,
        name: name,
      );
      await syncHubNow();
      return null;
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  Future<String?> setGroupAdmin(String roomId, String targetId, bool isAdmin) async {
    final d = device;
    if (d == null) return '当前未登录 Hub 服务器';
    try {
      await hubApi.setGroupAdmin(
        d,
        roomId: roomId,
        targetId: targetId,
        isAdmin: isAdmin,
      );
      await syncHubNow();
      return null;
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  Future<String?> transferGroupOwner(String roomId, String targetId) async {
    final d = device;
    if (d == null) return '当前未登录 Hub 服务器';
    try {
      await hubApi.transferGroupOwner(d, roomId: roomId, targetId: targetId);
      await syncHubNow();
      return null;
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  Future<String?> kickGroupMember(String roomId, String targetId) async {
    final d = device;
    if (d == null) return '当前未登录 Hub 服务器';
    try {
      await hubApi.kickGroupMember(d, roomId: roomId, targetId: targetId);
      await syncHubNow();
      return null;
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  Future<String?> leaveGroupChat(String roomId) async {
    final d = device;
    if (d == null) return '当前未登录 Hub 服务器';
    try {
      await hubApi.leaveGroup(d, roomId: roomId);
      rooms = rooms.where((r) => r.id != roomId).toList();
      if (activeRoomId == roomId) {
        activeRoomId = rooms.isNotEmpty ? rooms.first.id : '';
      }
      notifyListeners();
      await syncHubNow();
      return null;
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  Future<String?> dissolveGroupChat(String roomId) async {
    final d = device;
    if (d == null) return '当前未登录 Hub 服务器';
    try {
      await hubApi.dissolveGroup(d, roomId: roomId);
      rooms = rooms.where((r) => r.id != roomId).toList();
      if (activeRoomId == roomId) {
        activeRoomId = rooms.isNotEmpty ? rooms.first.id : '';
      }
      notifyListeners();
      await syncHubNow();
      return null;
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  Future<String?> saveAttachmentToDrive({
    required String roomId,
    required String attachmentId,
    required String name,
  }) async {
    if (demoMode) return null;
    final d = device;
    if (d == null) return '未登录';
    try {
      await hubApi.driveSaveAttachment(
        d,
        roomId: roomId,
        attachmentId: attachmentId,
        name: name,
        parentId: driveParentId,
      );
      await loadDriveForActiveRoom();
      return null;
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  Future<String?> createDriveFolder(String name) async {
    final clean = name.trim();
    final room = activeRoom;
    if (clean.isEmpty || room == null) return '请输入文件夹名称';
    if (demoMode) {
      driveNodes = [
        HubDriveNode(
          id: 'dir_${DateTime.now().millisecondsSinceEpoch}',
          roomId: room.id,
          parentId: driveParentId,
          name: clean,
          isDir: true,
        ),
        ...driveNodes,
      ];
      notifyListeners();
      return null;
    }
    final d = device;
    if (d == null) return '未登录';
    try {
      await hubApi.driveMkdir(
        d,
        roomId: room.id,
        parentId: driveParentId,
        name: clean,
      );
      await loadDriveForActiveRoom();
      return null;
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  void openDriveFolder(String parentId) {
    driveParentId = parentId;
    notifyListeners();
    loadDriveForActiveRoom();
  }

  Future<String?> uploadBytesToActiveRoom({
    required String fileName,
    required Uint8List bytes,
    bool alsoSaveToDrive = true,
  }) async {
    final room = activeRoom;
    if (room == null) return '请先选择或开启一个聊天会话';
    if (demoMode) {
      final list = _messagesByRoom.putIfAbsent(room.id, () => []);
      final nextSeq = list.isEmpty ? 1 : list.last.seq + 1;
      final id = 'demo_up_${DateTime.now().millisecondsSinceEpoch}';
      final lower = fileName.toLowerCase();
      final isImg = lower.endsWith('.png') ||
          lower.endsWith('.jpg') ||
          lower.endsWith('.jpeg') ||
          lower.endsWith('.webp') ||
          lower.endsWith('.gif');
      if (isImg) imageBytesCache[id] = bytes;
      final meta = HubAttachmentMeta(
        id: id,
        name: fileName,
        size: bytes.length,
        isImage: isImg,
      );
      list.add(HubMail(
        seq: nextSeq,
        from: 'me',
        roomId: room.id,
        sender: '梁辰',
        createdAt: DateTime.now().millisecondsSinceEpoch ~/ 1000,
        kind: isImg ? 'image' : 'file',
        text: jsonEncode(meta.toJson()),
      ));
      notifyListeners();
      return null;
    }
    final d = device;
    if (d == null) return '未登录';
    uploadingFile = true;
    notifyListeners();
    try {
      final meta = await hubApi.uploadAttachmentBytes(
        d,
        roomId: room.id,
        fileName: fileName,
        bytes: bytes,
      );
      if (meta.isImage) {
        imageBytesCache[meta.id] = bytes;
      }
      await hubApi.sendMessage(
        d,
        roomId: room.id,
        kind: meta.isImage ? 'image' : 'file',
        text: jsonEncode(meta.toJson()),
      );
      if (alsoSaveToDrive) {
        try {
          await hubApi.driveSaveAttachment(
            d,
            roomId: room.id,
            attachmentId: meta.id,
            name: meta.name,
            parentId: driveParentId,
          );
        } catch (_) {}
      }
      await syncHubNow();
      await loadDriveForActiveRoom();
      return null;
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    } finally {
      uploadingFile = false;
      notifyListeners();
    }
  }

  Future<void> ensureImageLoaded(String attachmentId) async {
    if (imageBytesCache.containsKey(attachmentId) ||
        _imageFetching.contains(attachmentId)) {
      return;
    }
    final d = device;
    if (d == null) return;
    _imageFetching.add(attachmentId);
    try {
      final bytes =
          await hubApi.fetchAttachmentBytes(d, attachmentId: attachmentId);
      imageBytesCache[attachmentId] = bytes;
      notifyListeners();
    } catch (_) {
    } finally {
      _imageFetching.remove(attachmentId);
    }
  }

  Future<String?> sendHubText(String text) async {
    final clean = text.trim();
    final room = activeRoom;
    if (clean.isEmpty) return null;
    if (room == null) return '请先选择一个聊天会话或好友';
    if (demoMode) {
      final list = _messagesByRoom.putIfAbsent(room.id, () => []);
      final nextSeq = list.isEmpty ? 1 : list.last.seq + 1;
      list.add(HubMail(
        seq: nextSeq,
        from: 'me',
        roomId: room.id,
        sender: '梁辰',
        createdAt: DateTime.now().millisecondsSinceEpoch ~/ 1000,
        kind: 'text',
        text: clean,
      ));
      notifyListeners();
      return null;
    }
    final d = device;
    if (d == null) return '请先登录 Hub 服务器';
    try {
      await hubApi.sendMessage(d, roomId: room.id, text: clean, kind: 'text');
      await syncHubNow();
      return null;
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  Future<String?> sendHubSticker({
    required String id,
    required String label,
  }) async {
    final room = activeRoom;
    if (room == null) return '请先选择一个聊天会话或好友';
    final payload = jsonEncode({'id': id, 'label': label});
    if (demoMode) {
      final list = _messagesByRoom.putIfAbsent(room.id, () => []);
      final nextSeq = list.isEmpty ? 1 : list.last.seq + 1;
      list.add(HubMail(
        seq: nextSeq,
        from: 'me',
        roomId: room.id,
        sender: '梁辰',
        createdAt: DateTime.now().millisecondsSinceEpoch ~/ 1000,
        kind: 'sticker',
        text: payload,
      ));
      notifyListeners();
      return null;
    }
    final d = device;
    if (d == null) return '请先登录 Hub 服务器';
    try {
      await hubApi.sendMessage(
        d,
        roomId: room.id,
        text: payload,
        kind: 'sticker',
      );
      await syncHubNow();
      return null;
    } catch (e) {
      return e.toString().replaceFirst('Exception: ', '');
    }
  }

  Future<void> loadDriveForActiveRoom({String query = ''}) async {
    final room = activeRoom;
    if (room == null) return;
    if (demoMode) {
      notifyListeners();
      return;
    }
    final d = device;
    if (d == null) return;
    driveLoading = true;
    driveError = null;
    notifyListeners();
    try {
      final res = await hubApi.listDriveNodes(
        d,
        roomId: room.id,
        parentId: driveParentId,
        query: query,
      );
      driveBreadcrumbs = res.breadcrumbs;
      driveNodes = res.nodes;
    } catch (e) {
      driveError = e.toString().replaceFirst('Exception: ', '');
    } finally {
      driveLoading = false;
      notifyListeners();
    }
  }

  Future<String?> downloadOrResume({
    required String key,
    required String urlPath,
    required String fileName,
    required int expectedSize,
  }) async {
    final existing = downloads[key];
    if (existing?.phase == HubDownloadPhase.completed &&
        existing?.localPath != null) {
      return existing!.localPath;
    }

    if (demoMode) {
      return _simulateDemoDownload(
        key: key,
        fileName: fileName,
        expectedSize: expectedSize,
      );
    }

    final d = device;
    if (d == null) return null;
    return hubApi.downloadWithResume(
      device: d,
      key: key,
      urlPath: urlPath,
      fileName: fileName,
      expectedSize: expectedSize,
      onProgress: (task) {
        downloads[key] = task;
        notifyListeners();
      },
    );
  }

  final Set<String> _demoPausedKeys = {};

  void pauseDownload(String key) {
    if (demoMode) {
      _demoPausedKeys.add(key);
      final cur = downloads[key];
      if (cur != null) {
        downloads[key] = cur.copyWith(
          phase: HubDownloadPhase.paused,
          bytesPerSec: 0,
          resumed: cur.downloadedBytes > 0,
        );
        notifyListeners();
      }
      return;
    }
    hubApi.pauseDownload(key);
  }

  Future<String?> _simulateDemoDownload({
    required String key,
    required String fileName,
    required int expectedSize,
  }) async {
    _demoPausedKeys.remove(key);
    final total = expectedSize > 0 ? expectedSize : 12 * 1024 * 1024;
    int done = downloads[key]?.downloadedBytes ?? 0;
    final resumed = done > 0;
    final step = (total / 14).round().clamp(128 * 1024, 6 * 1024 * 1024);

    while (done < total) {
      if (_demoPausedKeys.contains(key)) {
        downloads[key] = HubDownloadTask(
          key: key,
          name: fileName,
          totalBytes: total,
          downloadedBytes: done,
          bytesPerSec: 0,
          resumed: true,
          phase: HubDownloadPhase.paused,
        );
        notifyListeners();
        return null;
      }
      await Future<void>.delayed(const Duration(milliseconds: 200));
      done = (done + step).clamp(0, total);
      downloads[key] = HubDownloadTask(
        key: key,
        name: fileName,
        totalBytes: total,
        downloadedBytes: done,
        bytesPerSec: step * 5,
        resumed: resumed,
        phase: HubDownloadPhase.downloading,
      );
      notifyListeners();
    }

    final fakePath = 'demo://$fileName';
    downloads[key] = HubDownloadTask(
      key: key,
      name: fileName,
      totalBytes: total,
      downloadedBytes: total,
      phase: HubDownloadPhase.completed,
      localPath: fakePath,
    );
    notifyListeners();
    return fakePath;
  }

  Future<String> loadMarkdownText(
      String key, String? localPath, String title) async {
    if (hubApi.webTextCache.containsKey(key)) {
      return hubApi.webTextCache[key]!;
    }
    if (demoMarkdownBodies.containsKey(key)) {
      return demoMarkdownBodies[key]!;
    }
    if (!kIsWeb &&
        localPath != null &&
        !localPath.startsWith('demo://') &&
        !localPath.startsWith('web://')) {
      final f = File(localPath);
      if (await f.exists()) {
        return f.readAsString();
      }
    }
    return '''# $title

> 已通过 QuickAgent 内置 Markdown 引擎渲染。

## 说明
- 移动端支持直接解析渲染 `.md / .markdown` 文档。
- `PDF / Word / Excel / PPT` 下载到手机后，一键交由 WPS 或系统默认应用打开。
''';
  }

  void sendAiPrompt(String text) {
    final clean = text.trim();
    if (clean.isEmpty) return;

    if (aiMode == AiWorkMode.remotePc &&
        shareClient.isConnected &&
        liveShareCanControl) {
      shareClient.sendRemoteAction('send', clean);
    }

    // Ensure we always have a real mutable session in `aiSessions`
    AiChatSession session = activeAiSession;
    if (session.id == 'cloud_empty' || session.id == 'remote_empty') {
      final newId = 's_${DateTime.now().microsecondsSinceEpoch}';
      final created = AiChatSession(
        id: newId,
        title: clean.length > 26 ? '${clean.substring(0, 26)}…' : clean,
        workspace: aiMode == AiWorkMode.cloud
            ? activeCloudNode.workspace
            : activeDesktop.workspace,
        model: selectedModel,
        timeLabel: '刚刚',
        mode: aiMode,
        messages: <AiTurnMessage>[],
      );
      aiSessions.insert(0, created);
      if (aiMode == AiWorkMode.cloud) {
        activeCloudSessionId = newId;
      } else {
        activeRemoteSessionId = newId;
      }
      session = created;
    }

    session.messages.add(AiTurnMessage(
      id: 'u_${DateTime.now().microsecondsSinceEpoch}',
      isUser: true,
      text: clean,
      timestamp: DateTime.now(),
    ));
    final isCloud = session.mode == AiWorkMode.cloud;
    final nodeLive = isCloud ? cloudControlLive : remoteControlLive;
    final targetNode = isCloud ? activeCloudNode : activeDesktop;
    if (isCloud) {
      _pendingCloudSwitchTaskId = null;
      _pendingCloudSwitchUntil = null;
      cloudSwitching = false;
      if (nodeLive && device != null) {
        _pendingCloudSendBaseline = _lastCloudStreamSig;
        _pendingCloudSendUntil = DateTime.now().add(const Duration(seconds: 12));
      }
      _lastCloudFingerprint = '';
    } else {
      _pendingSwitchTaskId = null;
      _pendingSwitchUntil = null;
      remoteSwitching = false;
      if (nodeLive && device != null) {
        _pendingRemoteSendBaseline = _lastRemoteStreamSig;
        _pendingRemoteSendUntil = DateTime.now().add(const Duration(seconds: 12));
      }
      _lastRemoteFingerprint = '';
    }
    notifyListeners();

    final permWire = switch (permissionMode) {
      AiPermissionMode.ask => 'ask',
      AiPermissionMode.workspace => 'auto_project',
      AiPermissionMode.full => 'full_auto',
    };

    if (nodeLive && device != null) {
      final pendingId = 'pending_${DateTime.now().microsecondsSinceEpoch}';
      session.messages.add(AiTurnMessage(
        id: pendingId,
        isUser: false,
        text: isCloud
            ? '已发送给 **${targetNode.name}**（工作区 `${targetNode.workspace}`），正在云端执行…'
            : '已发送给 **${targetNode.name}**，正在等待桌面端执行…',
        timestamp: DateTime.now(),
      ));
      notifyListeners();
      hubApi
          .sendRemoteCommand(
            device!,
            nodeId: targetNode.id,
            kind: 'send_prompt',
            payload: {
              'text': clean,
              'model': selectedModel,
              'permission_mode': permWire,
            },
          )
          .then((_) {
        for (final ms in const [500, 1200, 2500, 4500, 7500, 12000]) {
          Future<void>.delayed(Duration(milliseconds: ms), () {
            syncRemoteNodesNow();
          });
        }
      }).catchError((Object err) {
        session.messages.removeWhere((m) => m.id == pendingId);
        session.messages.add(AiTurnMessage(
          id: 'err_${DateTime.now().microsecondsSinceEpoch}',
          isUser: false,
          isError: true,
          text:
              '发送到${isCloud ? "云端服务器" : "电脑端"}失败：${err.toString().replaceFirst('Exception: ', '')}',
          timestamp: DateTime.now(),
        ));
        notifyListeners();
      });
      return;
    }

    if (!demoMode) {
      session.messages.add(AiTurnMessage(
        id: 'err_${DateTime.now().microsecondsSinceEpoch}',
        isUser: false,
        isError: true,
        text: isCloud
            ? '当前云端服务器节点未在线，请确认 122 服务器上的 quickagent-cloud-agent 与 quickagent-cloud-bridge 服务正在运行。'
            : '当前没有在线桌面端，请先确认电脑端 QuickAgent 已登录同一 Hub 服务器。',
        timestamp: DateTime.now(),
      ));
      notifyListeners();
      return;
    }

    Future<void>.delayed(const Duration(milliseconds: 420), () {
      session.messages.add(AiTurnMessage(
        id: 'demo_${DateTime.now().microsecondsSinceEpoch}',
        isUser: false,
        heading: isCloud ? '云端演示回复' : '远程演示回复',
        text: '演示模式已收到：「$clean」',
        timestamp: DateTime.now(),
      ));
      notifyListeners();
    });
  }

  void decideApproval(String msgId, String decision) {
    final msgs = activeAiMessages;
    for (var i = 0; i < msgs.length; i++) {
      final m = msgs[i];
      if (m.id == msgId && m.approval != null) {
        final callId = m.approval!.id;
        msgs[i] = m.copyWith(
          approval: m.approval!.copyWith(decision: decision),
        );
        if (activeModeLive && device != null) {
          final mapped = switch (decision) {
            'once' => 'once',
            'session' => 'project',
            _ => 'deny',
          };
          hubApi.sendRemoteCommand(
            device!,
            nodeId: activeModeNode.id,
            kind: 'decide_approval',
            payload: {'call_id': callId, 'decision': mapped},
          );
        }
        notifyListeners();
        break;
      }
    }
  }

  void connectHubShare(HubShareSummary share) {
    final d = device;
    if (d == null) return;
    shareClient.connect(
      device: d,
      roomId: share.roomId,
      shareId: share.shareId,
    );
    aiMode = AiWorkMode.remotePc;
    bottomTabIndex = 0;
    liveShareStatus = '正在接入 ${share.hostName} 的桌面会话…';
    notifyListeners();
  }

  void _seedInitialAiContent() {
    remoteEditedFiles.addAll(const [
      EditedFileChange(
        path: 'desktop-iced/src/views/hub_media.rs',
        badge: 'rs',
        additions: 54,
        deletions: 6,
        diffLines: [
          DiffHunkLine(DiffLineKind.header, '', '@@ -668,5 +712,7 @@ AttachmentFetched'),
          DiffHunkLine(DiffLineKind.context, '668', '  if open_after {'),
          DiffHunkLine(DiffLineKind.del, '-', '    open_path_in_os(&path);'),
          DiffHunkLine(DiffLineKind.add, '+', '    return self.try_open_in_builtin_studio(&path);'),
          DiffHunkLine(DiffLineKind.context, '670', '  }'),
          DiffHunkLine(DiffLineKind.header, '', '@@ -725,2 +770,5 @@ PauseDownload'),
          DiffHunkLine(DiffLineKind.add, '+', '  A::PauseDownload(id) => {'),
          DiffHunkLine(DiffLineKind.add, '+', '      self.hub_downloads.request_pause(&id);'),
          DiffHunkLine(DiffLineKind.add, '+', '      self.hub_toast("已暂停，支持断点续传");'),
          DiffHunkLine(DiffLineKind.add, '+', '  }'),
        ],
      ),
      EditedFileChange(
        path: 'desktop-iced/src/kernel/hub_drive.rs',
        badge: 'rs',
        additions: 23,
        deletions: 3,
        diffLines: [
          DiffHunkLine(DiffLineKind.header, '', '@@ -184,4 +184,7 @@ fn drive_client'),
          DiffHunkLine(DiffLineKind.context, '184', '  let mut b = reqwest::blocking::Client::builder()'),
          DiffHunkLine(DiffLineKind.context, '185', '      .redirect(Policy::none());'),
          DiffHunkLine(DiffLineKind.add, '+', '  if crate::kernel::hub::should_bypass_proxy(server) {'),
          DiffHunkLine(DiffLineKind.add, '+', '      b = b.no_proxy();'),
          DiffHunkLine(DiffLineKind.add, '+', '  }'),
        ],
      ),
      EditedFileChange(
        path: '.quickagent/blueprint/modules/nes_dd2_track7.js',
        badge: 'js',
        additions: 12,
        deletions: 1,
        diffLines: [
          DiffHunkLine(DiffLineKind.header, '', '@@ -41,3 +41,6 @@ export function trackFrame'),
          DiffHunkLine(DiffLineKind.del, '-', '  return score > 0.7;'),
          DiffHunkLine(DiffLineKind.add, '+', '  const clamped = Math.max(0, Math.min(1, score));'),
          DiffHunkLine(DiffLineKind.add, '+', '  return clamped >= 0.72;'),
        ],
      ),
    ]);

    remoteWorkspaceFiles.addAll(const [
      RemoteWorkspaceFile(
        path: 'desktop-iced/src/views/hub_media.rs',
        badge: 'rs',
        lines: [
          '// 统一使用内置工作台打开常用办公与文档格式',
          'pub fn try_open_in_builtin_studio(&mut self, path: &Path) -> Task<Message> {',
          '    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();',
          '    match ext.as_str() {',
          '        "pdf" => self.enter_pdf_studio(path),',
          '        "docx" => self.enter_word_studio(path),',
          '        "md" | "markdown" => self.enter_markdown_studio(path),',
          '        "pptx" => self.enter_ppt_studio(path),',
          '        "xlsx" => self.enter_excel_studio(path),',
          '        _ => self.reveal_or_open_in_os(path),',
          '    }',
          '}',
        ],
      ),
      RemoteWorkspaceFile(
        path: 'desktop-iced/src/kernel/hub_drive.rs',
        badge: 'rs',
        lines: [
          'fn drive_client(server: &str, timeout_secs: u64) -> Result<Client, String> {',
          '    let mut b = reqwest::blocking::Client::builder()',
          '        .redirect(reqwest::redirect::Policy::none())',
          '        .connect_timeout(Duration::from_secs(12))',
          '        .timeout(Duration::from_secs(timeout_secs));',
          '    if crate::kernel::hub::should_bypass_proxy(server) {',
          '        b = b.no_proxy();',
          '    }',
          '    b.build().map_err(|e| format!("初始化云盘客户端失败：{e}"))',
          '}',
        ],
      ),
      RemoteWorkspaceFile(
        path: 'AGENTS.md',
        badge: 'md',
        lines: [
          '# QuickAgent 项目规范',
          '- 桌面端默认在 desktop-iced/ 开发与验收。',
          '- 移动端位于 mobile-flutter/，复刻 Pure-Paper 视觉与真实 2.5D 图标。',
          '- 跨平台路径需统一剥离 Windows \\\\?\\ 前缀并归一化分隔符。',
        ],
      ),
    ]);

    aiSessions.addAll([
      AiChatSession(
        id: 'cloud_1',
        title: '今天到这吧，写个交接报告存成 MD',
        workspace: '云端工作区',
        model: 'gpt-6.3-astra',
        timeLabel: '刚刚',
        mode: AiWorkMode.cloud,
        messages: [
          AiTurnMessage(
            id: 'c_u1',
            isUser: true,
            text: '今天到这吧，写个交接报告整理成 MD，方便我手机上看',
            timestamp: DateTime.now().subtract(const Duration(minutes: 6)),
          ),
          AiTurnMessage(
            id: 'c_a1',
            isUser: false,
            heading: '验证结果',
            text: '全部核心检查均已通过，交接报告已生成 Markdown 文档，可直接点击下方链接在手机内置阅读器中查看。',
            bullets: const [
              'cargo build --release --locked — 通过。',
              'Python 全部相关脚本 py_compile — 通过。',
              '8 组分轮回归测试 — 全部通过，工作区 clean。',
            ],
            fileLinks: const [
              AiBulletLink(
                badge: 'py',
                title: 'verify.py',
                subtitle: '4 个文件、24 个评估局通过',
              ),
              AiBulletLink(
                badge: 'md',
                title: '第 16-22 轮交接文档.md',
                subtitle: '内置解析阅读',
                markdownContent: '''# 第 16-22 轮交接文档

> 生成自 QuickAgent · 移动端内置 Markdown 引擎渲染

## 一、本轮完成项
- [x] Hub 聊天与群云盘实时下载进度条 + 暂停/断点续传
- [x] 桌面端内置打开 Word / MD / PPT / Excel / PDF
- [x] 192.168.99.122 OpenVPN 局域网部署并同步 4 个账号
- [x] Flutter 移动端无边框纸面风格工程落地

## 二、核心接口速览
```http
POST /agent/hub/v2/login
POST /agent/hub/v2/sync
GET  /agent/hub/v2/attachments/:id   # Range: bytes=N-
WS   /agent/hub/v2/shares/:room/join/:share_id
```
''',
              ),
            ],
            durationLabel: '耗时 1m 12s',
            timestamp: DateTime.now().subtract(const Duration(minutes: 5)),
          ),
        ],
      ),
      AiChatSession(
        id: 'cloud_2',
        title: 'QuickAgent App 架构方案整理',
        workspace: '云端工作区',
        model: 'gemini-3.1-pro',
        timeLabel: '昨天',
        mode: AiWorkMode.cloud,
        messages: [],
      ),
      AiChatSession(
        id: 'remote_1',
        title: '拉取远程代码，修好 Hub 下载暂停续传',
        workspace: 'codex-workspace-mcp',
        model: 'gpt-6.3-astra',
        timeLabel: '4 分钟前',
        mode: AiWorkMode.remotePc,
        messages: [
          AiTurnMessage(
            id: 'r_u1',
            isUser: true,
            text: '拉取一下最新代码，修好 Hub 下载暂停续传并推送到 master',
            timestamp: DateTime.now().subtract(const Duration(minutes: 4)),
          ),
          AiTurnMessage(
            id: 'r_a1',
            isUser: false,
            heading: 'Win11 台式机已完成代码修改',
            text: '已通过 25/25 项 Hub 单测，改动文件汇总如下（点任意文件可打开单栏 Diff 审阅）：',
            editedFiles: List<EditedFileChange>.from(remoteEditedFiles),
            approval: const PendingCommandApproval(
              id: 'appr_1',
              machineName: 'Win11 台式机',
              command: 'git push origin master',
              reason: '推送 15 个已验证文件的提交到远程仓库',
            ),
            durationLabel: '耗时 42s',
            timestamp: DateTime.now().subtract(const Duration(minutes: 3)),
          ),
        ],
      ),
      AiChatSession(
        id: 'remote_2',
        title: '分析一下这块为何一直 71%',
        workspace: 'bert-simple',
        model: 'gemini-3.1-pro',
        timeLabel: '2 天前',
        mode: AiWorkMode.remotePc,
        messages: [],
      ),
      AiChatSession(
        id: 'remote_3',
        title: '先把 gemini 的模型信息补全…',
        workspace: 'bert-simple',
        model: 'gpt-6.3-astra',
        timeLabel: '3 天前',
        mode: AiWorkMode.remotePc,
        messages: [],
      ),
    ]);

    activeCloudSessionId = 'cloud_1';
    activeRemoteSessionId = 'remote_1';
  }

  void _seedDemoHubData() {
    rooms = const [
      HubRoom(
        id: 'drv_demo_private',
        name: '我的私密云盘',
        kind: 'meeting',
        online: true,
        members: 1,
        isPrivateDrive: true,
      ),
      HubRoom(
        id: 'room_demo_team',
        name: 'QuickAgent 研发群',
        kind: 'group',
        online: true,
        members: 4,
      ),
      HubRoom(
        id: 'dm_demo_zhaowh',
        name: 'zhaowh',
        kind: 'dm',
        online: true,
        members: 2,
      ),
    ];
    activeRoomId = 'drv_demo_private';
    meAvatar = 'preset:av_cat';
    userAvatars = const {
      'zhaowh': 'preset:av_owl',
      'mahaiqing': 'preset:av_fox',
      'zhangdt': 'preset:av_shiba',
      'me': 'preset:av_cat',
    };
    onlineUsers = const [
      HubDirectoryUser(
        id: 'zhaowh',
        name: 'zhaowh',
        online: true,
        relation: 'friend',
        roomId: 'dm_demo_zhaowh',
      ),
      HubDirectoryUser(
        id: 'mahaiqing',
        name: 'mahaiqing',
        online: true,
        relation: 'none',
      ),
      HubDirectoryUser(
        id: 'zhangdt',
        name: 'zhangdt',
        online: false,
        relation: 'none',
      ),
    ];
    directoryResults = List<HubDirectoryUser>.from(onlineUsers);

    final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
    _messagesByRoom['drv_demo_private'] = [
      HubMail(
        seq: 1,
        from: 'me',
        roomId: 'drv_demo_private',
        sender: '梁辰',
        createdAt: now - 3600,
        kind: 'file',
        text: '{"id":"demo_pdf_1","name":"资治通鉴经典故事.pdf","mime":"application/pdf","size":87765811,"is_image":false}',
      ),
      HubMail(
        seq: 2,
        from: 'me',
        roomId: 'drv_demo_private',
        sender: '梁辰',
        createdAt: now - 1800,
        kind: 'file',
        text: '{"id":"demo_ppt_1","name":"Q4产品汇报.pptx","mime":"application/vnd.ms-powerpoint","size":13002342,"is_image":false}',
      ),
      HubMail(
        seq: 3,
        from: 'zhaowh',
        roomId: 'drv_demo_private',
        sender: 'zhaowh',
        createdAt: now - 900,
        kind: 'file',
        text: '{"id":"demo_md_1","name":"Flutter架构设计.md","mime":"text/markdown","size":28672,"is_image":false}',
      ),
    ];

    _messagesByRoom['room_demo_team'] = [
      HubMail(
        seq: 10,
        from: 'zhaowh',
        roomId: 'room_demo_team',
        sender: 'zhaowh',
        createdAt: now - 1200,
        kind: 'chat',
        text: '192.168.99.122 内网 Hub 服务已经起来了，OpenVPN 连上就能直接登录。',
      ),
      HubMail(
        seq: 11,
        from: 'me',
        roomId: 'room_demo_team',
        sender: '梁辰',
        createdAt: now - 600,
        kind: 'chat',
        text: '收到，手机 Flutter 端也已经支持记住多服务器密码并自动绕过代理。',
      ),
    ];

    driveNodes = const [
      HubDriveNode(
        id: 'demo_md_1',
        roomId: 'drv_demo_private',
        name: 'Flutter架构设计.md',
        size: 28672,
        uploaderName: 'zhaowh',
      ),
      HubDriveNode(
        id: 'demo_pdf_1',
        roomId: 'drv_demo_private',
        name: '资治通鉴经典故事.pdf',
        size: 87765811,
        uploaderName: '梁辰',
      ),
      HubDriveNode(
        id: 'demo_word_1',
        roomId: 'drv_demo_private',
        name: '2026接口对接说明.docx',
        size: 1887436,
        uploaderName: '梁辰',
      ),
      HubDriveNode(
        id: 'demo_xlsx_1',
        roomId: 'drv_demo_private',
        name: '服务器资源台账.xlsx',
        size: 655360,
        uploaderName: 'mahaiqing',
      ),
      HubDriveNode(
        id: 'demo_ppt_1',
        roomId: 'drv_demo_private',
        name: 'Q4产品汇报.pptx',
        size: 13002342,
        uploaderName: '梁辰',
      ),
    ];

    downloads['demo_pdf_1'] = const HubDownloadTask(
      key: 'demo_pdf_1',
      name: '资治通鉴经典故事.pdf',
      totalBytes: 87765811,
      downloadedBytes: 36861640,
      resumed: true,
      phase: HubDownloadPhase.paused,
    );
    downloads['demo_ppt_1'] = const HubDownloadTask(
      key: 'demo_ppt_1',
      name: 'Q4产品汇报.pptx',
      totalBytes: 13002342,
      downloadedBytes: 13002342,
      phase: HubDownloadPhase.completed,
      localPath: 'demo://Q4产品汇报.pptx',
    );
    downloads['demo_md_1'] = const HubDownloadTask(
      key: 'demo_md_1',
      name: 'Flutter架构设计.md',
      totalBytes: 28672,
      downloadedBytes: 28672,
      phase: HubDownloadPhase.completed,
      localPath: 'demo://Flutter架构设计.md',
    );

    demoMarkdownBodies['demo_md_1'] = '''# QuickAgent Flutter 移动端架构设计

> 仅内置 Markdown 解析渲染；PDF / Word / Excel / PPT 下载后交由手机已安装的外部应用（如 WPS、系统预览）打开。

## 1. 底部三 Tab 精简结构
- **AI 工作**：左上角抽屉看历史会话与工作区，底部一键切换 `云端` 与 `远程电脑`
- **Hub**：聊天消息与群/私密云盘合一，支持暂停与 HTTP `Range` 断点续传
- **我的**：无边框纸面清爽风，纯靠阴影区分层次，支持三套纸色主题切换
''';
  }

  @override
  void dispose() {
    _syncTimer?.cancel();
    shareClient.disconnect();
    gameSession.dispose();
    super.dispose();
  }
}
