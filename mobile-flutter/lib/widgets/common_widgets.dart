import 'package:flutter/material.dart';
import 'package:flutter_svg/flutter_svg.dart';
import '../theme/paper_tone.dart';

/// Real QuickAgent Q-Leaf brand mark from design/quickagent-q-leaf/agent-foreground.svg.
class QLeafLogo extends StatelessWidget {
  final double size;
  const QLeafLogo({super.key, this.size = 24});

  @override
  Widget build(BuildContext context) {
    return SvgPicture.asset(
      'assets/brand/q-leaf.svg',
      width: size,
      height: size,
      fit: BoxFit.contain,
    );
  }
}

/// Real desktop-iced 2.5D PNG icon helper.
class QaAssetIcon extends StatelessWidget {
  final String assetPath;
  final double size;
  final double opacity;

  const QaAssetIcon(
    this.assetPath, {
    super.key,
    this.size = 24,
    this.opacity = 1.0,
  });

  @override
  Widget build(BuildContext context) {
    return Opacity(
      opacity: opacity,
      child: Image.asset(
        assetPath,
        width: size,
        height: size,
        fit: BoxFit.contain,
        filterQuality: FilterQuality.medium,
        errorBuilder: (_, __, ___) => SizedBox(width: size, height: size),
      ),
    );
  }
}

/// Resolves real desktop-iced studio-icons PNG for document cards (PDF/Word/Excel/PPT/MD/NES).
String studioIconForFileName(String fileName) {
  final i = fileName.lastIndexOf('.');
  final ext = i >= 0 ? fileName.substring(i + 1).toLowerCase() : '';
  return switch (ext) {
    'pdf' => 'assets/studio/pdf.png',
    'ppt' || 'pptx' => 'assets/studio/ppt.png',
    'doc' || 'docx' => 'assets/studio/word.png',
    'xls' || 'xlsx' || 'csv' => 'assets/studio/excel.png',
    'md' || 'markdown' || 'mdx' => 'assets/studio/markdown.png',
    'nes' => 'assets/studio/nes.png',
    'db' || 'sqlite' || 'sqlite3' => 'assets/studio/database.png',
    'svg' || 'qdesign' => 'assets/studio/design.png',
    _ => 'assets/dock/office.png',
  };
}

