import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:path_provider/path_provider.dart';

import '../models/game_models.dart';
import '../services/emu_engine.dart';
import '../state/app_state.dart';
import '../theme/paper_tone.dart';
import '../widgets/common_widgets.dart';
import 'game_player_screen.dart';

enum _GameFilter { all, gba, nes, cached }

class _DownloadState {
  final int received;
  final int total;
  final int bytesPerSec;
  const _DownloadState(this.received, this.total, this.bytesPerSec);
  double get progress => total > 0 ? (received / total).clamp(0.0, 1.0) : 0.0;
}

/// Cloud Retro Console ROM Library (`192.168.99.122 /yunpan/roms`) + local ROM cache & launcher.
class RetroConsoleScreen extends StatefulWidget {
  final AppState state;
  const RetroConsoleScreen({super.key, required this.state});

  @override
  State<RetroConsoleScreen> createState() => _RetroConsoleScreenState();
}

class _RetroConsoleScreenState extends State<RetroConsoleScreen> {
  final TextEditingController _searchCtrl = TextEditingController();

  bool _loading = true;
  String? _error;
  bool _hasCloudGbaBios = false;
  bool _hasLocalGbaBios = false;
  List<HubGameItem> _games = [];
  final Set<String> _cachedKeys = {};
  final Map<String, _DownloadState> _downloading = {};
  final Map<String, Uint8List?> _coverCache = {};
  final Set<String> _coverRequested = {};
  final List<HubGameItem> _coverQueue = [];
  int _activeCoverFetches = 0;
  static const int _maxCoverFetches = 6;
  _GameFilter _filter = _GameFilter.all;
  String _query = '';
  String? _romsRootDir;

  @override
  void initState() {
    super.initState();
    _initAndLoad();
  }

  @override
  void dispose() {
    _searchCtrl.dispose();
    super.dispose();
  }

  Future<String?> _ensureRomsRoot() async {
    if (kIsWeb) return null;
    if (_romsRootDir != null) return _romsRootDir!;
    try {
      final docs = await getApplicationDocumentsDirectory();
      final root = '${docs.path}${Platform.pathSeparator}qa_roms';
      await Directory(root).create(recursive: true);
      _romsRootDir = root;
      return root;
    } catch (_) {
      return null;
    }
  }

  String _localRomPath(String root, String platform, String file) {
    final safe = file.replaceAll(RegExp(r'[\\/:*?"<>|]'), '_');
    return '$root${Platform.pathSeparator}$platform${Platform.pathSeparator}$safe';
  }

  String _localCoverPath(String root, String platform, String file) {
    final safe = file.replaceAll(RegExp(r'[\\/:*?"<>|]'), '_');
    return '$root${Platform.pathSeparator}covers${Platform.pathSeparator}$platform${Platform.pathSeparator}$safe.png';
  }

  void _ensureCoverRequested(HubGameItem item) {
    if (!item.hasCover) return;
    final key = item.cacheKey;
    if (_coverCache.containsKey(key) || _coverRequested.contains(key)) return;
    _coverRequested.add(key);
    _coverQueue.add(item);
    _pumpCoverQueue();
  }

  void _pumpCoverQueue() {
    while (_activeCoverFetches < _maxCoverFetches && _coverQueue.isNotEmpty) {
      final item = _coverQueue.removeAt(0);
      _activeCoverFetches++;
      _loadSingleCover(item).whenComplete(() {
        _activeCoverFetches--;
        if (mounted) _pumpCoverQueue();
      });
    }
  }

  Future<void> _loadSingleCover(HubGameItem item) async {
    final key = item.cacheKey;
    final root = await _ensureRomsRoot();
    if (!kIsWeb && root != null) {
      try {
        final f = File(_localCoverPath(root, item.platform, item.file));
        if (await f.exists() && await f.length() > 0) {
          final bytes = await f.readAsBytes();
          if (mounted) {
            setState(() => _coverCache[key] = bytes);
          }
          return;
        }
      } catch (_) {}
    }

    final dev = widget.state.device;
    if (dev == null) return;
    final bytes = await widget.state.hubApi.fetchGameCover(
      dev,
      platform: item.platform,
      file: item.file,
    );
    if (bytes != null && bytes.isNotEmpty) {
      if (!kIsWeb && root != null) {
        try {
          final f = File(_localCoverPath(root, item.platform, item.file));
          await f.parent.create(recursive: true);
          await f.writeAsBytes(bytes, flush: false);
        } catch (_) {}
      }
      if (mounted) {
        setState(() => _coverCache[key] = bytes);
      }
    } else if (mounted) {
      _coverCache[key] = null;
    }
  }

