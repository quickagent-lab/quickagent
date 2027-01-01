import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:path_provider/path_provider.dart';

import '../models/hub_models.dart';
import 'emu_audio.dart';
import 'emu_engine.dart';
import 'hub_client.dart';
import 'netplay_transport.dart';

enum NetplayRole { offline, host, guest }

/// App-level persistent NES / GBA cartridge + 2P Netplay session.
/// - Solo / Host 1P: runs native `libqa_emu.so` locally, optionally streams
///   deflated RGB24 video + PCM16 audio via 122 Hub WebSocket to a 2P guest and
///   feeds incoming 2P inputs straight into `Player::Two`.
/// - Guest 2P: connects to a Hub netplay room (or desktop LAN host) via WebSocket,
///   decodes compressed 0x01 video + 0x02 audio, and forwards local multi-touch
///   controls with 0ms polling delay.
class ActiveGameSession extends ChangeNotifier {
  final EmuAudioService _audio = EmuAudioService();
  NativeEmuEngine? _emu;

  EmuSystem? _system;
  String _title = '';
  String _romPath = '';
  String? _biosPath;

  ui.Image? _frameImage;
  bool _decodingFrame = false;
  bool _muted = false;
  bool _hasSaveFile = false;
  bool _inPlayerView = false;
  String? _error;

  Duration _lastTick = Duration.zero;
  double _accumMs = 0.0;
  int _fpsFrames = 0;
  int _fpsDisplay = 60;
  DateTime _fpsWindowStart = DateTime.now();

  // 2P Netplay state
  NetplayRole _netplayRole = NetplayRole.offline;
  NetplaySocketHandle? _netplaySocket;
  String? _netplayRoomId;
  String _netplayHostName = '';
  String? _netplayP2Name;
  int _netplayPeerCount = 0;
  int _mySeat = 1;
  int? _rttMs;
  bool _desktopMaskRemap = false;
  int _lastSentGuestMask = -1;
  int _hostFrameSeq = 0;
  Timer? _pingTimer;

  EmuSystem? get system => _system;
  String get title => _title;
  String get romPath => _romPath;
  String? get biosPath => _biosPath;
  ui.Image? get frameImage => _frameImage;
  bool get muted => _muted;
  bool get hasSaveFile => _hasSaveFile;
  bool get isInPlayerView => _inPlayerView;
  String? get error => _error;
  int get fpsDisplay => _fpsDisplay;

  NetplayRole get netplayRole => _netplayRole;
  bool get isHostingNetplay =>
      _netplayRole == NetplayRole.host && _netplaySocket != null;
  bool get isGuestNetplay => _netplayRole == NetplayRole.guest;
  String? get netplayRoomId => _netplayRoomId;
  String get netplayHostName => _netplayHostName;
  String? get netplayP2Name => _netplayP2Name;
  int get netplayPeerCount => _netplayPeerCount;
  int get mySeat => _mySeat;
  int? get rttMs => _rttMs;

  bool get hasCartridge =>
      (_emu != null && _emu!.isLoaded) ||
      (_netplayRole == NetplayRole.guest && _netplaySocket != null);

  String get netplayBadgeText {
    switch (_netplayRole) {
      case NetplayRole.offline:
        return '';
      case NetplayRole.host:
        if (_netplayP2Name != null) {
          return '1P · 2P ${_netplayP2Name!}';
        }
        return '1P 等2P加入';
      case NetplayRole.guest:
        final roleLabel = _mySeat == 2 ? '2P' : '观战';
        return _rttMs != null ? '$roleLabel ${_rttMs}ms' : '$roleLabel 联机中';
    }
  }

  Future<File> _saveStateFile() async {
    final docs = await getApplicationDocumentsDirectory();
    final dir = Directory(
      '${docs.path}${Platform.pathSeparator}qa_roms${Platform.pathSeparator}saves',
    );
    await dir.create(recursive: true);
    final safe = _title.replaceAll(RegExp(r'[\\/:*?"<>|]'), '_');
    final plat = (_system ?? EmuSystem.nes).label.toLowerCase();
    return File('${dir.path}${Platform.pathSeparator}${plat}_$safe.qasave');
  }

