import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:web_socket_channel/io.dart';
import 'package:web_socket_channel/web_socket_channel.dart';

import '../models/hub_models.dart';

/// Guest WebSocket relay client mirroring desktop-iced/src/kernel/hub_share.rs::GuestShareConn.
/// Connects to `/agent/hub/v2/shares/{room}/join/{share_id}` with Bearer auth.
class HubShareGuestClient {
  WebSocketChannel? _channel;
  StreamSubscription? _sub;

  final void Function(HubShareSnapshot snapshot)? onSnapshot;
  final void Function(String status, bool canControl)? onStatus;
  final void Function(String reason)? onClosed;

  HubShareGuestClient({this.onSnapshot, this.onStatus, this.onClosed});

  bool get isConnected => _channel != null;

  void connect({
    required HubDevice device,
    required String roomId,
    required String shareId,
  }) {
    disconnect();
    final httpUri = Uri.parse(device.server);
    final wsScheme = httpUri.scheme == 'https' ? 'wss' : 'ws';
    final wsUri = Uri(
      scheme: wsScheme,
      host: httpUri.host,
      port: httpUri.hasPort ? httpUri.port : null,
      pathSegments: ['agent', 'hub', 'v2', 'shares', roomId, 'join', shareId],
    );

    try {
      if (kIsWeb) {
        _channel = WebSocketChannel.connect(
          wsUri.replace(queryParameters: {'token': device.token}),
        );
      } else {
        _channel = IOWebSocketChannel.connect(
          wsUri,
          headers: {'Authorization': 'Bearer ${device.token}'},
          connectTimeout: const Duration(seconds: 10),
        );
      }
      _sub = _channel!.stream.listen(
        (raw) {
          if (raw is! String) return;
          try {
            final map = jsonDecode(raw);
            if (map is! Map<String, dynamic>) return;
            final type = map['type'] as String? ?? '';
            switch (type) {
              case 'ready':
                final canControl = map['can_control'] as bool? ??
                    (map['mode'] == 'control');
                onStatus?.call('已接入桌面实时共享', canControl);
              case 'snapshot':
                onSnapshot?.call(HubShareSnapshot.fromJson(map));
              case 'control_updated':
                final canControl = map['can_control'] as bool? ?? false;
                onStatus?.call(
                  canControl ? '已获得远程控制权' : '当前为只读观摩模式',
                  canControl,
                );
              case 'ended':
                onClosed?.call(map['reason'] as String? ?? '桌面共享已结束');
                disconnect();
            }
          } catch (_) {}
        },
        onError: (_) {
          onClosed?.call('远程共享连接中断');
          disconnect();
        },
        onDone: () {
          onClosed?.call('已断开远程桌面连接');
          disconnect();
        },
      );
    } catch (e) {
      onClosed?.call('无法连接远程共享：$e');
    }
  }

  void requestControl() {
    _send({'type': 'request_control'});
  }

  void sendRemoteAction(String action, String text) {
    final reqId = 'm_${DateTime.now().millisecondsSinceEpoch}';
    _send({
      'type': 'action',
      'req_id': reqId,
      'action': action,
      'text': text,
    });
  }

  void _send(Map<String, dynamic> payload) {
    try {
      _channel?.sink.add(jsonEncode(payload));
    } catch (_) {}
  }

  void disconnect() {
    _sub?.cancel();
    _sub = null;
    try {
      _channel?.sink.close();
    } catch (_) {}
    _channel = null;
  }
}