  String _localBiosPath(String root) =>
      '$root${Platform.pathSeparator}bios${Platform.pathSeparator}gba_bios.bin';

  Future<void> _scanLocalCache() async {
    final root = await _ensureRomsRoot();
    if (root == null) return;
    final cached = <String>{};
    for (final g in _games) {
      final f = File(_localRomPath(root, g.platform, g.file));
      if (await f.exists() && await f.length() > 0) {
        cached.add(g.cacheKey);
      }
    }
    final biosFile = File(_localBiosPath(root));
    final hasBios = await biosFile.exists() && await biosFile.length() == 16384;
    if (mounted) {
      setState(() {
        _cachedKeys
          ..clear()
          ..addAll(cached);
        _hasLocalGbaBios = hasBios;
      });
    }
  }

  Future<void> _initAndLoad() async {
    final dev = widget.state.device;
    if (dev == null) {
      setState(() {
        _loading = false;
        _error = '当前为演示模式，请先登录 122 Hub 服务器以浏览云端 ROM 库（也可点击右上角导入本地卡带）';
      });
      _scanLocalCache();
      return;
    }

    setState(() {
      _loading = true;
      _error = null;
    });
    await _ensureRomsRoot();

    try {
      final catalog = await widget.state.hubApi.listGames(dev);
      if (!mounted) return;
      _games = catalog.games.where((g) => g.isPlayablePhase1).toList();
      _hasCloudGbaBios = catalog.hasGbaBios;
      await _scanLocalCache();
      if (mounted) {
        setState(() {
          _loading = false;
        });
      }
    } catch (e) {
      await _scanLocalCache();
      if (mounted) {
        setState(() {
          _loading = false;
          _error = e.toString().replaceFirst('Exception: ', '');
        });
      }
    }
  }

