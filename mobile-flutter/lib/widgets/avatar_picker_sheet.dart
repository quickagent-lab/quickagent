import 'package:flutter/material.dart';

import '../state/app_state.dart';
import '../widgets/common_widgets.dart';

const List<(String id, String label)> kPresetAvatars = [
  ('av_cat', '橘猫'),
  ('av_shiba', '柴犬'),
  ('av_bunny', '白兔'),
  ('av_panda', '熊猫'),
  ('av_fox', '赤狐'),
  ('av_owl', '猫头鹰'),
  ('av_bear', '小熊'),
  ('av_corgi', '柯基'),
  ('av_koala', '考拉'),
  ('av_penguin', '企鹅'),
  ('av_capy', '水豚'),
  ('av_sprout', '嫩芽'),
  ('av_bot', '机甲'),
  ('av_astro', '宇航员'),
  ('av_dino', '恐龙'),
  ('av_frog', '青蛙'),
  ('av_ragdoll', '布偶猫'),
  ('av_labrador', '拉布拉多'),
  ('av_hermitcrab', '寄居蟹'),
  ('av_dalang', '大狼'),
];

Future<void> showAvatarPickerSheet(BuildContext context, AppState state) async {
  final p = state.palette;
  await showModalBottomSheet<void>(
    context: context,
    backgroundColor: p.bgPaper,
    isScrollControlled: true,
    shape: const RoundedRectangleBorder(
      borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
    ),
    builder: (ctx) => SafeArea(
      top: false,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(18, 12, 18, 20),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Center(
              child: Container(
                width: 36,
                height: 4,
                margin: const EdgeInsets.only(bottom: 14),
                decoration: BoxDecoration(
                  color: p.ink4.withValues(alpha: 0.5),
                  borderRadius: BorderRadius.circular(999),
                ),
              ),
            ),
            Row(
              children: [
                Text(
                  '更换我的头像',
                  style: TextStyle(
                    color: p.ink1,
                    fontSize: 16,
                    fontWeight: FontWeight.w700,
                  ),
                ),
                const Spacer(),
                TextButton(
                  onPressed: () async {
                    Navigator.pop(ctx);
                    final err = await state.updateMyAvatar('');
                    if (context.mounted) {
                      ScaffoldMessenger.of(context).showSnackBar(
                        SnackBar(
                          content: Text(err ?? '已恢复为默认首字头像'),
                        ),
                      );
                    }
                  },
                  child: Text(
                    '恢复首字',
                    style: TextStyle(color: p.ink3, fontSize: 12.5),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 10),
            SizedBox(
              height: 300,
              child: GridView.builder(
                gridDelegate: const SliverGridDelegateWithFixedCrossAxisCount(
                  crossAxisCount: 5,
                  mainAxisSpacing: 10,
                  crossAxisSpacing: 10,
                  childAspectRatio: 0.82,
                ),
                itemCount: kPresetAvatars.length,
                itemBuilder: (_, i) {
                  final (id, label) = kPresetAvatars[i];
                  final spec = 'preset:$id';
                  final selected = state.meAvatar == spec ||
                      state.meAvatar == id ||
                      state.meAvatar == id.replaceFirst('av_', '');
                  return InkWell(
                    onTap: () async {
                      Navigator.pop(ctx);
                      final err = await state.updateMyAvatar(spec);
                      if (context.mounted) {
                        ScaffoldMessenger.of(context).showSnackBar(
                          SnackBar(
                            content: Text(err ?? '头像已同步到服务器（$label）'),
                          ),
                        );
                      }
                    },
                    borderRadius: BorderRadius.circular(14),
                    child: Container(
                      padding: const EdgeInsets.symmetric(vertical: 6),
                      decoration: BoxDecoration(
                        color: selected ? p.brandMist : p.bgTint,
                        borderRadius: BorderRadius.circular(14),
                        boxShadow: selected ? p.activeShadow : null,
                      ),
                      child: Column(
                        mainAxisAlignment: MainAxisAlignment.center,
                        children: [
                          QaAvatar(avatarKey: spec, name: label, size: 42),
                          const SizedBox(height: 4),
                          Text(
                            label,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              color: selected ? p.brandDeep : p.ink2,
                              fontSize: 10.5,
                              fontWeight:
                                  selected ? FontWeight.w700 : FontWeight.w500,
                            ),
                          ),
                        ],
                      ),
                    ),
                  );
                },
              ),
            ),
          ],
        ),
      ),
    ),
  );
}