/// Resolves real desktop-iced/assets/material-icons/*.svg by file name or extension!
String materialSvgForFile(String fileNameOrExt, {bool isDir = false, bool openDir = false}) {
  if (isDir) {
    return openDir
        ? 'assets/material-icons/folder-open.svg'
        : 'assets/material-icons/folder.svg';
  }
  final trimmed = fileNameOrExt.trim();
  final base = trimmed.split(RegExp(r'[/\\]')).last;
  final lower = base.toLowerCase();

  // Special filenames (100% parity with desktop-iced icons_material.rs)
  if (lower == 'dockerfile' || lower.startsWith('dockerfile.') || lower == '.dockerignore') {
    return 'assets/material-icons/docker.svg';
  }
  if (lower == '.gitignore' || lower == '.gitattributes' || lower == '.gitmodules' || lower == '.gitkeep') {
    return 'assets/material-icons/git.svg';
  }
  if (lower == 'makefile' || lower == 'gnumakefile') {
    return 'assets/material-icons/makefile.svg';
  }
  if (lower == 'cmakelists.txt') {
    return 'assets/material-icons/cmake.svg';
  }
  if (lower == 'gradlew' ||
      lower == 'gradlew.bat' ||
      lower == 'gradle.properties' ||
      lower == 'build.gradle' ||
      lower == 'build.gradle.kts' ||
      lower == 'settings.gradle' ||
      lower == 'settings.gradle.kts') {
    return 'assets/material-icons/gradle.svg';
  }
  if (lower == 'androidmanifest.xml') {
    return 'assets/material-icons/android.svg';
  }
  if (lower == 'nginx.conf') {
    return 'assets/material-icons/nginx.svg';
  }
  if (lower == 'gemfile' || lower == 'rakefile') {
    return 'assets/material-icons/ruby.svg';
  }
  if (lower.endsWith('.lock') ||
      lower == 'package-lock.json' ||
      lower == 'pnpm-lock.yaml' ||
      lower == 'yarn.lock') {
    return 'assets/material-icons/lock.svg';
  }
  if (lower == '.env' ||
      lower.startsWith('.env.') ||
      lower == '.editorconfig' ||
      lower == '.npmrc' ||
      lower == '.prettierrc' ||
      lower == '.eslintrc') {
    return 'assets/material-icons/settings.svg';
  }

  final ext = lower.contains('.') ? lower.substring(lower.lastIndexOf('.') + 1) : lower;
  return switch (ext) {
    // Office, Design & Documents
    'qdesign' => 'assets/material-icons/qdesign.svg',
    'pdf' => 'assets/material-icons/pdf.svg',
    'doc' || 'docx' || 'rtf' => 'assets/material-icons/word.svg',
    'ppt' || 'pptx' => 'assets/material-icons/powerpoint.svg',
    'xls' || 'xlsx' || 'csv' || 'tsv' => 'assets/material-icons/table.svg',
    'md' || 'markdown' || 'mdx' => 'assets/material-icons/markdown.svg',
    'db' || 'sqlite' || 'sqlite3' || 'sql' => 'assets/material-icons/database.svg',
    // Media, Vector, Fonts & Archives
    'svg' => 'assets/material-icons/svg.svg',
    'png' || 'jpg' || 'jpeg' || 'webp' || 'gif' || 'bmp' || 'ico' || 'avif' => 'assets/material-icons/image.svg',
    'ttf' || 'otf' || 'woff' || 'woff2' || 'eot' => 'assets/material-icons/font.svg',
    'zip' || 'tar' || 'gz' || 'tgz' || '7z' || 'rar' || 'xz' || 'bz2' => 'assets/material-icons/zip.svg',
    'mp4' || 'mov' || 'webm' || 'mkv' || 'avi' => 'assets/material-icons/video.svg',
    'mp3' || 'wav' || 'ogg' || 'm4a' || 'flac' => 'assets/material-icons/audio.svg',
    // Mobile & Cross-Platform
    'dart' || 'arb' => 'assets/material-icons/dart.svg',
    'gradle' => 'assets/material-icons/gradle.svg',
    'apk' || 'aab' => 'assets/material-icons/android.svg',
    'kt' || 'kts' => 'assets/material-icons/kotlin.svg',
    'swift' => 'assets/material-icons/swift.svg',
    // Mainstream Languages
    'rs' || 'rust' => 'assets/material-icons/rust.svg',
    'py' || 'pyw' || 'pyi' || 'python' => 'assets/material-icons/python.svg',
    'js' || 'mjs' || 'cjs' => 'assets/material-icons/javascript.svg',
    'ts' || 'mts' || 'cts' => 'assets/material-icons/typescript.svg',
    'tsx' => 'assets/material-icons/react_ts.svg',
    'jsx' => 'assets/material-icons/react.svg',
    'go' => 'assets/material-icons/go.svg',
    'java' => 'assets/material-icons/java.svg',
    'cs' || 'csx' || 'csproj' || 'sln' => 'assets/material-icons/csharp.svg',
    'php' || 'phtml' => 'assets/material-icons/php.svg',
    'rb' || 'erb' => 'assets/material-icons/ruby.svg',
    'lua' => 'assets/material-icons/lua.svg',
    'zig' || 'zon' => 'assets/material-icons/zig.svg',
    'scala' || 'sc' => 'assets/material-icons/scala.svg',
    'r' || 'rmd' => 'assets/material-icons/r.svg',
    'pl' || 'pm' => 'assets/material-icons/perl.svg',
    'c' || 'h' => 'assets/material-icons/c.svg',
    'cpp' || 'cc' || 'cxx' || 'hh' || 'hpp' || 'hxx' => 'assets/material-icons/cpp.svg',
    // Web, Styles, Schema & Infra
    'vue' => 'assets/material-icons/vue.svg',
    'svelte' => 'assets/material-icons/svelte.svg',
    'astro' => 'assets/material-icons/astro.svg',
    'html' || 'htm' || 'xhtml' => 'assets/material-icons/html.svg',
    'css' => 'assets/material-icons/css.svg',
    'scss' || 'sass' => 'assets/material-icons/sass.svg',
    'less' => 'assets/material-icons/less.svg',
    'proto' => 'assets/material-icons/proto.svg',
    'graphql' || 'gql' => 'assets/material-icons/graphql.svg',
    'prisma' => 'assets/material-icons/prisma.svg',
    'tf' || 'tfvars' || 'hcl' => 'assets/material-icons/terraform.svg',
    // Build, Shell, Logs, Diff, Certs & Binaries
    'mk' => 'assets/material-icons/makefile.svg',
    'cmake' => 'assets/material-icons/cmake.svg',
    'ps1' || 'psm1' || 'psd1' => 'assets/material-icons/powershell.svg',
    'sh' || 'bash' || 'zsh' || 'fish' || 'bat' || 'cmd' => 'assets/material-icons/console.svg',
    'log' => 'assets/material-icons/log.svg',
    'diff' || 'patch' => 'assets/material-icons/diff.svg',
    'crt' || 'cer' || 'pem' || 'p12' || 'pfx' => 'assets/material-icons/certificate.svg',
    'key' || 'pub' || 'jks' || 'keystore' => 'assets/material-icons/key.svg',
    'exe' || 'msi' || 'dll' || 'so' || 'dylib' => 'assets/material-icons/exe.svg',
    // Config & Text
    'json' || 'jsonc' || 'jsonl' || 'ndjson' => 'assets/material-icons/json.svg',
    'yaml' || 'yml' => 'assets/material-icons/yaml.svg',
    'toml' => 'assets/material-icons/toml.svg',
    'xml' || 'xsd' || 'xsl' || 'plist' => 'assets/material-icons/xml.svg',
    'ini' || 'cfg' || 'conf' || 'properties' || 'env' => 'assets/material-icons/settings.svg',
    'txt' => 'assets/material-icons/document.svg',
    'lock' => 'assets/material-icons/lock.svg',
    _ => 'assets/material-icons/file.svg',
  };
}