  /// Inserts and boots a local ROM, or immediately resumes if the exact same ROM is already inserted.
  Future<void> insertOrResume({
    required EmuSystem system,
    required String title,
    required String romPath,
    String? biosPath,
  }) async {
    if (_netplayRole != NetplayRole.guest &&
        _emu != null &&
        _emu!.isLoaded &&
        _romPath == romPath &&
        _system == system) {
      _title = title;
      _error = null;
      await setInPlayerView(true);
      return;
    }

    await ejectCartridge(notify: false);

    _system = system;
    _title = title;
    _romPath = romPath;
    _biosPath = biosPath;
    _error = null;
    _inPlayerView = true;
    _mySeat = 1;
    _lastTick = Duration.zero;
    _accumMs = 0.0;
    _fpsFrames = 0;
    _fpsDisplay = 60;
    _fpsWindowStart = DateTime.now();
    notifyListeners();

    if (!NativeEmuEngine.isSupported) {
      _error = '当前预览环境不支持原生模拟核心，请在 Android 手机端直接运行';
      notifyListeners();
      return;
    }

    try {
      final romBytes = await File(romPath).readAsBytes();
      Uint8List? biosBytes;
      if (system == EmuSystem.gba) {
        if (biosPath == null || !await File(biosPath).exists()) {
          throw Exception('未找到 gba_bios.bin，请返回游戏库重试下载');
        }
        biosBytes = await File(biosPath).readAsBytes();
      }

      final emu = NativeEmuEngine();
      emu.loadRom(
        system: system,
        romBytes: romBytes,
        biosBytes: biosBytes,
      );
      _emu = emu;

      final saveFile = await _saveStateFile();
      _hasSaveFile = await saveFile.exists();

      await _audio.start(sampleRate: 44100);
      await _audio.setMuted(_muted || !_inPlayerView);
      notifyListeners();
    } catch (e) {
      _error = e.toString().replaceFirst('Exception: ', '');
      notifyListeners();
    }
  }

  /// Creates a 122 Hub 2P netplay relay room for the currently running NES game
  /// and connects the Host WebSocket so a friend can join with one tap from chat!
  Future<HubGameInvite> startHostingNetplay({
    required HubApiClient hubApi,
    required HubDevice device,
  }) async {
    if (_emu == null || !_emu!.isLoaded) {
      throw Exception('请先启动一款游戏再开启联机');
    }
    if (_system != EmuSystem.nes) {
      throw Exception('当前 2P 联机支持 NES 经典双打游戏（GBA 为单人掌机）');
    }
    if (!NetplayTransport.isSupported) {
      throw Exception('当前环境不支持原生联机 WebSocket');
    }

    // If already hosting, reuse the active room invite!
    if (isHostingNetplay && _netplayRoomId != null) {
      return HubGameInvite(
        roomId: _netplayRoomId!,
        system: 'nes',
        title: _title,
        hostName: _netplayHostName.isNotEmpty ? _netplayHostName : device.name,
      );
    }

    await stopHostingNetplay(notify: false);

    final created = await hubApi.createNetplayRoom(
      device,
      system: 'nes',
      title: _title,
    );
    final wsUrl = hubApi.buildNetplayWsUrl(
      device,
      roomId: created.roomId,
      role: 'host',
    );

    final sock = await NetplayTransport.connect(
      wsUrl: wsUrl,
      quickBoxProxyPort: hubApi.quickBoxProxyPort,
      onText: _onHostSocketText,
      onBinary: (_) {},
      onClosed: (reason) {
        if (_netplayRole == NetplayRole.host) {
          _netplayRole = NetplayRole.offline;
          _netplaySocket = null;
          _netplayRoomId = null;
          _netplayP2Name = null;
          _netplayPeerCount = 0;
          _emu?.setButtonsP2(0);
          notifyListeners();
        }
      },
    );

    _netplayRole = NetplayRole.host;
    _netplaySocket = sock;
    _netplayRoomId = created.roomId;
    _netplayHostName = created.hostName;
    _netplayP2Name = null;
    _netplayPeerCount = 0;
    _hostFrameSeq = 0;
    notifyListeners();

    return HubGameInvite(
      roomId: created.roomId,
      system: 'nes',
      title: _title,
      hostName: created.hostName,
    );
  }

