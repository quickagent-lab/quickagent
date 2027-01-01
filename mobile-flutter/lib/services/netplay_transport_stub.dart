import 'dart:typed_data';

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
  Future<void> close() async {}
  void sendText(String text) {}
  void sendBinary(Uint8List bytes) {}
}

class NetplayTransport {
  static bool get isSupported => false;

  static Future<NetplaySocketHandle> connect({
    required String wsUrl,
    int? quickBoxProxyPort,
    required void Function(String text) onText,
    required void Function(Uint8List bytes) onBinary,
    required void Function(String reason) onClosed,
  }) {
    throw UnsupportedError('Web 预览不支持原生联机 WebSocket，请在 Android 手机端使用');
  }

  static Uint8List encodeVideoPacket(
    int seq,
    int width,
    int height,
    Uint8List rgba,
  ) =>
      Uint8List(0);

  static DecodedNetplayFrame? decodeVideoPacket(Uint8List packet) => null;

  static Uint8List encodeAudioPacket(int sampleRate, Uint8List pcmBytes) =>
      Uint8List(0);

  static DecodedNetplayAudio? decodeAudioPacket(Uint8List packet) => null;
}