/// Real desktop-iced Material SVG file icon widget (replaces hand-drawn badge boxes).
class QaFileIcon extends StatelessWidget {
  final String fileNameOrExt;
  final double size;
  final bool isDir;
  final bool openDir;

  const QaFileIcon(
    this.fileNameOrExt, {
    super.key,
    this.size = 18,
    this.isDir = false,
    this.openDir = false,
  });

  @override
  Widget build(BuildContext context) {
    return SvgPicture.asset(
      materialSvgForFile(fileNameOrExt, isDir: isDir, openDir: openDir),
      width: size,
      height: size,
      fit: BoxFit.contain,
    );
  }
}

/// Resolves real desktop-iced hub-avatars PNG from Hub spec (`preset:av_cat`, `av_cat`, `cat`).
/// Returns null when unset/unknown so we render a clean letter avatar (never a wrong random animal).
String? avatarAssetForKey(String? key) {
  const known = {
    'cat': 'assets/avatars/av_cat.png',
    'owl': 'assets/avatars/av_owl.png',
    'fox': 'assets/avatars/av_fox.png',
    'sprout': 'assets/avatars/av_sprout.png',
    'bear': 'assets/avatars/av_bear.png',
    'bunny': 'assets/avatars/av_bunny.png',
    'corgi': 'assets/avatars/av_corgi.png',
    'panda': 'assets/avatars/av_panda.png',
    'shiba': 'assets/avatars/av_shiba.png',
    'koala': 'assets/avatars/av_koala.png',
    'penguin': 'assets/avatars/av_penguin.png',
    'capy': 'assets/avatars/av_capy.png',
    'bot': 'assets/avatars/av_bot.png',
    'astro': 'assets/avatars/av_astro.png',
    'dino': 'assets/avatars/av_dino.png',
    'frog': 'assets/avatars/av_frog.png',
    'ragdoll': 'assets/avatars/av_ragdoll.png',
    'labrador': 'assets/avatars/av_labrador.png',
    'hermitcrab': 'assets/avatars/av_hermitcrab.png',
    'dalang': 'assets/avatars/av_dalang.png',
  };
  var raw = (key ?? '').trim().toLowerCase();
  if (raw.isEmpty || raw.startsWith('custom:')) return null;
  if (raw.startsWith('preset:')) raw = raw.substring('preset:'.length);
  if (raw.endsWith('.png')) raw = raw.substring(0, raw.length - 4);
  if (raw.startsWith('av_')) raw = raw.substring(3);
  return known[raw];
}

