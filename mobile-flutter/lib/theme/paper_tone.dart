import 'package:flutter/material.dart';

/// 1:1 port of desktop-iced/crates/qa-iced-core/src/theme.rs (PaperTone),
/// refined for borderless Pure-Paper + whisper-soft floating shadows on mobile.
enum PaperTone {
  pureWhite,
  warmCotton,
  flatInk;

  String get label => switch (this) {
        PaperTone.pureWhite => '纯白纸',
        PaperTone.warmCotton => '暖棉纸',
        PaperTone.flatInk => '深松墨',
      };

  String get key => switch (this) {
        PaperTone.pureWhite => 'pure',
        PaperTone.warmCotton => 'warm',
        PaperTone.flatInk => 'dark',
      };

  static PaperTone fromKey(String? raw) => switch (raw) {
        'warm' => PaperTone.warmCotton,
        'dark' => PaperTone.flatInk,
        _ => PaperTone.pureWhite,
      };

  bool get isDark => this == PaperTone.flatInk;

  PaperPalette get palette => switch (this) {
        PaperTone.pureWhite => const PaperPalette(
            bgPaper: Color(0xFFFFFFFF),
            bgCanvas: Color(0xFFF9FBFA),
            bgTint: Color(0xFFF2F6F4),
            bgTintHover: Color(0xFFE7F0EC),
            bgCode: Color(0xFFF5F7F6),
            bgUser: Color(0xFFE7F5EE),
            ink1: Color(0xFF141B19),
            ink2: Color(0xFF4B5754),
            ink3: Color(0xFF7D8985),
            ink4: Color(0xFFB3BDBA),
            brand: Color(0xFF1D9E75),
            brandDeep: Color(0xFF0E6B4E),
            brandSoft: Color(0xFFDFF3EB),
            brandMist: Color(0xFFEDF8F3),
            brandInk: Color(0xFFFFFFFF),
            ctaBg: Color(0xFF141B19),
            ctaInk: Color(0xFFFFFFFF),
            coral: Color(0xFFCF3D2E),
            coralSoft: Color(0xFFFDECE8),
            ochre: Color(0xFFB87400),
            ochreSoft: Color(0xFFFEF6E2),
            diffAddBg: Color(0xFFE6F6EE),
            diffDelBg: Color(0xFFFCEAE7),
            hairline: Color(0x0A141B19),
            ringTrack: Color(0xFFCEDFD7),
            skyGlow: Color(0x30A9C7F5),
            skyGlowMid: Color(0x16CBE0FA),
          ),
        PaperTone.warmCotton => const PaperPalette(
            bgPaper: Color(0xFFFAF8F3),
            bgCanvas: Color(0xFFF6F3EB),
            bgTint: Color(0xFFF0EDE3),
            bgTintHover: Color(0xFFE6E1D5),
            bgCode: Color(0xFFF1EEE6),
            bgUser: Color(0xFFE4F1EA),
            ink1: Color(0xFF1B1D1A),
            ink2: Color(0xFF52564E),
            ink3: Color(0xFF83877E),
            ink4: Color(0xFFB8B9B0),
            brand: Color(0xFF1B936D),
            brandDeep: Color(0xFF0E6348),
            brandSoft: Color(0xFFDCEEE5),
            brandMist: Color(0xFFEAF4EE),
            brandInk: Color(0xFFFAF8F3),
            ctaBg: Color(0xFF1B1D1A),
            ctaInk: Color(0xFFFAF8F3),
            coral: Color(0xFFC93D2E),
            coralSoft: Color(0xFFF8E7E2),
            ochre: Color(0xFFB26F00),
            ochreSoft: Color(0xFFF6EED6),
            diffAddBg: Color(0xFFE1F1E9),
            diffDelBg: Color(0xFFF6E4E0),
            hairline: Color(0x0B1B1D1A),
            ringTrack: Color(0xFFD4CEC0),
            skyGlow: Color(0x26B6C6DF),
            skyGlowMid: Color(0x10B6C6DF),
          ),
        PaperTone.flatInk => const PaperPalette(
            bgPaper: Color(0xFF121716),
            bgCanvas: Color(0xFF0E1312),
            bgTint: Color(0xFF192220),
            bgTintHover: Color(0xFF222E2B),
            bgCode: Color(0xFF171E1C),
            bgUser: Color(0xFF1B2F29),
            ink1: Color(0xFFEEF3F1),
            ink2: Color(0xFFA5B4AF),
            ink3: Color(0xFF788A84),
            ink4: Color(0xFF5A6B66),
            brand: Color(0xFF29BE8F),
            brandDeep: Color(0xFF5AE0B5),
            brandSoft: Color(0xFF1A372E),
            brandMist: Color(0xFF162923),
            brandInk: Color(0xFF0C1412),
            ctaBg: Color(0xFFEEF3F1),
            ctaInk: Color(0xFF121716),
            coral: Color(0xFFF08265),
            coralSoft: Color(0xFF311F1B),
            ochre: Color(0xFFE8C25E),
            ochreSoft: Color(0xFF2E2716),
            diffAddBg: Color(0xFF153329),
            diffDelBg: Color(0xFF341D1A),
            hairline: Color(0x0FEEF3F1),
            ringTrack: Color(0xFF2F413C),
            skyGlow: Color(0x2B3B629B),
            skyGlowMid: Color(0x123B629B),
          ),
      };

