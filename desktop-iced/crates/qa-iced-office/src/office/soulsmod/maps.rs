//! Tab 6: Zero-Unpack BHD5/BDT Dynamic VFS & AI Smithbox Map Studio (地图与零解包 VFS).

use super::metric_card;
use crate::state::{Message, SoulsModField, SoulsModMessage, SoulsModStudioState};
use crate::theme::{
    Palette, borderless_input, capsule_cut_radius, flat_button, flat_surface, rgba,
};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, scrollable, space, text, text_input};
use iced::{Alignment, Color, Element, Length, Padding};
use serde_json::Value;

const ICONIC_MAPS: &[(&str, &str, &str)] = &[
    ("m60_43_31_00", "摩恩城 (Castle Morne · 全纹理)", "啜泣半岛 · 含草地/城堡/树木"),
    ("m28_00_00_00", "米德拉府邸 (癫火之王别墅)", "DLC · 黄金树幽影"),
    ("m61_47_35_00", "谷底森林 (癫火空白深渊)", "DLC · 黄金树幽影"),
    ("m10_00_00_00", "史东薇尔城 (Stormveil)", "本体 · 禁马高发区"),
    ("m11_00_00_00", "王城罗德尔 (Leyndell)", "本体 · 174 禁马地面"),
    ("m11_10_00_00", "王城罗德尔地下下水道", "本体 · 含禁马立方体"),
    ("m12_03_00_00", "腐败湖 / 深根底层区域", "本体 · 6 禁马立方体"),
    ("m60_42_36_00", "宁姆格福 · 关卡前方", "本体 · 开放世界对照"),
];