class QaAvatar extends StatelessWidget {
  final String? avatarKey;
  final String name;
  final double size;

  const QaAvatar({
    super.key,
    this.avatarKey,
    required this.name,
    this.size = 34,
  });

  @override
  Widget build(BuildContext context) {
    final asset = avatarAssetForKey(avatarKey);
    if (asset != null) {
      return ClipOval(
        child: Image.asset(
          asset,
          width: size,
          height: size,
          fit: BoxFit.cover,
          filterQuality: FilterQuality.medium,
        ),
      );
    }
    final trimmed = name.trim();
    final initial = trimmed.isEmpty ? '?' : trimmed.characters.first.toUpperCase();
    return Container(
      width: size,
      height: size,
      alignment: Alignment.center,
      decoration: const BoxDecoration(
        color: Color(0xFFEDF8F3),
        shape: BoxShape.circle,
      ),
      child: Text(
        initial,
        style: TextStyle(
          color: const Color(0xFF0E6B4E),
          fontSize: size * 0.44,
          fontWeight: FontWeight.w700,
        ),
      ),
    );
  }
}

/// Borderless Pure-Paper floating card (uses ONLY soft diffused shadow, zero stroke border).
class ShadowPaperCard extends StatelessWidget {
  final PaperPalette palette;
  final Widget child;
  final EdgeInsetsGeometry padding;
  final double radius;
  final Color? color;
  final bool elevated;
  final bool active;
  final VoidCallback? onTap;

  const ShadowPaperCard({
    super.key,
    required this.palette,
    required this.child,
    this.padding = const EdgeInsets.all(14),
    this.radius = 18,
    this.color,
    this.elevated = false,
    this.active = false,
    this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final bg = color ?? palette.bgPaper;
    final box = Container(
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(radius),
        boxShadow: active
            ? palette.activeShadow
            : (elevated ? palette.floatShadow : palette.cardShadow),
      ),
      child: Material(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(radius),
        child: InkWell(
          onTap: onTap,
          borderRadius: BorderRadius.circular(radius),
          child: Padding(padding: padding, child: child),
        ),
      ),
    );
    return box;
  }
}

/// Soft dreamy Pure-Paper ambient backdrop (combines desktop-iced crescent moon + Gemini airy bottom mist).
class StarrySkyBackdrop extends StatelessWidget {
  final PaperPalette palette;
  final Widget child;
  final bool bottomMist;

  const StarrySkyBackdrop({
    super.key,
    required this.palette,
    required this.child,
    this.bottomMist = true,
  });

