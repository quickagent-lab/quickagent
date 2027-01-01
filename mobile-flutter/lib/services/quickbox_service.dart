import 'dart:async';
import 'dart:convert';
import 'dart:io' as io;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:http/http.dart' as http;

/// Parsed VLESS + Reality / TLS endpoint configuration (compatible with Desktop QuickBox).
class VlessEndpoint {
  final String rawUri;
  final String uuid;
  final String host;
  final int port;
  final String security; // reality | tls | none
  final String flow;
  final String sni;
  final String fingerprint;
  final String publicKey;
  final String shortId;
  final String network; // tcp | ws | grpc
  final String remark;

  const VlessEndpoint({
    required this.rawUri,
    required this.uuid,
    required this.host,
    required this.port,
    required this.security,
    required this.flow,
    required this.sni,
    required this.fingerprint,
    required this.publicKey,
    required this.shortId,
    required this.network,
    required this.remark,
  });

  bool get isReality => security.toLowerCase() == 'reality';

  String get displayLabel =>
      remark.isNotEmpty ? remark : '$host:$port';

  String get protocolBadge =>
      isReality ? 'VLESS · Reality' : 'VLESS · ${security.toUpperCase()}';

  /// Parses `vless://...` or `qb://...` (base64-wrapped vless) links.
  static VlessEndpoint? tryParse(String input) {
    var trimmed = input.trim();
    if (trimmed.isEmpty) return null;
    if (trimmed.startsWith('qb://')) {
      final payload = trimmed.substring(5).trim();
      try {
        final decoded = utf8.decode(base64Decode(base64.normalize(payload)));
        if (decoded.startsWith('vless://')) {
          trimmed = decoded.trim();
        }
      } catch (_) {
        return null;
      }
    }
    if (!trimmed.startsWith('vless://')) return null;

    final uri = Uri.tryParse(trimmed);
    if (uri == null || uri.userInfo.isEmpty || uri.host.isEmpty) {
      return null;
    }
    final qp = uri.queryParameters;
    final security = (qp['security'] ?? 'none').trim();
    final port = uri.hasPort ? uri.port : 443;
    final remark = uri.fragment.isNotEmpty
        ? Uri.decodeComponent(uri.fragment)
        : '${uri.host}:$port';

    return VlessEndpoint(
      rawUri: trimmed,
      uuid: uri.userInfo.trim(),
      host: uri.host.trim(),
      port: port,
      security: security.isEmpty ? 'none' : security,
      flow: (qp['flow'] ?? '').trim(),
      sni: (qp['sni'] ?? uri.host).trim(),
      fingerprint: (qp['fp'] ?? 'chrome').trim(),
      publicKey: (qp['pbk'] ?? '').trim(),
      shortId: (qp['sid'] ?? '').trim(),
      network: (qp['type'] ?? 'tcp').trim(),
      remark: remark,
    );
  }

