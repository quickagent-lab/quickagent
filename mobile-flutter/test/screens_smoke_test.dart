import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:quickagent_mobile/main.dart';
import 'package:quickagent_mobile/models/game_models.dart';
import 'package:quickagent_mobile/models/hub_models.dart';
import 'package:quickagent_mobile/screens/home_shell.dart';
import 'package:quickagent_mobile/services/emu_engine.dart';
import 'package:quickagent_mobile/services/hub_client.dart';
import 'package:quickagent_mobile/services/netplay_transport.dart';
import 'package:quickagent_mobile/state/app_state.dart';
import 'package:quickagent_mobile/widgets/common_widgets.dart';
import 'package:shared_preferences/shared_preferences.dart';

void main() {
  test('HubApiClient private IP check works in pure Dart (Web-safe)', () {
    expect(HubApiClient.isPrivateOrLocalHost('192.168.99.122'), isTrue);
    expect(HubApiClient.isPrivateOrLocalHost('10.254.0.1'), isTrue);
    expect(HubApiClient.isPrivateOrLocalHost('100.64.1.2'), isTrue);
    expect(HubApiClient.isPrivateOrLocalHost('localhost'), isTrue);
    expect(HubApiClient.isPrivateOrLocalHost('144.202.117.184'), isFalse);
  });

  test('Avatar preset spec resolves Hub v2 preset:av_* keys cleanly', () {
    expect(avatarAssetForKey('preset:av_cat'), 'assets/avatars/av_cat.png');
    expect(avatarAssetForKey('av_owl'), 'assets/avatars/av_owl.png');
    expect(avatarAssetForKey(''), isNull);
    expect(avatarAssetForKey('custom:v1'), isNull);
  });

  test('materialSvgForFile resolves Dart, Gradle, APK and extended language icons', () {
    expect(materialSvgForFile('lib/main.dart'), 'assets/material-icons/dart.svg');
    expect(materialSvgForFile('android/app/build.gradle.kts'), 'assets/material-icons/gradle.svg');
    expect(materialSvgForFile('app-release.apk'), 'assets/material-icons/android.svg');
    expect(materialSvgForFile('Program.cs'), 'assets/material-icons/csharp.svg');
    expect(materialSvgForFile('api/hub.proto'), 'assets/material-icons/proto.svg');
    expect(materialSvgForFile('deploy.ps1'), 'assets/material-icons/powershell.svg');
    expect(materialSvgForFile('CMakeLists.txt'), 'assets/material-icons/cmake.svg');
    expect(materialSvgForFile('libqa_emu.so'), 'assets/material-icons/exe.svg');
  });

  test('HubGameInvite & Netplay binary codec round-trip cleanly', () {
    const inv = HubGameInvite(
      roomId: 'np_abc123',
      system: 'nes',
      title: '热血物语',
      hostName: '梁辰',
    );
    final encoded = inv.encodeMessageText();
    final parsed = HubGameInvite.tryParse(encoded);
    expect(parsed, isNotNull);
    expect(parsed!.roomId, 'np_abc123');
    expect(parsed.title, '热血物语');
    expect(parsed.hostName, '梁辰');

    if (NetplayTransport.isSupported) {
      final rgba = Uint8List.fromList([
        255, 0, 128, 255,
        10, 200, 30, 255,
        0, 0, 0, 255,
        255, 255, 255, 255,
      ]);
      final pkt = NetplayTransport.encodeVideoPacket(7, 2, 2, rgba);
      final dec = NetplayTransport.decodeVideoPacket(pkt);
      expect(dec, isNotNull);
      expect(dec!.seq, 7);
      expect(dec.width, 2);
      expect(dec.height, 2);
      expect(dec.rgba, rgba);

      final pcm = Uint8List.fromList([1, 2, 3, 4, 5, 6]);
      final apkt = NetplayTransport.encodeAudioPacket(44100, pcm);
      final adec = NetplayTransport.decodeAudioPacket(apkt);
      expect(adec, isNotNull);
      expect(adec!.sampleRate, 44100);
      expect(adec.pcmBytes, pcm);
    }
  });

  test('HubGameItem & EmuButtons bitmasks match native ABI', () {
    final gba = HubGameItem.fromJson({
      'platform': 'gba',
      'file': 'goldensun.gba',
      'title': 'goldensun',
      'size': 8388608,
    });
    expect(gba.isPlayablePhase1, isTrue);
    expect(gba.cacheKey, 'gba/goldensun.gba');
    expect(gba.displayTitle, '黄金太阳：开启的封印');
    expect(gba.subtitle, 'Golden Sun');
    expect(gba.matchesQuery('黄金太阳'), isTrue);
    expect(gba.matchesQuery('golden'), isTrue);

    final poke = HubGameItem.fromJson({
      'platform': 'gba',
      'file': 'pokemonemerald.gba',
      'title': 'pokemonemerald',
      'size': 16777216,
    });
    expect(poke.displayTitle, '宝可梦：绿宝石');
    expect(poke.matchesQuery('口袋妖怪'), isTrue);
    expect(poke.matchesQuery('emerald'), isTrue);

    expect(EmuSystem.fromPlatform(gba.platform), EmuSystem.gba);
    expect(EmuButtons.a, 1 << 0);
    expect(EmuButtons.r, 1 << 9);
    expect(EmuButtons.turboB, 1 << 11);
  });

  testWidgets('Demo mode renders AI Drawer, all 3 tabs, remote Diff, and borderless Me screen',
      (WidgetTester tester) async {
    SharedPreferences.setMockInitialValues({});
    tester.view.physicalSize = const Size(412, 860);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);

    await tester.pumpWidget(const QuickAgentMobileApp());
    await tester.pumpAndSettle();

    // Login screen shows server switcher and no longer shows the removed demo button
    expect(find.text('QuickAgent'), findsOneWidget);
    expect(find.text('先看演示界面（离线体验全部页面）'), findsNothing);

    final state = AppState()..enterDemoMode();
    addTearDown(state.dispose);
    await tester.pumpWidget(
      AnimatedBuilder(
        animation: state,
        builder: (_, __) => MaterialApp(home: HomeShell(state: state)),
      ),
    );
    await tester.pumpAndSettle();

    // Switch between Cloud and Remote PC via top header switcher!
    await tester.tap(find.byKey(const Key('ai_mode_switcher')));
    await tester.pumpAndSettle();
    expect(find.text('切换运行模式'), findsOneWidget);
    expect(find.text('云端 QuickAgent'), findsOneWidget);
    await tester.tap(find.text('Win11 台式机'));
    await tester.pumpAndSettle();
    expect(find.text('代码'), findsOneWidget);

    // Open Gemini-style AI Left Drawer in Remote mode: shows ONLY remote PC workspaces!
    await tester.tap(find.byKey(const Key('ai_drawer_btn')));
    await tester.pumpAndSettle();
    expect(find.text('远程电脑工作区'), findsOneWidget);
    expect(find.text('云端对话'), findsNothing);
    expect(find.text('codex-workspace-mcp'), findsOneWidget);

    // Select a remote session from Drawer
    await tester.tap(find.text('拉取远程代码，修好 Hub 下载暂停续传'));
    await tester.pumpAndSettle();
    expect(find.text('代码'), findsOneWidget);

    // Open Remote Code Diff screen (with real desktop-iced SVG file icons)
    await tester.tap(find.text('代码'));
    await tester.pumpAndSettle();
    expect(find.text('引用此 Diff 问电脑 AI'), findsOneWidget);

    await tester.tap(find.text('工作区文件'));
    await tester.pumpAndSettle();
    expect(find.text('引用选中行让电脑 AI 修改'), findsOneWidget);

    // Back to HomeShell
    await tester.tap(find.byIcon(Icons.chevron_left_rounded));
    await tester.pumpAndSettle();

    // Open 聊天 (Chat + Drive) via top-right chat icon with unread badge
    expect(find.byKey(const Key('header_chat_btn')), findsOneWidget);
    await tester.tap(find.byKey(const Key('header_chat_btn')));
    await tester.pumpAndSettle();
    expect(find.text('我的私密云盘'), findsOneWidget);

    await tester.tap(find.text('云盘'));
    await tester.pumpAndSettle();
    expect(find.text('Flutter架构设计.md'), findsOneWidget);
    expect(find.text('+ 文件夹'), findsOneWidget);

    await tester.tap(find.text('好友'));
    await tester.pumpAndSettle();
    expect(find.text('同服同事 (3)'), findsOneWidget);

    // Open redesigned borderless Me screen via top-right Avatar, Avatar picker & PaperTone switch
    await tester.tap(find.byKey(const Key('hub_avatar_btn')));
    await tester.pumpAndSettle();
    expect(find.text('复古游戏机'), findsOneWidget);

    await tester.tap(find.byKey(const Key('me_avatar_btn')));
    await tester.pumpAndSettle();
    expect(find.text('更换我的头像'), findsOneWidget);
    await tester.tap(find.text('柴犬'));
    await tester.pumpAndSettle();

    await tester.tap(find.text('深松墨'));
    await tester.pumpAndSettle();

    // Open Retro Console from Me screen
    await tester.scrollUntilVisible(find.text('复古游戏机'), 200);
    await tester.tap(find.text('复古游戏机'));
    await tester.pumpAndSettle();
    expect(find.text('导入本地卡带'), findsOneWidget);
  });
}