  @override
  Widget build(BuildContext context) {
    return Stack(
      children: [
        Positioned.fill(
          child: IgnorePointer(
            child: CustomPaint(
              painter: _StarrySkyPainter(palette, bottomMist: bottomMist),
            ),
          ),
        ),
        child,
      ],
    );
  }
}

class _StarrySkyPainter extends CustomPainter {
  final PaperPalette p;
  final bool bottomMist;
  const _StarrySkyPainter(this.p, {required this.bottomMist});

  @override
  void paint(Canvas canvas, Size size) {
    final rect = Offset.zero & size;
    // Soft upper sky glow
    final topGlow = Paint()
      ..shader = RadialGradient(
        center: const Alignment(0.22, -0.35),
        radius: 0.85,
        colors: [
          p.skyGlow.withValues(alpha: 0.16),
          p.skyGlowMid.withValues(alpha: 0.08),
          p.bgPaper.withValues(alpha: 0.0),
        ],
        stops: const [0.0, 0.50, 0.88],
      ).createShader(rect);
    canvas.drawRect(rect, topGlow);

    // Gemini-inspired gentle bottom-right blue/emerald paper mist
    if (bottomMist) {
      final botGlow = Paint()
        ..shader = RadialGradient(
          center: const Alignment(0.10, 0.96),
          radius: 0.95,
          colors: [
            p.skyGlow,
            p.skyGlowMid,
            p.bgPaper.withValues(alpha: 0.0),
          ],
          stops: const [0.0, 0.45, 0.85],
        ).createShader(rect);
      canvas.drawRect(rect, botGlow);
    }

    // Subtle crescent moon in upper-right paper sky
    final moonCenter = Offset(size.width * 0.83, size.height * 0.20);
    const moonR = 11.5;
    final moonPath = Path.combine(
      PathOperation.difference,
      Path()..addOval(Rect.fromCircle(center: moonCenter, radius: moonR)),
      Path()
        ..addOval(
          Rect.fromCircle(
            center: moonCenter + const Offset(4.8, -3.0),
            radius: moonR * 0.90,
          ),
        ),
    );
    canvas.drawPath(
      moonPath,
      Paint()..color = p.bgPaper.withValues(alpha: 0.72),
    );
  }

  @override
  bool shouldRepaint(covariant _StarrySkyPainter oldDelegate) =>
      oldDelegate.p != p || oldDelegate.bottomMist != bottomMist;
}

/// Ink-black primary CTA pill matching desktop-iced `+ 新会话` / `允许本次`.
class InkPillButton extends StatelessWidget {
  final PaperPalette palette;
  final String label;
  final IconData? icon;
  final VoidCallback? onTap;
  final bool compact;
  final bool fullWidth;

  const InkPillButton({
    super.key,
    required this.palette,
    required this.label,
    this.icon,
    this.onTap,
    this.compact = false,
    this.fullWidth = false,
  });

  @override
  Widget build(BuildContext context) {
    final child = Container(
      decoration: BoxDecoration(
        color: onTap == null ? palette.ink4 : palette.ctaBg,
        borderRadius: BorderRadius.circular(999),
        boxShadow: onTap == null ? null : palette.cardShadow,
      ),
      child: Material(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(999),
        child: InkWell(
          onTap: onTap,
          borderRadius: BorderRadius.circular(999),
          child: Padding(
            padding: EdgeInsets.symmetric(
              horizontal: compact ? 13 : 18,
              vertical: compact ? 7 : 12,
            ),
            child: Row(
              mainAxisSize: fullWidth ? MainAxisSize.max : MainAxisSize.min,
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                if (icon != null) ...[
                  Icon(icon, size: compact ? 15 : 17, color: palette.ctaInk),
                  const SizedBox(width: 6),
                ],
                Text(
                  label,
                  style: TextStyle(
                    color: palette.ctaInk,
                    fontSize: compact ? 12.5 : 14,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
    return fullWidth ? SizedBox(width: double.infinity, child: child) : child;
  }
}