pub(super) fn view_maps_tab<'a>(
    st: &'a SoulsModStudioState,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let ok_color = Color::from_rgb(0.14, 0.62, 0.36);
    let warn_color = Color::from_rgb(0.85, 0.52, 0.12);
    let err_color = Color::from_rgb(0.84, 0.24, 0.24);

    let vfs_gb = st
        .vfs_status
        .as_ref()
        .and_then(|v| v["total_bdt_gb"].as_f64())
        .map(|g| format!("{g:.1} GB (0 占盘)"))
        .unwrap_or_else(|| "未挂载".into());
    let vfs_entries = st
        .vfs_status
        .as_ref()
        .and_then(|v| v["total_vanilla_entries"].as_u64())
        .map(|n| n.to_string())
        .unwrap_or_else(|| "—".into());

    let map_parts = st
        .map_summary
        .as_ref()
        .and_then(|m| m["part_count"].as_u64())
        .map(|n| n.to_string())
        .unwrap_or_else(|| "—".into());

    let riding_lock_txt = if let Some(ref br) = st.batch_map_report {
        let hb = br["total_horse_block_regions"].as_u64().unwrap_or(0);
        let cd = br["total_collision_disable_torrent"].as_u64().unwrap_or(0);
        format!("{hb} 框 · {cd} 地")
    } else if let Some(ref ms) = st.map_summary {
        let hb = ms["horse_block_regions"].as_u64().unwrap_or(0);
        let cd = ms["collision_disable_torrent_count"].as_u64().unwrap_or(0);
        format!("{hb} 框 · {cd} 地")
    } else {
        "—".into()
    };

    let metrics = row![
        metric_card("零解包 VFS 挂载容量", vfs_gb, ok_color, p),
        metric_card("原版 + DLC 资产索引", vfs_entries, brand_deep, p),
        metric_card("当前地图部件 (Parts)", map_parts, ink1, p),
        metric_card("禁马限制 (立方体 · 地面)", riding_lock_txt, warn_color, p),
    ]
    .spacing(10);

    // Left column: Quick map picker + custom map ID + VFS mount button
    let mut map_list = column![].spacing(6).width(Length::Fill);
    for &(mid, label, tag) in ICONIC_MAPS {
        let active = st.map_id.eq_ignore_ascii_case(mid);
        map_list = map_list.push(
            button(
                column![
                    row![
                        text(label)
                            .size(11.8)
                            .font(if active { bold_font() } else { semibold_font() })
                            .shaping(text::Shaping::Advanced)
                            .color(if active { brand_deep } else { ink1 }),
                        space::horizontal(),
                    ],
                    row![
                        text(mid).size(10.4).font(mono_font()).color(ink3),
                        space::horizontal(),
                        text(tag)
                            .size(10.0)
                            .font(ui_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ],
                ]
                .spacing(2)
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .padding([8, 10])
            .style(flat_button(
                if active { p.brand_soft } else { p.bg_tint_solid },
                p.bg_tint_hover,
                ink1,
                10.0.into(),
            ))
            .on_press(Message::SoulsMod(SoulsModMessage::InspectMap(mid.into()))),
        );
    }

    let left_panel = container(
        column![
            row![
                text("热门地图 & 零解包 VFS")
                    .size(12.6)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                space::horizontal(),
                button(
                    text(if st.busy { "挂载中…" } else { "挂载 VFS" })
                        .size(10.6)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .padding([4, 10])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, ink1, 999.0.into()))
                .on_press(Message::SoulsMod(SoulsModMessage::MountVfs)),
            ]
            .align_y(Alignment::Center),
            row![
                container(
                    text_input("输入地图 ID，如 m28_00_00_00", &st.map_id)
                        .on_input(|v| Message::SoulsMod(SoulsModMessage::FieldChanged(SoulsModField::MapId, v)))
                        .size(11.4)
                        .padding([5, 8])
                        .style(borderless_input(p)),
                )
                .width(Length::Fill)
                .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
                button(
                    text("解析")
                        .size(11.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                )
                .padding([5, 11])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 8.0.into()))
                .on_press(Message::SoulsMod(SoulsModMessage::InspectMap(st.map_id.clone()))),
            ]
            .spacing(6),
            container(
                text_input("过滤部件 / 模型 / 区域名（如 Horse / c2030 / AEG）…", &st.map_filter)
                    .on_input(|v| Message::SoulsMod(SoulsModMessage::FieldChanged(SoulsModField::MapFilter, v)))
                    .size(11.0)
                    .padding([5, 8])
                    .style(borderless_input(p)),
            )
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
            scrollable(map_list).height(Length::Fill),
        ]
        .spacing(8)
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fixed(318.0))
    .height(Length::Fill)
    .padding(Padding::from([12, 12]))
    .style(move |_| flat_surface(p.bg_paper, 12.0.into()));

    // Right column: Action toolbar + Batch scan card + Inspected map detail
    let action_bar = container(
        row![
            button(
                text(format!("零解包加载 {} 进 Studio3D", st.map_id))
                    .size(11.6)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .padding([7, 13])
            .style(flat_button(brand, brand_deep, p.brand_ink, capsule_cut_radius()))
            .on_press(Message::SoulsMod(SoulsModMessage::LoadMapToStudio3D(
                st.map_id.clone()
            ))),
            button(
                text("一键拼接周边 3×3 区块")
                    .size(11.6)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([7, 13])
            .style(flat_button(
                p.brand_soft,
                p.bg_tint_hover,
                brand_deep,
                capsule_cut_radius(),
            ))
            .on_press(Message::SoulsMod(SoulsModMessage::LoadMapRegion3x3ToStudio3D(
                st.map_id.clone()
            ))),
            button(
                text("预演全图 634 张禁马扫描")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            )
            .padding([7, 11])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
            .on_press(Message::SoulsMod(SoulsModMessage::BatchEditMaps {
                preset: "unlock_riding_everywhere".into(),
                dry_run: true,
            })),
            button(
                text("一键无损解锁全图骑马")
                    .size(11.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(warn_color),
            )
            .padding([7, 11])
            .style(flat_button(
                Color::from_rgba(0.85, 0.52, 0.12, 0.14),
                Color::from_rgba(0.85, 0.52, 0.12, 0.24),
                warn_color,
                capsule_cut_radius(),
            ))
            .on_press(Message::SoulsMod(SoulsModMessage::BatchEditMaps {
                preset: "unlock_riding_everywhere".into(),
                dry_run: false,
            })),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding(Padding::from([10, 12]))
    .style(move |_| flat_surface(p.bg_paper, 12.0.into()));

    let mut detail_cards = column![].spacing(10).width(Length::Fill);

    if let Some(ref br) = st.batch_map_report {
        let ms = br["elapsed_ms"].as_u64().unwrap_or(0);
        let sc = br["scanned_maps"].as_u64().unwrap_or(0);
        let af = br["affected_maps"].as_u64().unwrap_or(0);
        let hb = br["total_horse_block_regions"].as_u64().unwrap_or(0);
        let cd = br["total_collision_disable_torrent"].as_u64().unwrap_or(0);
        let dry = br["dry_run"].as_bool().unwrap_or(true);

        let mut bcol = column![
            row![
                text(if dry {
                    "AI Smithbox 全图禁马预演报告"
                } else {
                    "AI Smithbox 全图禁马无损解锁已完成 ✓"
                })
                .size(12.6)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(if dry { ink1 } else { ok_color }),
                space::horizontal(),
                text(format!("{ms} ms · {sc} 张图 · 命中 {af} 张"))
                    .size(10.8)
                    .font(mono_font())
                    .color(brand_deep),
            ]
            .align_y(Alignment::Center),
            text(format!(
                "精准定位：{hb} 个 HorseRideOverride 禁马立方体（OverrideType 1→2） · {cd} 块 Collision.DisableTorrent 禁马地面（1→0），零索引漂移、免 RideAnywhere.dll。"
            ))
            .size(11.2)
            .font(ui_font())
            .shaping(text::Shaping::Advanced)
            .color(ink2),
        ]
        .spacing(5);

        if let Some(hits) = br["hits"].as_array() {
            for h in hits.iter().take(12) {
                let mid = h["map_id"].as_str().unwrap_or("").to_owned();
                let h_n = h["horse_block_regions_patched"].as_u64().unwrap_or(0);
                let c_n = h["collision_disable_torrent_patched"].as_u64().unwrap_or(0);
                bcol = bcol.push(
                    row![
                        text(mid.clone()).size(11.0).font(mono_font()).color(ink1),
                        text(format!("禁马立方体: {h_n} · 禁马地面: {c_n}"))
                            .size(10.8)
                            .font(ui_font())
                            .shaping(text::Shaping::Advanced)
                            .color(if h_n > 0 { err_color } else { ink3 }),
                        space::horizontal(),
                        button(
                            text("查看")
                                .size(10.2)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                        )
                        .padding([2, 8])
                        .style(flat_button(p.brand_soft, p.bg_tint_hover, ink1, 999.0.into()))
                        .on_press(Message::SoulsMod(SoulsModMessage::InspectMap(mid.clone()))),
                        button(
                            text("进 Studio3D")
                                .size(10.2)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(p.brand_ink),
                        )
                        .padding([2, 8])
                        .style(flat_button(brand, brand_deep, p.brand_ink, 999.0.into()))
                        .on_press(Message::SoulsMod(SoulsModMessage::LoadMapToStudio3D(mid))),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                );
            }
        }

        detail_cards = detail_cards.push(
            container(bcol)
                .width(Length::Fill)
                .padding(Padding::from([10, 14]))
                .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
        );
    }

    if let Some(ref ms) = st.map_summary {
        let mid = ms["map_id"].as_str().unwrap_or("");
        let src = ms["source"].as_str().unwrap_or("");
        let models = ms["model_count"].as_u64().unwrap_or(0);
        let parts = ms["part_count"].as_u64().unwrap_or(0);
        let regs = ms["region_count"].as_u64().unwrap_or(0);
        let hb = ms["horse_block_regions"].as_u64().unwrap_or(0);
        let cd = ms["collision_disable_torrent_count"].as_u64().unwrap_or(0);

        let mut mcol = column![
            row![
                text(format!("地图剖面：{mid}"))
                    .size(13.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                space::horizontal(),
                text(format!("来源：{src}"))
                    .size(10.6)
                    .font(mono_font())
                    .color(ok_color),
            ]
            .align_y(Alignment::Center),
            text(format!(
                "模型池 {models} · 部件 {parts} · 区域 {regs} · 禁马立方体 {hb} · 禁马地面 {cd}"
            ))
            .size(11.4)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink2),
        ]
        .spacing(6);

        if let Some(pt_map) = ms["part_type_counts"].as_object() {
            let summary_str = pt_map
                .iter()
                .map(|(k, v)| format!("{k}: {}", v.as_u64().unwrap_or(0)))
                .collect::<Vec<_>>()
                .join("  ·  ");
            mcol = mcol.push(
                text(format!("部件构成：{summary_str}"))
                    .size(10.8)
                    .font(mono_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            );
        }

        if let Some(sregs) = ms["sample_regions"].as_array() {
            for r in sregs.iter().take(10) {
                let rname = r["name"].as_str().unwrap_or("");
                let rtype = r["region_type_name"].as_str().unwrap_or("");
                let pos = r["position"]
                    .as_array()
                    .map(|a| {
                        format!(
                            "({:.1}, {:.1}, {:.1})",
                            a.first().and_then(Value::as_f64).unwrap_or(0.0),
                            a.get(1).and_then(Value::as_f64).unwrap_or(0.0),
                            a.get(2).and_then(Value::as_f64).unwrap_or(0.0),
                        )
                    })
                    .unwrap_or_default();
                let extra = match r["horse_ride_override"].as_u64() {
                    Some(1) => " [BLOCK RIDING 禁马]",
                    Some(2) => " [PERMIT RIDING 允许]",
                    _ => "",
                };
                mcol = mcol.push(
                    text(format!("  • [{rtype}] {rname} @ {pos}{extra}"))
                        .size(10.6)
                        .font(mono_font())
                        .shaping(text::Shaping::Advanced)
                        .color(if extra.contains("BLOCK") { err_color } else { ink3 }),
                );
            }
        }

        detail_cards = detail_cards.push(
            container(mcol)
                .width(Length::Fill)
                .padding(Padding::from([10, 14]))
                .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
        );
    } else if st.batch_map_report.is_none() {
        detail_cards = detail_cards.push(
            container(
                column![
                    text("零解包动态地图工坊（AI Smithbox）")
                        .size(15.0)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    text("免 UXM 62GB 硬盘解包，直接按需流式读取原版 Data0~3 + DLC.bdt 与法魂覆盖层。点击左侧任意地图即可查看部件/禁马立方体，或直接「零解包加载进 Studio3D」在 PBR 3D 视口中实时漫游与改造。")
                        .size(12.0)
                        .font(ui_font())
                        .shaping(text::Shaping::Advanced)
                        .align_x(iced::alignment::Horizontal::Center)
                        .color(ink2),
                ]
                .spacing(10)
                .align_x(Alignment::Center)
                .max_width(640),
            )
            .width(Length::Fill)
            .padding(Padding::from([42, 24]))
            .align_x(Alignment::Center)
            .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
        );
    }

    let right_col = column![
        action_bar,
        scrollable(detail_cards).height(Length::Fill),
    ]
    .spacing(10)
    .width(Length::Fill)
    .height(Length::Fill);

    column![
        metrics,
        row![left_panel, right_col]
            .spacing(10)
            .width(Length::Fill)
            .height(Length::Fill),
    ]
    .spacing(10)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}
