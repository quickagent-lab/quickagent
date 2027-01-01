/// Cloud Retro Console ROM catalog models matching Hub `games-library-v1`.
class HubGameItem {
  final String platform; // 'nes' | 'gba' | 'arcade'
  final String file;
  final String title;
  final int size;

  const HubGameItem({
    required this.platform,
    required this.file,
    required this.title,
    required this.size,
  });

  String get cacheKey => '$platform/$file';

  bool get isPlayablePhase1 => platform == 'nes' || platform == 'gba';

  factory HubGameItem.fromJson(Map<String, dynamic> j) => HubGameItem(
        platform: (j['platform'] ?? '').toString().toLowerCase(),
        file: (j['file'] ?? '').toString(),
        title: (j['title'] ?? j['file'] ?? '').toString(),
        size: (j['size'] as num?)?.toInt() ?? 0,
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