  void _onHostSocketText(String text) {
    try {
      final decoded = jsonDecode(text);
      if (decoded is! Map<String, dynamic>) return;
      final type = decoded['type']?.toString() ?? '';
      if (type == 'input') {
        final mask = (decoded['mask'] as num?)?.toInt() ?? 0;
        _emu?.setButtonsP2(mask);
      } else if (type == 'peer_joined') {
        final seat = (decoded['seat'] as num?)?.toInt() ?? 0;
        final name = decoded['name']?.toString() ?? '2P';
        _netplayPeerCount++;
        if (seat == 2) {
          _netplayP2Name = name;
        }
        notifyListeners();
      } else if (type == 'peer_left') {
        final seat = (decoded['seat'] as num?)?.toInt() ?? 0;
        if (_netplayPeerCount > 0) _netplayPeerCount--;
        if (seat == 2) {
          _netplayP2Name = null;
          _emu?.setButtonsP2(0);
        }
        notifyListeners();
      }
    } catch (_) {}
  }

  Future<void> stopHostingNetplay({bool notify = true}) async {
    final sock = _netplaySocket;
    _netplaySocket = null;
    if (_netplayRole == NetplayRole.host) {
      _netplayRole = NetplayRole.offline;
      _netplayRoomId = null;
      _netplayP2Name = null;
      _netplayPeerCount = 0;
      _emu?.setButtonsP2(0);
    }
    if (sock != null) {
      await sock.close();
    }
    if (notify) notifyListeners();
  }

  /// Joins a friend's 2P netplay room via 122 Hub WebSocket relay (one-tap from chat card!).
  Future<void> joinHubNetplayRoom({
    required HubApiClient hubApi,
    required HubDevice device,
    required HubGameInvite invite,
  }) async {
    final wsUrl = hubApi.buildNetplayWsUrl(
      device,
      roomId: invite.roomId,
      role: 'guest',
    );
    await _joinGuestWs(
      wsUrl: wsUrl,
      quickBoxProxyPort: hubApi.quickBoxProxyPort,
      title: invite.title,
      hostName: invite.hostName,
      roomId: invite.roomId,
      desktopMaskRemap: false,
    );
  }

  /// Joins a desktop `qa-plugin-nes` LAN/OpenVPN host room directly (`ws://ip:port/ws?mode=desktop...`).
  Future<void> joinDirectDesktopRoom({
    required String hostAddr,
    String pin = '',
    required String nickName,
  }) async {
    var clean = hostAddr.trim();
    if (clean.startsWith('http://')) {
      clean = clean.substring('http://'.length);
    } else if (clean.startsWith('https://')) {
      clean = clean.substring('https://'.length);
    } else if (clean.startsWith('ws://')) {
      clean = clean.substring('ws://'.length);
    }
    final slash = clean.indexOf('/');
    if (slash > 0) clean = clean.substring(0, slash);
    final q = <String, String>{
      'mode': 'desktop',
      'name': nickName,
      'seat': 'auto',
      if (pin.trim().isNotEmpty) 'pin': pin.trim(),
    };
    final wsUrl = Uri(
      scheme: 'ws',
      host: clean.contains(':') ? clean.split(':').first : clean,
      port: clean.contains(':') ? int.tryParse(clean.split(':').last) : null,
      path: '/ws',
      queryParameters: q,
    ).toString();

    await _joinGuestWs(
      wsUrl: wsUrl,
      quickBoxProxyPort: null,
      title: '桌面主机联机',
      hostName: clean,
      roomId: clean,
      desktopMaskRemap: true,
    );
  }

