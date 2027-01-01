import 'package:flutter/material.dart';

import '../screens/game_player_screen.dart';
import '../state/app_state.dart';

/// Draggable WeChat/QQ-style floating mini game capsule shown across QuickAgent
/// whenever a NES/GBA cartridge is still alive in the background.
/// Tap once to jump right back to the exact landscape frame; tap × to eject (拔卡).
class FloatingGameBubble extends StatefulWidget {
  final AppState state;
  const FloatingGameBubble({super.key, required this.state});

  @override
  State<FloatingGameBubble> createState() => _FloatingGameBubbleState();
}

class _FloatingGameBubbleState extends State<FloatingGameBubble> {
  double? _left;
  double? _top;

  @override
  Widget build(BuildContext context) {
    final session = widget.state.gameSession;
    return AnimatedBuilder(
      animation: session,
      builder: (context, _) {
        if (!session.hasCartridge || session.isInPlayerView) {
          return const SizedBox.shrink();
        }
        final mq = MediaQuery.of(context);
        final screenW = mq.size.width;
        final screenH = mq.size.height;
        const cardW = 166.0;
        const cardH = 54.0;

        final curLeft = (_left ?? (screenW - cardW - 12))
            .clamp(8.0, (screenW - cardW - 8).clamp(8.0, screenW));
        final curTop = (_top ?? (screenH * 0.68))
            .clamp(mq.padding.top + 54, (screenH - cardH - 24).clamp(60.0, screenH));

        final p = widget.state.palette;
        final frame = session.frameImage;

        return Positioned(
          left: curLeft,
          top: curTop,
          child: GestureDetector(
            onPanUpdate: (d) {
              setState(() {
                _left = (curLeft + d.delta.dx)
                    .clamp(8.0, (screenW - cardW - 8).clamp(8.0, screenW));
                _top = (curTop + d.delta.dy).clamp(
                  mq.padding.top + 54,
                  (screenH - cardH - 24).clamp(60.0, screenH),
                );
              });
            },
            onTap: () {
              Navigator.of(context).push(
                MaterialPageRoute<void>(
                  builder: (_) => GamePlayerScreen(
                    state: widget.state,
                    palette: widget.state.palette,
                    resumeActive: true,
                  ),
                ),
              );
            },
            child: Material(
              color: p.bgPaper.withValues(alpha: 0.96),
              borderRadius: BorderRadius.circular(18),
              elevation: 10,
              shadowColor: Colors.black.withValues(alpha: 0.22),
              child: Container(
                width: cardW,
                height: cardH,
                padding: const EdgeInsets.fromLTRB(7, 6, 6, 6),
                child: Row(
                  children: [
                    // Live tiny snapshot of the paused game screen
                    Container(
                      width: 48,
                      height: 40,
                      decoration: BoxDecoration(
                        color: const Color(0xFF0E1116),
                        borderRadius: BorderRadius.circular(10),
                      ),
                      clipBehavior: Clip.antiAlias,
                      child: frame != null
                          ? RawImage(
                              image: frame,
                              fit: BoxFit.cover,
                              filterQuality: FilterQuality.none,
                            )
                          : const Icon(
                              Icons.sports_esports_rounded,
                              size: 20,
                              color: Color(0xFF34D399),
                            ),
                    ),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Column(
                        mainAxisAlignment: MainAxisAlignment.center,
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            session.title.isEmpty ? '复古游戏机' : session.title,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              color: p.ink1,
                              fontSize: 11.5,
                              fontWeight: FontWeight.w700,
                            ),
                          ),
                          const SizedBox(height: 2),
                          Row(
                            children: [
                              Container(
                                width: 6,
                                height: 6,
                                decoration: BoxDecoration(
                                  color: p.brand,
                                  shape: BoxShape.circle,
                                ),
                              ),
                              const SizedBox(width: 4),
                              Text(
                                '点此回游戏',
                                style: TextStyle(
                                  color: p.brandDeep,
                                  fontSize: 10,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                            ],
                          ),
                        ],
                      ),
                    ),
                    GestureDetector(
                      onTap: () => session.ejectCartridge(),
                      behavior: HitTestBehavior.opaque,
                      child: Padding(
                        padding: const EdgeInsets.all(4),
                        child: Icon(
                          Icons.close_rounded,
                          size: 16,
                          color: p.ink3,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}
