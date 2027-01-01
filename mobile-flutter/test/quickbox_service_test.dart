import 'dart:convert';
import 'package:flutter_test/flutter_test.dart';

import 'package:quickagent_mobile/services/quickbox_service.dart';

void main() {
  test('parses VLESS Reality URI and generates sing-box 1.13 local proxy config', () {
    const uri =
        'vless://11111111-2222-3333-4444-555555555555@anql.top:41201'
        '?encryption=none&flow=xtls-rprx-vision&security=reality'
        '&sni=www.apple.com&fp=chrome&pbk=TEST_PUBKEY&sid=abcd1234'
        '&type=tcp#QuickAgent-122';

    final ep = VlessEndpoint.tryParse(uri);
    expect(ep, isNotNull);
    expect(ep!.host, 'anql.top');
    expect(ep.port, 41201);
    expect(ep.isReality, isTrue);
    expect(ep.flow, 'xtls-rprx-vision');
    expect(ep.sni, 'www.apple.com');
    expect(ep.publicKey, 'TEST_PUBKEY');
    expect(ep.shortId, 'abcd1234');
    expect(ep.displayLabel, 'QuickAgent-122');

    final cfg = ep.toSingBoxConfig(localPort: 17890);
    final inbounds = cfg['inbounds'] as List;
    expect(inbounds.first['type'], 'mixed');
    expect(inbounds.first['listen'], '127.0.0.1');
    expect(inbounds.first['listen_port'], 17890);

    final outbound = (cfg['outbounds'] as List).first as Map<String, dynamic>;
    expect(outbound['type'], 'vless');
    expect(outbound['server'], 'anql.top');
    expect(outbound['server_port'], 41201);
    expect(outbound['tls']['reality']['public_key'], 'TEST_PUBKEY');
  });

  test('supports qb:// base64 wrapped VLESS URI', () {
    const raw =
        'vless://aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee@1.2.3.4:38443?security=reality&pbk=PK#LA';
    final qb = 'qb://${base64Encode(utf8.encode(raw))}';
    final ep = VlessEndpoint.tryParse(qb);
    expect(ep, isNotNull);
    expect(ep!.host, '1.2.3.4');
    expect(ep.port, 38443);
    expect(ep.displayLabel, 'LA');
  });
}
