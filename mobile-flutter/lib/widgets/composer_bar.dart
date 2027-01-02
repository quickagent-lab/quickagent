import 'package:flutter/material.dart';
import '../models/ai_models.dart';
import '../theme/paper_tone.dart';

/// Borderless Gemini-inspired floating Pure-Paper composer pill.
class QaComposerBar extends StatelessWidget {
  final PaperPalette palette;
  final TextEditingController controller;
  final String placeholder;
  final AiWorkMode mode;
  final String contextChipLabel;
  final VoidCallback? onTapContextChip;
  final AiPermissionMode permissionMode;
  final ValueChanged<AiPermissionMode> onChangePermission;
  final String modelName;
  final List<String> availableModels;
  final ValueChanged<String> onChangeModel;
  final VoidCallback onSend;

  const QaComposerBar({
    super.key,
    required this.palette,
    required this.controller,
    required this.placeholder,
    required this.mode,
    required this.contextChipLabel,
    this.onTapContextChip,
    required this.permissionMode,
    required this.onChangePermission,
    required this.modelName,
    required this.availableModels,
    required this.onChangeModel,
    required this.onSend,
  });

  @override
  Widget build(BuildContext context) {
    final p = palette;
    final permCoral = permissionMode.isDangerous;
    final showContextChip = contextChipLabel.trim().isNotEmpty;

    return Container(
      padding: const EdgeInsets.fromLTRB(14, 4, 14, 12),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          // Floating pure-white shadow composer card (zero borders!)
          Container(
            padding: const EdgeInsets.fromLTRB(14, 10, 10, 9),
            decoration: BoxDecoration(
              color: p.bgPaper,
              borderRadius: BorderRadius.circular(24),
              boxShadow: p.floatShadow,
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                if (showContextChip) ...[
                  InkWell(
                    onTap: onTapContextChip,
                    borderRadius: BorderRadius.circular(999),
                    child: Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 9,
                        vertical: 3.5,
                      ),
                      decoration: BoxDecoration(
                        color: p.brandMist,
                        borderRadius: BorderRadius.circular(999),
                      ),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Container(
                            width: 6,
                            height: 6,
                            decoration: BoxDecoration(
                              color: p.brand,
                              shape: BoxShape.circle,
                            ),
                          ),
                          const SizedBox(width: 6),
                          Flexible(
                            child: Text(
                              contextChipLabel,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                color: p.brandDeep,
                                fontSize: 11.5,
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                          ),
                          Icon(
                            Icons.keyboard_arrow_down_rounded,
                            size: 14,
                            color: p.brandDeep,
                          ),
                        ],
                      ),
                    ),
                  ),
                  const SizedBox(height: 6),
                ],
                TextField(
                  controller: controller,
                  minLines: 1,
                  maxLines: 4,
                  textInputAction: TextInputAction.send,
                  onSubmitted: (_) => onSend(),
                  style: TextStyle(color: p.ink1, fontSize: 14, height: 1.4),
                  decoration: InputDecoration(
                    hintText: placeholder,
                    hintStyle: TextStyle(color: p.ink3, fontSize: 13.5),
                    border: InputBorder.none,
                    isDense: true,
                    contentPadding: const EdgeInsets.symmetric(vertical: 4),
                  ),
                ),
                const SizedBox(height: 8),
                Row(
                  children: [
                    InkWell(
                      onTap: () => ScaffoldMessenger.of(context).showSnackBar(
                        const SnackBar(content: Text('可附加图片、Markdown 或引用远程源码行')),
                      ),
                      borderRadius: BorderRadius.circular(999),
                      child: Padding(
                        padding: const EdgeInsets.all(4),
                        child: Icon(Icons.add_rounded, size: 20, color: p.ink2),
                      ),
                    ),
                    const SizedBox(width: 6),
                    PopupMenuButton<AiPermissionMode>(
                      onSelected: onChangePermission,
                      color: p.bgPaper,
                      itemBuilder: (_) => AiPermissionMode.values
                          .map(
                            (m) => PopupMenuItem(
                              value: m,
                              child: Row(
                                children: [
                                  Icon(
                                    m.isDangerous
                                        ? Icons.bolt_rounded
                                        : Icons.shield_outlined,
                                    size: 15,
                                    color: m.isDangerous ? p.coral : p.brandDeep,
                                  ),
                                  const SizedBox(width: 8),
                                  Text(
                                    m.label,
                                    style: TextStyle(
                                      color: p.ink1,
                                      fontSize: 13,
                                      fontWeight: m == permissionMode
                                          ? FontWeight.w600
                                          : FontWeight.w400,
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          )
                          .toList(),
                      child: Container(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 9,
                          vertical: 4.5,
                        ),
                        decoration: BoxDecoration(
                          color: permCoral ? p.coralSoft : p.brandMist,
                          borderRadius: BorderRadius.circular(999),
                        ),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(
                              permCoral
                                  ? Icons.bolt_rounded
                                  : Icons.shield_outlined,
                              size: 13,
                              color: permCoral ? p.coral : p.brandDeep,
                            ),
                            const SizedBox(width: 4),
                            Text(
                              permissionMode.label,
                              style: TextStyle(
                                color: permCoral ? p.coral : p.brandDeep,
                                fontSize: 11.5,
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                            Icon(
                              Icons.keyboard_arrow_down_rounded,
                              size: 14,
                              color: permCoral ? p.coral : p.brandDeep,
                            ),
                          ],
                        ),
                      ),
                    ),
                    const Spacer(),
                    PopupMenuButton<String>(
                      onSelected: onChangeModel,
                      color: p.bgPaper,
                      itemBuilder: (_) => availableModels
                          .map(
                            (m) => PopupMenuItem(
                              value: m,
                              child: Text(
                                m,
                                style: TextStyle(
                                  color: p.ink1,
                                  fontSize: 13,
                                  fontWeight: m == modelName
                                      ? FontWeight.w600
                                      : FontWeight.w400,
                                ),
                              ),
                            ),
                          )
                          .toList(),
                      child: Padding(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 6,
                          vertical: 4,
                        ),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Container(
                              width: 6,
                              height: 6,
                              decoration: BoxDecoration(
                                color: p.brand,
                                shape: BoxShape.circle,
                              ),
                            ),
                            const SizedBox(width: 5),
                            ConstrainedBox(
                              constraints: const BoxConstraints(maxWidth: 96),
                              child: Text(
                                modelName,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  color: p.ink2,
                                  fontSize: 11.5,
                                  fontWeight: FontWeight.w500,
                                ),
                              ),
                            ),
                            Icon(
                              Icons.keyboard_arrow_down_rounded,
                              size: 14,
                              color: p.ink3,
                            ),
                          ],
                        ),
                      ),
                    ),
                    const SizedBox(width: 4),
                    Material(
                      color: p.ctaBg,
                      shape: const CircleBorder(),
                      child: InkWell(
                        onTap: onSend,
                        customBorder: const CircleBorder(),
                        child: Padding(
                          padding: const EdgeInsets.all(8),
                          child: Icon(
                            Icons.arrow_upward_rounded,
                            size: 16,
                            color: p.ctaInk,
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}