  ThemeData toThemeData() {
    final p = palette;
    final brightness = isDark ? Brightness.dark : Brightness.light;
    return ThemeData(
      useMaterial3: true,
      brightness: brightness,
      scaffoldBackgroundColor: p.bgPaper,
      colorScheme: ColorScheme(
        brightness: brightness,
        primary: p.brand,
        onPrimary: p.brandInk,
        secondary: p.brandDeep,
        onSecondary: p.brandInk,
        error: p.coral,
        onError: Colors.white,
        surface: p.bgPaper,
        onSurface: p.ink1,
      ),
      dividerColor: Colors.transparent,
      splashColor: p.brandMist.withValues(alpha: 0.45),
      highlightColor: Colors.transparent,
      textTheme: TextTheme(
        bodyMedium: TextStyle(color: p.ink1, fontSize: 14, height: 1.5),
        bodySmall: TextStyle(color: p.ink2, fontSize: 12.5, height: 1.45),
        titleMedium: TextStyle(
          color: p.ink1,
          fontSize: 16,
          fontWeight: FontWeight.w600,
        ),
      ),
    );
  }
}

class PaperPalette {
  final Color bgPaper;
  final Color bgCanvas;
  final Color bgTint;
  final Color bgTintHover;
  final Color bgCode;
  final Color bgUser;
  final Color ink1;
  final Color ink2;
  final Color ink3;
  final Color ink4;
  final Color brand;
  final Color brandDeep;
  final Color brandSoft;
  final Color brandMist;
  final Color brandInk;
  final Color ctaBg;
  final Color ctaInk;
  final Color coral;
  final Color coralSoft;
  final Color ochre;
  final Color ochreSoft;
  final Color diffAddBg;
  final Color diffDelBg;
  final Color hairline;
  final Color ringTrack;
  final Color skyGlow;
  final Color skyGlowMid;

  const PaperPalette({
    required this.bgPaper,
    required this.bgCanvas,
    required this.bgTint,
    required this.bgTintHover,
    required this.bgCode,
    required this.bgUser,
    required this.ink1,
    required this.ink2,
    required this.ink3,
    required this.ink4,
    required this.brand,
    required this.brandDeep,
    required this.brandSoft,
    required this.brandMist,
    required this.brandInk,
    required this.ctaBg,
    required this.ctaInk,
    required this.coral,
    required this.coralSoft,
    required this.ochre,
    required this.ochreSoft,
    required this.diffAddBg,
    required this.diffDelBg,
    required this.hairline,
    required this.ringTrack,
    required this.skyGlow,
    required this.skyGlowMid,
  });

  bool get _dark => bgPaper.computeLuminance() < 0.2;

  /// Borderless soft elevation shadow for Pure-Paper cards & floating pills.
  List<BoxShadow> get cardShadow => _dark
      ? [
          BoxShadow(
            color: Colors.black.withValues(alpha: 0.36),
            blurRadius: 18,
            offset: const Offset(0, 6),
          ),
        ]
      : [
          BoxShadow(
            color: const Color(0xFF10201A).withValues(alpha: 0.055),
            blurRadius: 20,
            spreadRadius: 0,
            offset: const Offset(0, 5),
          ),
          BoxShadow(
            color: const Color(0xFF10201A).withValues(alpha: 0.03),
            blurRadius: 6,
            offset: const Offset(0, 1),
          ),
        ];

  /// Deeper floating shadow for Gemini-style floating composer pill & active toggles.
  List<BoxShadow> get floatShadow => _dark
      ? [
          BoxShadow(
            color: Colors.black.withValues(alpha: 0.48),
            blurRadius: 26,
            offset: const Offset(0, 8),
          ),
        ]
      : [
          BoxShadow(
            color: const Color(0xFF183028).withValues(alpha: 0.085),
            blurRadius: 28,
            spreadRadius: -2,
            offset: const Offset(0, 8),
          ),
          BoxShadow(
            color: const Color(0xFF183028).withValues(alpha: 0.04),
            blurRadius: 8,
            offset: const Offset(0, 2),
          ),
        ];

  /// Subtle brand-tinted shadow for selected cards (zero border stroke!).
  List<BoxShadow> get activeShadow => _dark
      ? [
          BoxShadow(
            color: brand.withValues(alpha: 0.22),
            blurRadius: 18,
            offset: const Offset(0, 5),
          ),
        ]
      : [
          BoxShadow(
            color: brand.withValues(alpha: 0.16),
            blurRadius: 18,
            offset: const Offset(0, 5),
          ),
          BoxShadow(
            color: const Color(0xFF10201A).withValues(alpha: 0.03),
            blurRadius: 4,
            offset: const Offset(0, 1),
          ),
        ];
}