  Future<void> _openOrDownloadGame(HubGameItem item) async {
    if (_downloading.containsKey(item.cacheKey)) return;

    if (kIsWeb) {
      _snack('Web 预览不支持原生模拟器核心，请在 Android 手机端点击秒开');
      return;
    }
    final dev = widget.state.device;
    final root = await _ensureRomsRoot();
    if (root == null) return;

    String? biosPath;
    if (item.platform == 'gba') {
      biosPath = _localBiosPath(root);
      final biosFile = File(biosPath);
      if (!await biosFile.exists() || await biosFile.length() != 16384) {
        if (dev == null) {
          _snack('缺少 GBA BIOS (gba_bios.bin)，请先登录云端服务器自动获取');
          return;
        }
        try {
          setState(() {
            _downloading[item.cacheKey] = const _DownloadState(0, 16384, 0);
          });
          await widget.state.hubApi.downloadGameToFile(
            device: dev,
            platform: 'bios',
            file: 'gba_bios.bin',
            destPath: biosPath,
            expectedSize: 16384,
          );
          if (mounted) setState(() => _hasLocalGbaBios = true);
        } catch (e) {
          if (mounted) {
            setState(() => _downloading.remove(item.cacheKey));
            _snack('获取 GBA BIOS 失败：${e.toString().replaceFirst('Exception: ', '')}');
          }
          return;
        }
      }
    }

    final romPath = _localRomPath(root, item.platform, item.file);
    final romFile = File(romPath);
    if (!await romFile.exists() || await romFile.length() == 0) {
      if (dev == null) {
        _snack('请先登录 Hub 服务器以下载云端游戏');
        return;
      }
      setState(() {
        _downloading[item.cacheKey] = _DownloadState(0, item.size, 0);
      });
      try {
        await widget.state.hubApi.downloadGameToFile(
          device: dev,
          platform: item.platform,
          file: item.file,
          destPath: romPath,
          expectedSize: item.size,
          onProgress: (received, total, bps) {
            if (!mounted) return;
            setState(() {
              _downloading[item.cacheKey] = _DownloadState(received, total, bps);
            });
          },
        );
        if (mounted) {
          setState(() {
            _downloading.remove(item.cacheKey);
            _cachedKeys.add(item.cacheKey);
          });
        }
      } catch (e) {
        if (mounted) {
          setState(() => _downloading.remove(item.cacheKey));
          _snack('下载失败：${e.toString().replaceFirst('Exception: ', '')}');
        }
        return;
      }
    } else {
      setState(() => _downloading.remove(item.cacheKey));
    }

    if (!mounted) return;
    await Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) => GamePlayerScreen(
          state: widget.state,
          palette: widget.state.palette,
          system: EmuSystem.fromPlatform(item.platform),
          title: item.displayTitle,
          romPath: romPath,
          biosPath: biosPath,
        ),
      ),
    );
  }

  Future<void> _importLocalRom() async {
    if (kIsWeb) {
      _snack('请在 Android 手机端导入本地 .nes / .gba / .zip 卡带');
      return;
    }
    try {
      final res = await FilePicker.platform.pickFiles(
        type: FileType.custom,
        allowedExtensions: ['nes', 'gba', 'zip'],
      );
      if (res == null || res.files.isEmpty) return;
      final picked = res.files.first;
      final path = picked.path;
      if (path == null || path.isEmpty) return;
      final lower = picked.name.toLowerCase();
      final isGba = lower.endsWith('.gba');
      final root = await _ensureRomsRoot();
      String? biosPath;
      if (isGba && root != null) {
        biosPath = _localBiosPath(root);
        if (!await File(biosPath).exists() && widget.state.device != null) {
          await widget.state.hubApi.downloadGameToFile(
            device: widget.state.device!,
            platform: 'bios',
            file: 'gba_bios.bin',
            destPath: biosPath,
            expectedSize: 16384,
          );
        }
      }
      if (!mounted) return;
      final title = picked.name.replaceAll(RegExp(r'\.(nes|gba|zip)$', caseSensitive: false), '');
      await Navigator.of(context).push(
        MaterialPageRoute<void>(
          builder: (_) => GamePlayerScreen(
            state: widget.state,
            palette: widget.state.palette,
            system: isGba ? EmuSystem.gba : EmuSystem.nes,
            title: title,
            romPath: path,
            biosPath: biosPath,
          ),
        ),
      );
    } catch (e) {
      _snack('导入卡带失败：${e.toString().replaceFirst('Exception: ', '')}');
    }
  }

  Future<void> _showJoinDesktopHostDialog() async {
    final p = widget.state.palette;
    final addrCtrl = TextEditingController();
    final pinCtrl = TextEditingController();
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        backgroundColor: p.bgPaper,
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
        title: Text(
          '直连桌面端 2P 主机',
          style: TextStyle(
            color: p.ink1,
            fontSize: 15.5,
            fontWeight: FontWeight.w700,
          ),
        ),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              '输入电脑 QuickAgent 复古游戏机开启联机后显示的地址（如 192.168.1.8:17654）：',
              style: TextStyle(color: p.ink3, fontSize: 12),
            ),
            const SizedBox(height: 10),
            Container(
              padding: const EdgeInsets.symmetric(horizontal: 12),
              decoration: BoxDecoration(
                color: p.bgTint,
                borderRadius: BorderRadius.circular(12),
              ),
              child: TextField(
                controller: addrCtrl,
                style: TextStyle(color: p.ink1, fontSize: 13.5),
                decoration: InputDecoration(
                  border: InputBorder.none,
                  hintText: '主机地址，如 192.168.1.8:17654',
                  hintStyle: TextStyle(color: p.ink4, fontSize: 12.5),
                ),
              ),
            ),
            const SizedBox(height: 8),
            Container(
              padding: const EdgeInsets.symmetric(horizontal: 12),
              decoration: BoxDecoration(
                color: p.bgTint,
                borderRadius: BorderRadius.circular(12),
              ),
              child: TextField(
                controller: pinCtrl,
                style: TextStyle(color: p.ink1, fontSize: 13.5),
                decoration: InputDecoration(
                  border: InputBorder.none,
                  hintText: '房间 PIN（无密码可留空）',
                  hintStyle: TextStyle(color: p.ink4, fontSize: 12.5),
                ),
              ),
            ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text('取消', style: TextStyle(color: p.ink3)),
          ),
          InkPillButton(
            palette: p,
            label: '加入 2P',
            compact: true,
            onTap: () => Navigator.pop(ctx, true),
          ),
        ],
      ),
    );
    final addr = addrCtrl.text.trim();
    final pin = pinCtrl.text.trim();
    addrCtrl.dispose();
    pinCtrl.dispose();
    if (ok != true || addr.isEmpty || !mounted) return;
    await Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) => GamePlayerScreen(
          state: widget.state,
          palette: p,
          joinDirectDesktop: (hostAddr: addr, pin: pin),
        ),
      ),
    );
  }

  Future<void> _deleteCachedRom(HubGameItem item) async {
    final root = await _ensureRomsRoot();
    if (root == null) return;
    final f = File(_localRomPath(root, item.platform, item.file));
    if (await f.exists()) {
      await f.delete();
    }
    if (mounted) {
      setState(() => _cachedKeys.remove(item.cacheKey));
      _snack('已清理本地缓存：${item.displayTitle}');
    }
  }

  void _snack(String msg) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(msg)));
  }

  List<HubGameItem> get _filteredGames {
    return _games.where((g) {
      if (_filter == _GameFilter.gba && g.platform != 'gba') return false;
      if (_filter == _GameFilter.nes && g.platform != 'nes') return false;
      if (_filter == _GameFilter.cached && !_cachedKeys.contains(g.cacheKey)) {
        return false;
      }
      return g.matchesQuery(_query);
    }).toList();
  }

  static String _fmtSize(int bytes) {
    if (bytes <= 0) return '0 B';
    if (bytes < 1024) return '$bytes B';
    if (bytes < 1024 * 1024) return '${(bytes / 1024).toStringAsFixed(0)} KB';
    return '${(bytes / (1024 * 1024)).toStringAsFixed(1)} MB';
  }

  @override
  Widget build(BuildContext context) {
    final p = widget.state.palette;
    final filtered = _filteredGames;
    final gbaCount = _games.where((g) => g.platform == 'gba').length;
    final nesCount = _games.where((g) => g.platform == 'nes').length;

    return Scaffold(
      backgroundColor: p.bgCanvas,
      body: StarrySkyBackdrop(
        palette: p,
        bottomMist: false,
        child: SafeArea(
          child: Column(
            children: [
              // Top bar
              Padding(
                padding: const EdgeInsets.fromLTRB(14, 10, 14, 8),
                child: Row(
                  children: [
                    InkWell(
                      onTap: () => Navigator.of(context).pop(),
                      borderRadius: BorderRadius.circular(12),
                      child: Padding(
                        padding: const EdgeInsets.all(4),
                        child: Icon(
                          Icons.chevron_left_rounded,
                          size: 26,
                          color: p.ink1,
                        ),
                      ),
                    ),
                    const SizedBox(width: 4),
                    const QaAssetIcon('assets/studio/nes.png', size: 28),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            '复古游戏机',
                            style: TextStyle(
                              color: p.ink1,
                              fontSize: 18,
                              fontWeight: FontWeight.w700,
                              letterSpacing: -0.3,
                            ),
                          ),
                          Text(
                            _games.isNotEmpty
                                ? '云端库 ${_games.length} 款 · 已缓存 ${_cachedKeys.length} 款${(_hasLocalGbaBios || _hasCloudGbaBios) ? ' · GBA BIOS 就绪' : ''}'
                                : 'NES / GBA 原生 60fps · 云端即点即下',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(color: p.ink3, fontSize: 11.5),
                          ),
                        ],
                      ),
                    ),
                    IconButton(
                      tooltip: '直连桌面主机 2P',
                      onPressed: _showJoinDesktopHostDialog,
                      icon: Icon(Icons.cast_connected_rounded,
                          size: 20, color: p.brandDeep),
                    ),
                    IconButton(
                      tooltip: '导入本地 ROM',
                      onPressed: _importLocalRom,
                      icon: Icon(Icons.folder_open_rounded,
                          size: 21, color: p.ink2),
                    ),
                    IconButton(
                      tooltip: '刷新云端库',
                      onPressed: _initAndLoad,
                      icon: Icon(Icons.refresh_rounded, size: 21, color: p.ink2),
                    ),
                  ],
                ),
              ),

              // Active running cartridge resume banner (when game is alive in background!)
              AnimatedBuilder(
                animation: widget.state.gameSession,
                builder: (context, _) {
                  final gs = widget.state.gameSession;
                  if (!gs.hasCartridge) return const SizedBox.shrink();
                  return Padding(
                    padding: const EdgeInsets.fromLTRB(16, 0, 16, 10),
                    child: ShadowPaperCard(
                      palette: p,
                      color: p.brandMist,
                      radius: 16,
                      padding: const EdgeInsets.fromLTRB(12, 9, 10, 9),
                      onTap: () => Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: (_) => GamePlayerScreen(
                            state: widget.state,
                            palette: p,
                            resumeActive: true,
                          ),
                        ),
                      ),
                      child: Row(
                        children: [
                          Container(
                            width: 44,
                            height: 32,
                            decoration: BoxDecoration(
                              color: const Color(0xFF0E1116),
                              borderRadius: BorderRadius.circular(8),
                            ),
                            clipBehavior: Clip.antiAlias,
                            child: gs.frameImage != null
                                ? RawImage(
                                    image: gs.frameImage,
                                    fit: BoxFit.cover,
                                    filterQuality: FilterQuality.none,
                                  )
                                : Icon(
                                    Icons.sports_esports_rounded,
                                    size: 18,
                                    color: p.brand,
                                  ),
                          ),
                          const SizedBox(width: 10),
                          Expanded(
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Text(
                                  '正在运行：${gs.title}',
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: TextStyle(
                                    color: p.brandDeep,
                                    fontSize: 13,
                                    fontWeight: FontWeight.w700,
                                  ),
                                ),
                                Text(
                                  '点此立即回到当前画面',
                                  style: TextStyle(
                                    color: p.ink2,
                                    fontSize: 11,
                                  ),
                                ),
                              ],
                            ),
                          ),
                          TextButton(
                            onPressed: () => gs.ejectCartridge(),
                            style: TextButton.styleFrom(
                              foregroundColor: p.coral,
                              padding: const EdgeInsets.symmetric(
                                horizontal: 10,
                                vertical: 4,
                              ),
                              minimumSize: Size.zero,
                              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                            ),
                            child: const Text(
                              '拔卡',
                              style: TextStyle(
                                fontSize: 12,
                                fontWeight: FontWeight.w700,
                              ),
                            ),
                          ),
                        ],
                      ),
                    ),
                  );
                },
              ),

              // Search bar (borderless floating white card)
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 2, 16, 10),
                child: Container(
                  padding: const EdgeInsets.symmetric(horizontal: 14),
                  decoration: BoxDecoration(
                    color: p.bgPaper,
                    borderRadius: BorderRadius.circular(16),
                    boxShadow: p.cardShadow,
                  ),
                  child: Row(
                    children: [
                      Icon(Icons.search_rounded, size: 19, color: p.ink3),
                      const SizedBox(width: 8),
                      Expanded(
                        child: TextField(
                          controller: _searchCtrl,
                          onChanged: (v) => setState(() => _query = v),
                          style: TextStyle(color: p.ink1, fontSize: 13.5),
                          decoration: InputDecoration(
                            border: InputBorder.none,
                            hintText: '搜索中英文游戏名（如 黄金太阳、宝可梦、魂斗罗…）',
                            hintStyle: TextStyle(color: p.ink4, fontSize: 13),
                          ),
                        ),
                      ),
                      if (_query.isNotEmpty)
                        GestureDetector(
                          onTap: () {
                            _searchCtrl.clear();
                            setState(() => _query = '');
                          },
                          child: Icon(Icons.close_rounded,
                              size: 17, color: p.ink3),
                        ),
                    ],
                  ),
                ),
              ),

              // Filter chips row
              SizedBox(
                height: 36,
                child: ListView(
                  scrollDirection: Axis.horizontal,
                  padding: const EdgeInsets.symmetric(horizontal: 16),
                  children: [
                    _FilterChip(
                      palette: p,
                      label: '全部 (${_games.length})',
                      active: _filter == _GameFilter.all,
                      onTap: () => setState(() => _filter = _GameFilter.all),
                    ),
                    const SizedBox(width: 8),
                    _FilterChip(
                      palette: p,
                      label: 'GBA ($gbaCount)',
                      active: _filter == _GameFilter.gba,
                      onTap: () => setState(() => _filter = _GameFilter.gba),
                    ),
                    const SizedBox(width: 8),
                    _FilterChip(
                      palette: p,
                      label: 'NES ($nesCount)',
                      active: _filter == _GameFilter.nes,
                      onTap: () => setState(() => _filter = _GameFilter.nes),
                    ),
                    const SizedBox(width: 8),
                    _FilterChip(
                      palette: p,
                      label: '已缓存 (${_cachedKeys.length})',
                      active: _filter == _GameFilter.cached,
                      onTap: () => setState(() => _filter = _GameFilter.cached),
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 8),

              // Main list
              Expanded(
                child: _loading
                    ? Center(
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            CircularProgressIndicator(
                              strokeWidth: 2.2,
                              color: p.brand,
                            ),
                            const SizedBox(height: 12),
                            Text(
                              '正在读取 122 云端游戏库…',
                              style: TextStyle(color: p.ink3, fontSize: 13),
                            ),
                          ],
                        ),
                      )
                    : _error != null && _games.isEmpty
                        ? Center(
                            child: Padding(
                              padding: const EdgeInsets.all(28),
                              child: ShadowPaperCard(
                                palette: p,
                                radius: 20,
                                padding: const EdgeInsets.all(20),
                                child: Column(
                                  mainAxisSize: MainAxisSize.min,
                                  children: [
                                    Icon(Icons.cloud_off_rounded,
                                        size: 36, color: p.coral),
                                    const SizedBox(height: 10),
                                    Text(
                                      _error!,
                                      textAlign: TextAlign.center,
                                      style: TextStyle(
                                          color: p.ink2, fontSize: 13),
                                    ),
                                    const SizedBox(height: 14),
                                    Row(
                                      mainAxisAlignment:
                                          MainAxisAlignment.center,
                                      children: [
                                        InkPillButton(
                                          palette: p,
                                          label: '重试连接',
                                          compact: true,
                                          onTap: _initAndLoad,
                                        ),
                                        const SizedBox(width: 10),
                                        InkPillButton(
                                          palette: p,
                                          label: '导入本地卡带',
                                          compact: true,
                                          onTap: _importLocalRom,
                                        ),
                                      ],
                                    ),
                                  ],
                                ),
                              ),
                            ),
                          )
                        : filtered.isEmpty
                            ? Center(
                                child: Text(
                                  _filter == _GameFilter.cached
                                      ? '还没有缓存到手机的游戏，点任意云端 ROM 即可下载并开玩'
                                      : '没有找到匹配的游戏',
                                  style: TextStyle(color: p.ink3, fontSize: 13),
                                ),
                              )
                            : RefreshIndicator(
                                color: p.brand,
                                onRefresh: _initAndLoad,
                                child: GridView.builder(
                                  padding:
                                      const EdgeInsets.fromLTRB(14, 4, 14, 24),
                                  gridDelegate:
                                      const SliverGridDelegateWithFixedCrossAxisCount(
                                    crossAxisCount: 2,
                                    crossAxisSpacing: 12,
                                    mainAxisSpacing: 12,
                                    childAspectRatio: 0.96,
                                  ),
                                  itemCount: filtered.length,
                                  itemBuilder: (ctx, i) {
                                    final item = filtered[i];
                                    _ensureCoverRequested(item);
                                    final cached =
                                        _cachedKeys.contains(item.cacheKey);
                                    final dl = _downloading[item.cacheKey];
                                    return _GameCard(
                                      palette: p,
                                      item: item,
                                      coverBytes: _coverCache[item.cacheKey],
                                      cached: cached,
                                      downloading: dl,
                                      sizeText: _fmtSize(item.size),
                                      onTap: () => _openOrDownloadGame(item),
                                      onDeleteCache: cached
                                          ? () => _deleteCachedRom(item)
                                          : null,
                                    );
                                  },
                                ),
                              ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _FilterChip extends StatelessWidget {
  final PaperPalette palette;
  final String label;
  final bool active;
  final VoidCallback onTap;

  const _FilterChip({
    required this.palette,
    required this.label,
    required this.active,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return Material(
      color: active ? palette.brandMist : palette.bgPaper,
      borderRadius: BorderRadius.circular(999),
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(999),
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 7),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(999),
            boxShadow: active ? null : palette.cardShadow,
          ),
          alignment: Alignment.center,
          child: Text(
            label,
            style: TextStyle(
              color: active ? palette.brandDeep : palette.ink2,
              fontSize: 12.2,
              fontWeight: active ? FontWeight.w700 : FontWeight.w500,
            ),
          ),
        ),
      ),
    );
  }
}

