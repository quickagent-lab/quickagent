import 'gba_title_catalog.dart';

/// Cloud Retro Console ROM catalog models matching Hub `games-library-v1`.
class HubGameItem {
  final String platform; // 'nes' | 'gba' | 'arcade'
  final String file;
  final String title;
  final int size;
  final bool hasCover;

  const HubGameItem({
    required this.platform,
    required this.file,
    required this.title,
    required this.size,
    this.hasCover = false,
  });

  String get cacheKey => '$platform/$file';

  bool get isPlayablePhase1 => platform == 'nes' || platform == 'gba';

  GameTitleMeta? get _meta =>
      platform == 'gba' ? lookupGbaTitleMeta(title) ?? lookupGbaTitleMeta(file) : null;

  /// Localized Chinese display title when known (e.g. `goldensun` → `黄金太阳：开启的封印`).
  String get displayTitle => _meta?.zh ?? title;

  /// Secondary English title for bilingual GBA display (null if same as primary).
  String? get subtitle {
    final en = _meta?.en;
    if (en == null || en.isEmpty || en == displayTitle) return null;
    return en;
  }

  /// Matches Chinese title, English title, aliases (e.g. 口袋妖怪/宝可梦), and raw filename.
  bool matchesQuery(String rawQuery) {
    final q = rawQuery.trim().toLowerCase();
    if (q.isEmpty) return true;
    if (displayTitle.toLowerCase().contains(q)) return true;
    if (title.toLowerCase().contains(q)) return true;
    if (file.toLowerCase().contains(q)) return true;
    final meta = _meta;
    if (meta != null) {
      if (meta.en.toLowerCase().contains(q)) return true;
      if (meta.aliases.toLowerCase().contains(q)) return true;
    }
    return false;
  }

  factory HubGameItem.fromJson(Map<String, dynamic> j) => HubGameItem(
        platform: (j['platform'] ?? '').toString().toLowerCase(),
        file: (j['file'] ?? '').toString(),
        title: (j['title'] ?? j['file'] ?? '').toString(),
        size: (j['size'] as num?)?.toInt() ?? 0,
        hasCover: j['has_cover'] == true,
      );
}

class HubGamesCatalog {
  final bool hasGbaBios;
  final List<HubGameItem> games;

  const HubGamesCatalog({
    required this.hasGbaBios,
    required this.games,
  });
}