  /// Generates a minimal sing-box 1.13/1.14+ client config using an app-local mixed
  /// HTTP/SOCKS5 inbound (`127.0.0.1:<localPort>`) so it never hijacks or
  /// conflicts with the phone's system VPN.
  ///
  /// Includes explicit UDP DNS servers (`223.5.5.5` / `119.29.29.29`) and accepts
  /// an optional pre-resolved [resolvedServerIp] because Android has no `/etc/resolv.conf`.
  Map<String, dynamic> toSingBoxConfig({
    int localPort = 17890,
    String? resolvedServerIp,
  }) {
    final dialServer =
        (resolvedServerIp != null && resolvedServerIp.isNotEmpty)
            ? resolvedServerIp
            : host;
    final outbound = <String, dynamic>{
      'type': 'vless',
      'tag': 'vless-out',
      'server': dialServer,
      'server_port': port,
      'uuid': uuid,
      'domain_resolver': 'dns-ali',
    };
    if (flow.isNotEmpty) {
      outbound['flow'] = flow;
    }
    if (isReality || security.toLowerCase() == 'tls') {
      final tls = <String, dynamic>{
        'enabled': true,
        'server_name': sni.isNotEmpty ? sni : host,
        'utls': {
          'enabled': true,
          'fingerprint': fingerprint.isNotEmpty ? fingerprint : 'chrome',
        },
      };
      if (isReality) {
        tls['reality'] = {
          'enabled': true,
          'public_key': publicKey,
          'short_id': shortId,
        };
      }
      outbound['tls'] = tls;
    }

    return {
      'log': {'level': 'info'},
      'dns': {
        'servers': [
          {'tag': 'dns-ali', 'type': 'udp', 'server': '223.5.5.5'},
          {'tag': 'dns-dnspod', 'type': 'udp', 'server': '119.29.29.29'},
        ],
        'final': 'dns-ali',
      },
      'inbounds': [
        {
          'type': 'mixed',
          'tag': 'quickbox-local',
          'listen': '127.0.0.1',
          'listen_port': localPort,
        },
      ],
      'outbounds': [
        outbound,
        {'type': 'direct', 'tag': 'direct', 'domain_resolver': 'dns-ali'},
      ],
      'route': {
        'default_domain_resolver': 'dns-ali',
        'rules': [
          {
            'ip_cidr': ['10.254.0.0/16', '192.168.99.0/24'],
            'action': 'route',
            'outbound': 'vless-out',
          },
        ],
        'final': 'vless-out',
      },
    };
  }
}

enum QuickBoxStatus { disconnected, connecting, connected, error }

class QuickBoxSnapshot {
  final QuickBoxStatus status;
  final int? localProxyPort;
  final VlessEndpoint? endpoint;
  final String engine; // native-singbox | web-bridge | external-quickbox
  final String message;

  const QuickBoxSnapshot({
    this.status = QuickBoxStatus.disconnected,
    this.localProxyPort,
    this.endpoint,
    this.engine = '',
    this.message = '',
  });

  bool get isConnected =>
      status == QuickBoxStatus.connected && localProxyPort != null;
}

/// App-local QuickBox tunnel manager:
/// - Android / iOS: starts bundled in-app sing-box via MethodChannel (no VpnService conflict).
/// - Local Web preview: bridges to preview_server.py `/_quickbox/*` (spawns local sing-box
///   or reuses Desktop QuickBox on 127.0.0.1:10808).
class QuickBoxService {
  static const _channel = MethodChannel('com.quickagent.mobile/quickbox');
  static const int defaultLocalPort = 17890;

  QuickBoxSnapshot snapshot = const QuickBoxSnapshot();

  Future<QuickBoxSnapshot> connect(String vlessUri) async {
    final parsed = VlessEndpoint.tryParse(vlessUri);
    if (parsed == null) {
      snapshot = const QuickBoxSnapshot(
        status: QuickBoxStatus.error,
        message: 'VLESS 链接格式无效（需要 vless://... 或 qb://...）',
      );
      return snapshot;
    }

    // On native Android/iOS, pre-resolve server hostname via OS DNS (5G/WiFi)
    // because Android has no /etc/resolv.conf for pure-Go DNS fallback.
    String? resolvedIp;
    if (!kIsWeb) {
      try {
        final addrs = await io.InternetAddress.lookup(parsed.host)
            .timeout(const Duration(seconds: 4));
        final ipv4 = addrs
            .where((a) => a.type == io.InternetAddressType.IPv4)
            .toList();
        if (ipv4.isNotEmpty) {
          resolvedIp = ipv4.first.address;
        } else if (addrs.isNotEmpty) {
          resolvedIp = addrs.first.address;
        }
      } catch (_) {}
    }

    final cfgJson = jsonEncode(
      parsed.toSingBoxConfig(
        localPort: defaultLocalPort,
        resolvedServerIp: resolvedIp,
      ),
    );

    if (kIsWeb) {
      return _connectWebBridge(parsed, cfgJson);
    }
    return _connectNative(parsed, cfgJson);
  }