  Future<void> _joinGuestWs({
    required String wsUrl,
    required int? quickBoxProxyPort,
    required String title,
    required String hostName,
    required String roomId,
    required bool desktopMaskRemap,
  }) async {
    await ejectCartridge(notify: false);

    _system = EmuSystem.nes;
    _title = title;
    _netplayRole = NetplayRole.guest;
    _netplayRoomId = roomId;
    _netplayHostName = hostName;
    _desktopMaskRemap = desktopMaskRemap;
    _mySeat = 2;
    _rttMs = null;
    _lastSentGuestMask = -1;
    _error = null;
    _inPlayerView = true;
    _fpsFrames = 0;
    _fpsDisplay = 0;
    _fpsWindowStart = DateTime.now();
    notifyListeners();

    if (!NetplayTransport.isSupported) {
      _error = 'Web 预览不支持原生联机 WebSocket，请在 Android 手机端加入';
      notifyListeners();
      return;
    }

    try {
      await _audio.start(sampleRate: 44100);
      await _audio.setMuted(_muted || !_inPlayerView);

      final sock = await NetplayTransport.connect(
        wsUrl: wsUrl,
        quickBoxProxyPort: quickBoxProxyPort,
        onText: _onGuestSocketText,
        onBinary: _onGuestSocketBinary,
        onClosed: (reason) {
          if (_netplayRole == NetplayRole.guest) {
            _pingTimer?.cancel();
            _pingTimer = null;
            _netplaySocket = null;
            _error ??= reason.isNotEmpty ? reason : '与房主的联机已断开';
            notifyListeners();
          }
        },
      );
      _netplaySocket = sock;
      _pingTimer?.cancel();
      _pingTimer = Timer.periodic(const Duration(milliseconds: 2500), (_) {
        _netplaySocket?.sendText(jsonEncode({
          'type': 'ping',
          't': DateTime.now().millisecondsSinceEpoch,
        }));
      });
      notifyListeners();
    } catch (e) {
      _error = '加入联机失败：${e.toString().replaceFirst('Exception: ', '')}';
      _netplaySocket = null;
      notifyListeners();
    }
  }

  void _onGuestSocketText(String text) {
    try {
      final decoded = jsonDecode(text);
      if (decoded is! Map<String, dynamic>) return;
      final type = decoded['type']?.toString() ?? '';
      if (type == 'welcome' || type == 'room') {
        final seat = (decoded['seat'] ?? decoded['your_seat'] as num?);
        if (seat is num) _mySeat = seat.toInt();
        final t = decoded['title'] ?? decoded['rom_name'];
        if (t is String && t.trim().isNotEmpty) _title = t.trim();
        final hn = decoded['host_name'];
        if (hn is String && hn.trim().isNotEmpty) _netplayHostName = hn.trim();
        notifyListeners();
      } else if (type == 'pong') {
        final t = (decoded['t'] as num?)?.toInt();
        if (t != null && t > 0) {
          _rttMs = (DateTime.now().millisecondsSinceEpoch - t).clamp(0, 9999);
          notifyListeners();
        }
      } else if (type == 'closed' || type == 'error') {
        _error = decoded['reason']?.toString() ??
            decoded['message']?.toString() ??
            '联机房间已关闭';
        notifyListeners();
      }
    } catch (_) {}
  }

