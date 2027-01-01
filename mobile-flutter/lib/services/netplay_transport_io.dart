import 'dart:async';
import 'dart:io';
import 'dart:typed_data';

import 'hub_client.dart';

const int kPktVideoRgb24Deflate = 0x01;
const int kPktAudioPcm16 = 0x02;

class DecodedNetplayFrame {
  final int seq;
  final int width;
  final int height;
  final Uint8List rgba;
  const DecodedNetplayFrame(this.seq, this.width, this.height, this.rgba);
}

class DecodedNetplayAudio {
  final int sampleRate;
  final Uint8List pcmBytes;
  const DecodedNetplayAudio(this.sampleRate, this.pcmBytes);
}

class NetplaySocketHandle {
  final WebSocket _ws;
  final HttpClient _client;
  bool _closed = false;

  NetplaySocketHandle(this._ws, this._client);

  void sendText(String text) {
    if (_closed || _ws.readyState != WebSocket.open) return;
    try {
      _ws.add(text);
    } catch (_) {}
  }

  void sendBinary(Uint8List bytes) {
    if (_closed || _ws.readyState != WebSocket.open) return;
    try {
      _ws.add(bytes);
    } catch (_) {}
  }

  Future<void> close() async {
    if (_closed) return;
    _closed = true;
    try {
      await _ws.close();
    } catch (_) {}
    try {
      _client.close(force: true);
    } catch (_) {}
  }
}

/// Native `dart:io` WebSocket + fast raw-deflate video/audio framing matching
/// desktop `crates/qa-plugin-nes/src/netplay.rs` byte-for-byte.
/// Automatically routes WebSocket through QuickBox proxy when active.
class NetplayTransport {
  static final ZLibCodec _rawDeflate = ZLibCodec(raw: true, level: 1);

  static bool get isSupported => true;

  static Future<NetplaySocketHandle> connect({
    required String wsUrl,
    int? quickBoxProxyPort,
    required void Function(String text) onText,
    required void Function(Uint8List bytes) onBinary,
    required void Function(String reason) onClosed,
  }) async {
    final uri = Uri.parse(wsUrl);
    final ioClient = HttpClient()
      ..connectionTimeout = const Duration(seconds: 10);
    if (quickBoxProxyPort != null && quickBoxProxyPort > 0) {
      ioClient.findProxy = (_) => 'PROXY 127.0.0.1:$quickBoxProxyPort';
    } else if (HubApiClient.isPrivateOrLocalHost(uri.host)) {
      ioClient.findProxy = (_) => 'DIRECT';
    }

    try {
      final ws = await WebSocket.connect(wsUrl, customClient: ioClient)
          .timeout(const Duration(seconds: 12));
      ws.pingInterval = const Duration(seconds: 12);
      final handle = NetplaySocketHandle(ws, ioClient);

      ws.listen(
        (data) {
          if (data is String) {
            onText(data);
          } else if (data is Uint8List) {
            onBinary(data);
          } else if (data is List<int>) {
            onBinary(Uint8List.fromList(data));
          }
        },
        onError: (Object err) {
          handle.close();
          onClosed(err.toString());
        },
        onDone: () {
          handle.close();
          onClosed('连接已断开');
        },
        cancelOnError: true,
      );
      return handle;
    } catch (e) {
      ioClient.close(force: true);
      rethrow;
    }
  }

  /// `[0x01, seq_le(4), w_le(2), h_le(2), raw_deflate(RGB24)]`
  static Uint8List encodeVideoPacket(
    int seq,
    int width,
    int height,
    Uint8List rgba,
  ) {
    final pixels = width * height;
    final rgb = Uint8List(pixels * 3);
    int si = 0;
    int di = 0;
    for (int i = 0; i < pixels; i++) {
      rgb[di++] = rgba[si++];
      rgb[di++] = rgba[si++];
      rgb[di++] = rgba[si++];
      si++; // skip constant alpha
    }
    final compressed = _rawDeflate.encode(rgb);
    final out = Uint8List(9 + compressed.length);
    final bd = ByteData.sublistView(out);
    out[0] = kPktVideoRgb24Deflate;
    bd.setUint32(1, seq, Endian.little);
    bd.setUint16(5, width, Endian.little);
    bd.setUint16(7, height, Endian.little);
    out.setRange(9, out.length, compressed);
    return out;
  }

  static DecodedNetplayFrame? decodeVideoPacket(Uint8List packet) {
    if (packet.length < 10 || packet[0] != kPktVideoRgb24Deflate) return null;
    final bd = ByteData.sublistView(packet);
    final seq = bd.getUint32(1, Endian.little);
    final width = bd.getUint16(5, Endian.little);
    final height = bd.getUint16(7, Endian.little);
    final pixels = width * height;
    if (pixels <= 0 || pixels > 1024 * 1024) return null;
    try {
      final rgb = _rawDeflate.decode(packet.sublist(9));
      if (rgb.length != pixels * 3) return null;
      final rgba = Uint8List(pixels * 4);
      int si = 0;
      int di = 0;
      for (int i = 0; i < pixels; i++) {
        rgba[di++] = rgb[si++];
        rgba[di++] = rgb[si++];
        rgba[di++] = rgb[si++];
        rgba[di++] = 255;
      }
      return DecodedNetplayFrame(seq, width, height, rgba);
    } catch (_) {
      return null;
    }
  }

  /// `[0x02, sample_rate_le(4), i16_le mono PCM...]`
  static Uint8List encodeAudioPacket(int sampleRate, Uint8List pcmBytes) {
    final out = Uint8List(5 + pcmBytes.length);
    final bd = ByteData.sublistView(out);
    out[0] = kPktAudioPcm16;
    bd.setUint32(1, sampleRate, Endian.little);
    out.setRange(5, out.length, pcmBytes);
    return out;
  }

  static DecodedNetplayAudio? decodeAudioPacket(Uint8List packet) {
    if (packet.length < 7 || packet[0] != kPktAudioPcm16) return null;
    final bd = ByteData.sublistView(packet);
    final sampleRate = bd.getUint32(1, Endian.little);
    return DecodedNetplayAudio(sampleRate, Uint8List.sublistView(packet, 5));
  }
}