class _GameCard extends StatelessWidget {
  final PaperPalette palette;
  final HubGameItem item;
  final Uint8List? coverBytes;
  final bool cached;
  final _DownloadState? downloading;
  final String sizeText;
  final VoidCallback onTap;
  final VoidCallback? onDeleteCache;

  const _GameCard({
    required this.palette,
    required this.item,
    required this.coverBytes,
    required this.cached,
    required this.downloading,
    required this.sizeText,
    required this.onTap,
    this.onDeleteCache,
  });

  @override
  Widget build(BuildContext context) {
    final p = palette;
    final isGba = item.platform == 'gba';
    final badgeBg = isGba
        ? const Color(0xFF4F46E5).withValues(alpha: 0.88)
        : const Color(0xFFE11D48).withValues(alpha: 0.88);

    return GestureDetector(
      onLongPress: onDeleteCache == null
          ? null
          : () async {
              final yes = await showDialog<bool>(
                context: context,
                builder: (ctx) => AlertDialog(
                  backgroundColor: p.bgPaper,
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(18),
                  ),
                  title: Text(
                    '清除本地缓存？',
                    style: TextStyle(
                      color: p.ink1,
                      fontSize: 15.5,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                  content: Text(
                    '将删除手机已下载的《${item.displayTitle}》（云端仍保留，随时可重下）。',
                    style: TextStyle(color: p.ink2, fontSize: 13),
                  ),
                  actions: [
                    TextButton(
                      onPressed: () => Navigator.pop(ctx, false),
                      child: Text('取消', style: TextStyle(color: p.ink3)),
                    ),
                    TextButton(
                      onPressed: () => Navigator.pop(ctx, true),
                      child: Text(
                        '删除缓存',
                        style: TextStyle(
                          color: p.coral,
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                    ),
                  ],
                ),
              );
              if (yes == true) onDeleteCache?.call();
            },
      child: Container(
        decoration: BoxDecoration(
          color: p.bgPaper,
          borderRadius: BorderRadius.circular(18),
          boxShadow: p.cardShadow,
        ),
        clipBehavior: Clip.antiAlias,
        child: Material(
          color: Colors.transparent,
          child: InkWell(
            onTap: onTap,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                // Top crisp pixel-art title screenshot cover
                Expanded(
                  child: Stack(
                    fit: StackFit.expand,
                    children: [
                      Container(
                        color: const Color(0xFF111622),
                        child: coverBytes != null
                            ? Image.memory(
                                coverBytes!,
                                fit: BoxFit.cover,
                                filterQuality: FilterQuality.none,
                                gaplessPlayback: true,
                              )
                            : Center(
                                child: Column(
                                  mainAxisSize: MainAxisSize.min,
                                  children: [
                                    Icon(
                                      Icons.sports_esports_rounded,
                                      size: 28,
                                      color: Colors.white.withValues(alpha: 0.22),
                                    ),
                                    const SizedBox(height: 4),
                                    Text(
                                      isGba ? 'GBA' : 'NES',
                                      style: TextStyle(
                                        color: Colors.white.withValues(alpha: 0.32),
                                        fontSize: 11,
                                        fontWeight: FontWeight.w700,
                                        letterSpacing: 1.2,
                                      ),
                                    ),
                                  ],
                                ),
                              ),
                      ),
                      // Subtle bottom gradient scrim for clean visual transition
                      Positioned(
                        left: 0,
                        right: 0,
                        bottom: 0,
                        height: 22,
                        child: DecoratedBox(
                          decoration: BoxDecoration(
                            gradient: LinearGradient(
                              begin: Alignment.topCenter,
                              end: Alignment.bottomCenter,
                              colors: [
                                Colors.transparent,
                                Colors.black.withValues(alpha: 0.35),
                              ],
                            ),
                          ),
                        ),
                      ),
                      // Top-left platform badge
                      Positioned(
                        top: 7,
                        left: 7,
                        child: Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 7,
                            vertical: 2.5,
                          ),
                          decoration: BoxDecoration(
                            color: badgeBg,
                            borderRadius: BorderRadius.circular(999),
                          ),
                          child: Text(
                            isGba ? 'GBA' : 'NES',
                            style: const TextStyle(
                              color: Colors.white,
                              fontSize: 9.8,
                              fontWeight: FontWeight.w800,
                              letterSpacing: 0.4,
                            ),
                          ),
                        ),
                      ),
                      // Top-right cached / downloading badge
                      if (downloading != null)
                        Positioned(
                          top: 7,
                          right: 7,
                          child: Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 7,
                              vertical: 2.5,
                            ),
                            decoration: BoxDecoration(
                              color: Colors.black.withValues(alpha: 0.72),
                              borderRadius: BorderRadius.circular(999),
                            ),
                            child: Text(
                              '${(downloading!.progress * 100).toStringAsFixed(0)}%',
                              style: const TextStyle(
                                color: Color(0xFF34D399),
                                fontSize: 10,
                                fontWeight: FontWeight.w700,
                              ),
                            ),
                          ),
                        )
                      else if (cached)
                        Positioned(
                          top: 7,
                          right: 7,
                          child: Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 7,
                              vertical: 2.5,
                            ),
                            decoration: BoxDecoration(
                              color: const Color(0xFF059669).withValues(alpha: 0.90),
                              borderRadius: BorderRadius.circular(999),
                            ),
                            child: const Row(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                Icon(
                                  Icons.play_arrow_rounded,
                                  size: 11,
                                  color: Colors.white,
                                ),
                                SizedBox(width: 1),
                                Text(
                                  '秒开',
                                  style: TextStyle(
                                    color: Colors.white,
                                    fontSize: 9.8,
                                    fontWeight: FontWeight.w700,
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      // Download progress bar pinned at bottom of cover
                      if (downloading != null)
                        Positioned(
                          left: 0,
                          right: 0,
                          bottom: 0,
                          child: LinearProgressIndicator(
                            value: downloading!.progress > 0
                                ? downloading!.progress
                                : null,
                            minHeight: 3.5,
                            backgroundColor: Colors.black.withValues(alpha: 0.4),
                            valueColor: AlwaysStoppedAnimation<Color>(p.brand),
                          ),
                        ),
                    ],
                  ),
                ),
                // Clean Pure-Paper title & metadata footer
                Padding(
                  padding: const EdgeInsets.fromLTRB(10, 8, 10, 9),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        item.displayTitle,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          color: p.ink1,
                          fontSize: 13.2,
                          fontWeight: FontWeight.w700,
                          letterSpacing: -0.2,
                        ),
                      ),
                      const SizedBox(height: 3),
                      Row(
                        children: [
                          Expanded(
                            child: Text(
                              item.subtitle ?? sizeText,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                color: p.ink3,
                                fontSize: 10.8,
                              ),
                            ),
                          ),
                          if (item.subtitle != null) ...[
                            const SizedBox(width: 4),
                            Text(
                              sizeText,
                              style: TextStyle(
                                color: p.ink4,
                                fontSize: 10,
                                fontFamily: 'monospace',
                              ),
                            ),
                          ] else
                            Icon(
                              cached
                                  ? Icons.check_circle_rounded
                                  : Icons.cloud_download_outlined,
                              size: 13,
                              color: cached ? p.brand : p.ink4,
                            ),
                        ],
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