  void _onGuestSocketBinary(Uint8List bytes) {
    if (bytes.isEmpty) return;
    final tag = bytes[0];
    if (tag == kPktAudioPcm16) {
      if (!_muted && _inPlayerView) {
        final audio = NetplayTransport.decodeAudioPacket(bytes);
        if (audio != null && audio.pcmBytes.isNotEmpty) {
          _audio.writePcm(audio.pcmBytes);
        }
      }
    } else if (tag == kPktVideoRgb24Deflate) {
      if (_decodingFrame) return;
      final decoded = NetplayTransport.decodeVideoPacket(bytes);
      if (decoded == null) return;
      _decodingFrame = true;
      _fpsFrames++;
      final now = DateTime.now();
      final winMs = now.difference(_fpsWindowStart).inMilliseconds;
      if (winMs >= 1000) {
        _fpsDisplay = (_fpsFrames * 1000 / winMs).round();
        _fpsFrames = 0;
        _fpsWindowStart = now;
      }
      ui.decodeImageFromPixels(
        decoded.rgba,
        decoded.width,
        decoded.height,
        ui.PixelFormat.rgba8888,
        (ui.Image img) {
          _decodingFrame = false;
          if (_netplayRole != NetplayRole.guest) {
            img.dispose();
            return;
          }
          final prev = _frameImage;
          _frameImage = img;
          notifyListeners();
          prev?.dispose();
        },
      );
    }
  }

  static int _remapToDesktopMask(int m) {
    // Bits 0..7 match identically; swap TurboA/B (10,11) <-> (8,9) and L/R (8,9) <-> (10,11).
    int out = m & 0xFF;
    if ((m & EmuButtons.turboA) != 0) out |= (1 << 8);
    if ((m & EmuButtons.turboB) != 0) out |= (1 << 9);
    if ((m & EmuButtons.l) != 0) out |= (1 << 10);
    if ((m & EmuButtons.r) != 0) out |= (1 << 11);
    return out;
  }

  Future<void> setInPlayerView(bool inView) async {
    _inPlayerView = inView;
    if (!inView) {
      setButtons(0);
    } else {
      _lastTick = Duration.zero;
      _accumMs = 0.0;
    }
    await _audio.setMuted(_muted || !inView);
    notifyListeners();
  }

  void setButtons(int mask) {
    if (_netplayRole == NetplayRole.guest) {
      if (mask == _lastSentGuestMask) return;
      _lastSentGuestMask = mask;
      final wireMask = _desktopMaskRemap ? _remapToDesktopMask(mask) : mask;
      _netplaySocket?.sendText(jsonEncode({'type': 'input', 'mask': wireMask}));
      return;
    }
    _emu?.setButtons(mask);
  }

  Future<void> setAudioSilenced(bool silenced) async {
    await _audio.setMuted(_muted || silenced || !_inPlayerView);
  }

  void stepTick(Duration elapsed, {required bool paused}) {
    if (_netplayRole == NetplayRole.guest) {
      _lastTick = elapsed;
      return;
    }
    if (paused || !_inPlayerView || _emu == null || !_emu!.isLoaded) {
      _lastTick = elapsed;
      return;
    }
    if (_lastTick == Duration.zero) {
      _lastTick = elapsed;
    }
    final dtMs = (elapsed - _lastTick).inMicroseconds / 1000.0;
    _lastTick = elapsed;
    _accumMs = (_accumMs + dtMs.clamp(0.0, 50.0)).clamp(0.0, 40.0);

    const frameMs = 1000.0 / 60.0;
    EmuFrameData? latestFrame;
    int steps = 0;
    while (_accumMs >= frameMs && steps < 2) {
      _accumMs -= frameMs;
      final frame = _emu!.stepFrame();
      if (frame != null) {
        latestFrame = frame;
        if (!_muted && frame.pcmBytes.isNotEmpty) {
          _audio.writePcm(frame.pcmBytes);
        }
        // Stream audio to connected 2P / spectator peers
        if (isHostingNetplay &&
            _netplayPeerCount > 0 &&
            frame.pcmBytes.isNotEmpty) {
          _netplaySocket?.sendBinary(
            NetplayTransport.encodeAudioPacket(44100, frame.pcmBytes),
          );
        }
        _fpsFrames++;
      }
      steps++;
    }

    final now = DateTime.now();
    final winMs = now.difference(_fpsWindowStart).inMilliseconds;
    if (winMs >= 1000) {
      final fps = (_fpsFrames * 1000 / winMs).round();
      _fpsFrames = 0;
      _fpsWindowStart = now;
      if (fps != _fpsDisplay) {
        _fpsDisplay = fps;
      }
    }

    if (latestFrame != null) {
      // Stream 30fps compressed RGB24 frames when a 2P/spectator is connected
      if (isHostingNetplay && _netplayPeerCount > 0) {
        _hostFrameSeq++;
        if (_hostFrameSeq % 2 == 0) {
          _netplaySocket?.sendBinary(
            NetplayTransport.encodeVideoPacket(
              _hostFrameSeq,
              latestFrame.width,
              latestFrame.height,
              latestFrame.rgba,
            ),
          );
        }
      }

      if (!_decodingFrame) {
        _decodingFrame = true;
        final f = latestFrame;
        ui.decodeImageFromPixels(
          f.rgba,
          f.width,
          f.height,
          ui.PixelFormat.rgba8888,
          (ui.Image img) {
            _decodingFrame = false;
            if (!hasCartridge) {
              img.dispose();
              return;
            }
            final prev = _frameImage;
            _frameImage = img;
            notifyListeners();
            prev?.dispose();
          },
        );
      }
    }
  }