  Future<QuickBoxSnapshot> disconnect() async {
    if (kIsWeb) {
      if (Uri.base.host == '127.0.0.1' || Uri.base.host == 'localhost') {
        try {
          final uri = Uri(
            scheme: Uri.base.scheme,
            host: Uri.base.host,
            port: Uri.base.hasPort ? Uri.base.port : null,
            path: '/_quickbox/disconnect',
          );
          await http.post(uri).timeout(const Duration(seconds: 4));
        } catch (_) {}
      }
    } else {
      try {
        await _channel.invokeMethod('stop');
      } catch (_) {}
    }
    snapshot = const QuickBoxSnapshot(status: QuickBoxStatus.disconnected);
    return snapshot;
  }

  Future<QuickBoxSnapshot> _connectNative(
    VlessEndpoint parsed,
    String cfgJson,
  ) async {
    try {
      final res = await _channel.invokeMapMethod<String, dynamic>('start', {
        'config': cfgJson,
        'port': defaultLocalPort,
      });
      final ok = res?['ok'] == true;
      final port = (res?['port'] as num?)?.toInt() ?? defaultLocalPort;
      if (ok) {
        snapshot = QuickBoxSnapshot(
          status: QuickBoxStatus.connected,
          localProxyPort: port,
          endpoint: parsed,
          engine: res?['engine']?.toString() ?? 'native-singbox',
          message: '${parsed.protocolBadge} 已加密连接',
        );
        return snapshot;
      }
      snapshot = QuickBoxSnapshot(
        status: QuickBoxStatus.error,
        endpoint: parsed,
        message: res?['error']?.toString() ?? 'QuickBox 内核启动失败',
      );
      return snapshot;
    } on MissingPluginException {
      snapshot = QuickBoxSnapshot(
        status: QuickBoxStatus.error,
        endpoint: parsed,
        message: '当前平台未内置 sing-box 原生库，请打包 Android APK 或开启桌面 QuickBox',
      );
      return snapshot;
    } catch (e) {
      snapshot = QuickBoxSnapshot(
        status: QuickBoxStatus.error,
        endpoint: parsed,
        message: 'QuickBox 启动失败：$e',
      );
      return snapshot;
    }
  }

  Future<QuickBoxSnapshot> _connectWebBridge(
    VlessEndpoint parsed,
    String cfgJson,
  ) async {
    if (Uri.base.host != '127.0.0.1' && Uri.base.host != 'localhost') {
      snapshot = QuickBoxSnapshot(
        status: QuickBoxStatus.error,
        endpoint: parsed,
        message: '浏览器纯静态模式无法启动本地 VLESS 内核，请使用手机 App 或本地预览服务',
      );
      return snapshot;
    }
    try {
      final uri = Uri(
        scheme: Uri.base.scheme,
        host: Uri.base.host,
        port: Uri.base.hasPort ? Uri.base.port : null,
        path: '/_quickbox/connect',
      );
      final resp = await http
          .post(
            uri,
            headers: const {'Content-Type': 'application/json'},
            body: jsonEncode({
              'uri': parsed.rawUri,
              'config': jsonDecode(cfgJson),
              'port': defaultLocalPort,
            }),
          )
          .timeout(const Duration(seconds: 10));
      final data = jsonDecode(utf8.decode(resp.bodyBytes));
      if (resp.statusCode == 200 && data is Map && data['ok'] == true) {
        final port = (data['port'] as num?)?.toInt() ?? defaultLocalPort;
        final engine = data['engine']?.toString() ?? 'web-bridge';
        snapshot = QuickBoxSnapshot(
          status: QuickBoxStatus.connected,
          localProxyPort: port,
          endpoint: parsed,
          engine: engine,
          message: data['message']?.toString() ??
              '${parsed.protocolBadge} 已加密连接',
        );
        return snapshot;
      }
      final err = (data is Map ? data['error']?.toString() : null) ??
          'QuickBox 通道连接失败（HTTP ${resp.statusCode}）';
      snapshot = QuickBoxSnapshot(
        status: QuickBoxStatus.error,
        endpoint: parsed,
        message: err,
      );
      return snapshot;
    } catch (e) {
      snapshot = QuickBoxSnapshot(
        status: QuickBoxStatus.error,
        endpoint: parsed,
        message: '无法连接本地 QuickBox 桥接：$e',
      );
      return snapshot;
    }
  }
}
