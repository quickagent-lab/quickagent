enum AiWorkMode { cloud, remotePc }

enum AiPermissionMode {
  ask,
  workspace,
  full;

  String get label => switch (this) {
        AiPermissionMode.ask => '执行前询问',
        AiPermissionMode.workspace => '工作区自动',
        AiPermissionMode.full => '完全权限',
      };

  bool get isDangerous => this == AiPermissionMode.full;
}

class AiBulletLink {
  final String badge; // file name or extension for desktop-iced material-icons SVG
  final String title;
  final String subtitle;
  final String? markdownContent;

  const AiBulletLink({
    required this.badge,
    required this.title,
    this.subtitle = '',
    this.markdownContent,
  });
}

class EditedFileChange {
  final String path;
  final String badge;
  final int additions;
  final int deletions;
  final List<DiffHunkLine> diffLines;

  const EditedFileChange({
    required this.path,
    required this.badge,
    required this.additions,
    required this.deletions,
    this.diffLines = const [],
  });

  String get fileName {
    final i = path.lastIndexOf('/');
    return i >= 0 ? path.substring(i + 1) : path;
  }
}

enum DiffLineKind { header, context, add, del }

class DiffHunkLine {
  final DiffLineKind kind;
  final String lineNo;
  final String text;

  const DiffHunkLine(this.kind, this.lineNo, this.text);
}

class PendingCommandApproval {
  final String id;
  final String machineName;
  final String command;
  final String reason;
  final String? decision; // null | once | session | denied

  const PendingCommandApproval({
    required this.id,
    required this.machineName,
    required this.command,
    this.reason = '',
    this.decision,
  });

  PendingCommandApproval copyWith({String? decision}) => PendingCommandApproval(
        id: id,
        machineName: machineName,
        command: command,
        reason: reason,
        decision: decision,
      );
}

class TaskPlanStep {
  final String id;
  final String title;
  final String status; // done | in_progress | pending | blocked | skipped
  final String note;
  final List<TaskPlanStep> substeps;

  const TaskPlanStep({
    this.id = '',
    required this.title,
    this.status = 'pending',
    this.note = '',
    this.substeps = const [],
  });

  bool get isDone => status == 'done' || status == 'completed';
  bool get isInProgress => status == 'in_progress' || status == 'running';
  bool get isBlocked => status == 'blocked' || status == 'failed' || status == 'error';
}

class AiTurnMessage {
  final String id;
  final bool isUser;
  final bool isTool;
  final bool isError;
  final String status;
  final String text;
  final String? rawPayload;
  final String? heading;
  final List<String> bullets;
  final List<AiBulletLink> fileLinks;
  final List<EditedFileChange> editedFiles;
  final String? durationLabel;
  final PendingCommandApproval? approval;
  final DateTime timestamp;

  const AiTurnMessage({
    required this.id,
    required this.isUser,
    this.isTool = false,
    this.isError = false,
    this.status = '',
    required this.text,
    this.rawPayload,
    this.heading,
    this.bullets = const [],
    this.fileLinks = const [],
    this.editedFiles = const [],
    this.durationLabel,
    this.approval,
    required this.timestamp,
  });

  AiTurnMessage copyWith({PendingCommandApproval? approval}) => AiTurnMessage(
        id: id,
        isUser: isUser,
        isTool: isTool,
        isError: isError,
        status: status,
        text: text,
        rawPayload: rawPayload,
        heading: heading,
        bullets: bullets,
        fileLinks: fileLinks,
        editedFiles: editedFiles,
        durationLabel: durationLabel,
        approval: approval ?? this.approval,
        timestamp: timestamp,
      );
}

class AiChatSession {
  final String id;
  final String title;
  final String workspace;
  final String model;
  final String timeLabel;
  final AiWorkMode mode;
  final List<AiTurnMessage> messages;

  const AiChatSession({
    required this.id,
    required this.title,
    required this.workspace,
    required this.model,
    required this.timeLabel,
    required this.mode,
    required this.messages,
  });
}

class RemoteWorkspaceFile {
  final String path;
  final String badge;
  final List<String> lines;

  const RemoteWorkspaceFile({
    required this.path,
    required this.badge,
    required this.lines,
  });

  String get fileName {
    final i = path.lastIndexOf('/');
    return i >= 0 ? path.substring(i + 1) : path;
  }
}

class CloudWorkspaceInfo {
  final String name;
  final String path;
  final bool isGit;
  final int updatedMs;

  const CloudWorkspaceInfo({
    required this.name,
    required this.path,
    this.isGit = false,
    this.updatedMs = 0,
  });

  factory CloudWorkspaceInfo.fromJson(Map<String, dynamic> j) =>
      CloudWorkspaceInfo(
        name: j['name']?.toString() ?? '',
        path: j['path']?.toString() ?? '',
        isGit: j['is_git'] == true,
        updatedMs: (j['updated_ms'] as num?)?.toInt() ?? 0,
      );
}

class RemoteDesktopNode {
  final String id;
  final String nodeKind; // 'desktop' | 'cloud'
  final String name;
  final String workspace;
  final String workspaceRoot;
  final bool online;
  final int latencyMs;
  final String? shareRoomId;
  final String? shareId;
  final List<CloudWorkspaceInfo> workspaces;

  const RemoteDesktopNode({
    required this.id,
    this.nodeKind = 'desktop',
    required this.name,
    required this.workspace,
    this.workspaceRoot = '',
    this.online = true,
    this.latencyMs = 14,
    this.shareRoomId,
    this.shareId,
    this.workspaces = const [],
  });

  bool get isCloud => nodeKind == 'cloud';
}