  Future<String> saveState() async {
    if (_netplayRole == NetplayRole.guest) {
      throw Exception('联机 2P 模式下由房主负责存盘');
    }
    final emu = _emu;
    if (emu == null || !emu.isLoaded) throw Exception('未加载游戏');
    final bytes = emu.saveState();
    final f = await _saveStateFile();
    await f.writeAsBytes(bytes, flush: true);
    _hasSaveFile = true;
    notifyListeners();
    return '即时存档已保存 (${(bytes.length / 1024).toStringAsFixed(0)} KB)';
  }

  Future<String> loadState() async {
    if (_netplayRole == NetplayRole.guest) {
      throw Exception('联机 2P 模式下由房主负责读盘');
    }
    final emu = _emu;
    if (emu == null || !emu.isLoaded) throw Exception('未加载游戏');
    final f = await _saveStateFile();
    if (!await f.exists()) {
      throw Exception('还没有存档，先点「存」吧');
    }
    final bytes = await f.readAsBytes();
    emu.loadState(bytes);
    return '已读取即时存档';
  }

  void reset() {
    if (_netplayRole == NetplayRole.guest) return;
    _emu?.reset();
  }

  Future<bool> toggleMute() async {
    _muted = !_muted;
    await _audio.setMuted(_muted || !_inPlayerView);
    notifyListeners();
    return _muted;
  }

  /// Explicitly ejects the game cartridge / leaves netplay (拔卡退出).
  Future<void> ejectCartridge({bool notify = true}) async {
    _inPlayerView = false;
    _pingTimer?.cancel();
    _pingTimer = null;
    final sock = _netplaySocket;
    _netplaySocket = null;
    _netplayRole = NetplayRole.offline;
    _netplayRoomId = null;
    _netplayHostName = '';
    _netplayP2Name = null;
    _netplayPeerCount = 0;
    _mySeat = 1;
    _rttMs = null;
    _lastSentGuestMask = -1;
    if (sock != null) {
      await sock.close();
    }
    await _audio.stop();
    _emu?.dispose();
    _emu = null;
    _frameImage?.dispose();
    _frameImage = null;
    _decodingFrame = false;
    _system = null;
    _title = '';
    _romPath = '';
    _biosPath = null;
    _hasSaveFile = false;
    _error = null;
    if (notify) notifyListeners();
  }

  @override
  void dispose() {
    _pingTimer?.cancel();
    _netplaySocket?.close();
    _audio.stop();
    _emu?.dispose();
    _emu = null;
    _frameImage?.dispose();
    _frameImage = null;
    super.dispose();
  }
}
