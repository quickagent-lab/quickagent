//! Tab 6: Dedicated Elden Ring Zero-Unpack 3D Map Studio & Model Injector (地图与 3D 视口).
//!
//! Embeds the reusable general-purpose `quick3d` WGPU GPU-instanced PBR viewport directly
//! inside SoulsMod Studio while keeping all Elden Ring-specific MSBE, HorseRideOverride,
//! and custom FLVER2/TPF/geombnd injection controls cleanly separated from generic Studio3D.

use crate::office::studio3d::viewport::view_embedded_3d_viewport;
use crate::state::{Message, SoulsModField, SoulsModMessage, SoulsModStudioState};
use crate::theme::{
    Palette, borderless_input, capsule_cut_radius, flat_button, flat_surface, rgba,
};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, scrollable, space, text, text_input};
use iced::{Alignment, Color, Element, Length, Padding};
use qa_3d_core::ShadingMode;

const ICONIC_MAPS: &[(&str, &str, &str)] = &[
    ("m60_43_31_00", "摩恩城 (Castle Morne)", "啜泣半岛 · 城堡/草地/悬崖"),
    ("m28_00_00_00", "米德拉府邸 (癫火别墅)", "DLC · 黄金树幽影"),
    ("m61_47_35_00", "谷底森林 (癫火深渊)", "DLC · 黄金树幽影"),
    ("m10_00_00_00", "史东薇尔城 (Stormveil)", "本体 · 禁马高发区"),
    ("m11_00_00_00", "王城罗德尔 (Leyndell)", "本体 · 174 禁马地面"),
    ("m11_10_00_00", "王城地下下水道", "本体 · 含禁马立方体"),
    ("m12_03_00_00", "腐败湖 / 深根底层", "本体 · 6 禁马立方体"),
    ("m60_42_36_00", "宁姆格福 · 关卡前方", "本体 · 开放世界对照"),
];

pub(super) fn view_maps_tab<'a>(
    st: &'a SoulsModStudioState,
    software: bool,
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
    let is_dark = p.bg_paper.r < 0.3;
    let gold_ink = if is_dark {
        Color::from_rgb(0.98, 0.80, 0.38)
    } else {
        Color::from_rgb(0.58, 0.34, 0.05)
    };
    let gold_bg = Color::from_rgba(0.95, 0.68, 0.22, if is_dark { 0.22 } else { 0.16 });
    let gold_hover = Color::from_rgba(0.95, 0.68, 0.22, 0.30);

    let vfs_badge = if st.vfs_maps_total > 0 {
        format!("已索引 {} 图 ✓", st.vfs_maps_total)
    } else if let Some(g) = st.vfs_status.as_ref().and_then(|v| v["total_bdt_gb"].as_f64()) {
        format!("VFS {g:.1} GB ✓")
    } else {
        "挂载并扫描全图".into()
    };

    let region_pill = |label: &'static str| {
        let on = st.map_region_filter == label;
        button(
            text(label)
                .size(9.8)
                .font(if on { bold_font() } else { ui_font() })
                .shaping(text::Shaping::Advanced)
                .color(if on { brand_deep } else { ink2 }),
        )
        .padding([3, 7])
        .style(flat_button(
            if on { p.brand_soft } else { p.bg_tint_solid },
            p.bg_tint_hover,
            ink1,
            999.0.into(),
        ))
        .on_press(Message::SoulsMod(SoulsModMessage::SetMapRegionFilter(label.into())))
    };

    // ── Left Column (282px): Full 900+ Map Browser (Search + Region Filter) ──
    let mut map_list = column![].spacing(5).width(Length::Fill);
    let q_low = st.map_search_query.trim().to_ascii_lowercase();
    let reg_f = st.map_region_filter.as_str();
    let mut matched_count = 0usize;

    if !st.vfs_maps.is_empty() {
        for item in &st.vfs_maps {
            let mid = item["map_id"].as_str().unwrap_or("");
            let name = item["display_name"].as_str().unwrap_or(mid);
            let region = item["region"].as_str().unwrap_or("");
            let source = item["source"].as_str().unwrap_or("Vanilla");
            let is_ow = item["is_overworld"].as_bool().unwrap_or(false);

            // Region pill filter
            let reg_ok = match reg_f {
                "全部" => true,
                "开放世界" => is_ow,
                "地下/洞窟" => region == "地下世界" || region == "墓地/洞窟/神授塔",
                "法魂覆盖" => source == "ModAOverlay" || source == "OutputOverlay",
                other => region == other,
            };
            if !reg_ok {
                continue;
            }
            if !q_low.is_empty() {
                let hay = format!(
                    "{} {} {} {}",
                    mid.to_ascii_lowercase(),
                    name.to_ascii_lowercase(),
                    region.to_ascii_lowercase(),
                    source.to_ascii_lowercase()
                );
                if !hay.contains(&q_low) {
                    continue;
                }
            }
            matched_count += 1;
            if matched_count > 120 {
                continue;
            }

            let active = st.map_id.eq_ignore_ascii_case(mid);
            let (src_lbl, src_col) = match source {
                "OutputOverlay" => ("已改", ok_color),
                "ModAOverlay" => ("法魂", warn_color),
                "DLC" => ("DLC", Color::from_rgb(0.56, 0.34, 0.88)),
                _ => ("原版", ink3),
            };

            let mid_owned = mid.to_owned();
            let mid_3d = mid.to_owned();
            map_list = map_list.push(
                container(
                    row![
                        button(
                            column![
                                text(name.to_owned())
                                    .size(11.1)
                                    .font(if active { bold_font() } else { semibold_font() })
                                    .shaping(text::Shaping::Advanced)
                                    .color(if active { brand_deep } else { ink1 }),
                                row![
                                    text(mid_owned.clone()).size(9.8).font(mono_font()).color(ink3),
                                    text("·").size(9.8).color(ink3),
                                    text(region.to_owned())
                                        .size(9.5)
                                        .font(ui_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink3),
                                    space::horizontal(),
                                    text(src_lbl)
                                        .size(9.4)
                                        .font(semibold_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(src_col),
                                ]
                                .spacing(4)
                                .align_y(Alignment::Center),
                            ]
                            .spacing(2)
                            .width(Length::Fill),
                        )
                        .width(Length::Fill)
                        .padding([6, 8])
                        .style(flat_button(
                            Color::TRANSPARENT,
                            Color::TRANSPARENT,
                            ink1,
                            8.0.into(),
                        ))
                        .on_press(Message::SoulsMod(SoulsModMessage::InspectMap(mid_owned))),
                        button(
                            text("3D")
                                .size(9.8)
                                .font(bold_font())
                                .color(if active { p.brand_ink } else { brand_deep }),
                        )
                        .padding([4, 7])
                        .style(flat_button(
                            if active { brand } else { p.brand_soft },
                            brand_deep,
                            p.brand_ink,
                            7.0.into(),
                        ))
                        .on_press(Message::SoulsMod(SoulsModMessage::LoadMapToStudio3D(mid_3d))),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                )
                .padding(Padding::from([1, 4]))
                .style(move |_| {
                    flat_surface(
                        if active { p.brand_soft } else { p.bg_tint_solid },
                        9.0.into(),
                    )
                }),
            );
        }
        if matched_count > 120 {
            map_list = map_list.push(
                text(format!("已显示前 120 / {matched_count} 张，输入关键词可快速精确定位…"))
                    .size(10.0)
                    .font(ui_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            );
        }
    } else {
        for &(mid, label, tag) in ICONIC_MAPS {
            let active = st.map_id.eq_ignore_ascii_case(mid);
            matched_count += 1;
            map_list = map_list.push(
                button(
                    column![
                        text(label)
                            .size(11.4)
                            .font(if active { bold_font() } else { semibold_font() })
                            .shaping(text::Shaping::Advanced)
                            .color(if active { brand_deep } else { ink1 }),
                        row![
                            text(mid).size(10.0).font(mono_font()).color(ink3),
                            space::horizontal(),
                            text(tag)
                                .size(9.6)
                                .font(ui_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        ],
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                )
                .width(Length::Fill)
                .padding([7, 9])
                .style(flat_button(
                    if active { p.brand_soft } else { p.bg_tint_solid },
                    p.bg_tint_hover,
                    ink1,
                    9.0.into(),
                ))
                .on_press(Message::SoulsMod(SoulsModMessage::InspectMap(mid.into()))),
            );
        }
    }

    let count_hint = if st.vfs_maps_total > 0 {
        format!("匹配 {matched_count} / {} 张地图（点行选图 · 点 3D 秒开）", st.vfs_maps_total)
    } else {
        "点右上角挂载 VFS 解锁全图 900+ 地图列表".into()
    };

    let left_panel = container(
        column![
            row![
                text("全图浏览器")
                    .size(12.2)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                space::horizontal(),
                button(
                    text(if st.busy { "挂载中…".to_owned() } else { vfs_badge })
                        .size(9.8)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(if st.vfs_maps_total > 0 || st.vfs_status.is_some() { ok_color } else { brand_deep }),
                )
                .padding([3, 8])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, ink1, 999.0.into()))
                .on_press(Message::SoulsMod(SoulsModMessage::MountVfs)),
            ]
            .align_y(Alignment::Center),
            container(
                text_input("搜地名 / 区域 / ID（圣树·火山·幽影城）", &st.map_search_query)
                    .on_input(|v| Message::SoulsMod(SoulsModMessage::FieldChanged(SoulsModField::MapSearchQuery, v)))
                    .size(10.8)
                    .padding([5, 7])
                    .style(borderless_input(p)),
            )
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
            row![
                region_pill("全部"),
                region_pill("大型箱庭"),
                region_pill("DLC 黄金树幽影"),
            ]
            .spacing(4),
            row![
                region_pill("开放世界"),
                region_pill("地下/洞窟"),
                region_pill("法魂覆盖"),
            ]
            .spacing(4),
            text(count_hint)
                .size(9.8)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            scrollable(map_list).height(Length::Fill),
        ]
        .spacing(6)
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fixed(282.0))
    .height(Length::Fill)
    .padding(Padding::from([10, 10]))
    .style(move |_| flat_surface(p.bg_paper, 12.0.into()));

    // ── Center Column (Fill): Action Toolbar + Embedded WGPU 3D Viewport ─────
    let cur_shading = st
        .map_3d
        .as_ref()
        .map(|s| s.scene.shading)
        .unwrap_or(ShadingMode::Rendered);

    let shade_btn = |label: &'static str, mode: ShadingMode| {
        let on = cur_shading == mode;
        button(
            text(label)
                .size(10.4)
                .font(if on { bold_font() } else { ui_font() })
                .shaping(text::Shaping::Advanced)
                .color(if on { brand_deep } else { ink2 }),
        )
        .padding([4, 8])
        .style(flat_button(
            if on { p.brand_soft } else { p.bg_tint_solid },
            p.bg_tint_hover,
            ink1,
            7.0.into(),
        ))
        .on_press(Message::SoulsMod(SoulsModMessage::MapViewportSetShading(mode)))
    };

    let top_toolbar = container(
        row![
            button(
                text(format!("加载 {} 3D", st.map_id))
                    .size(11.2)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .padding([6, 11])
            .style(flat_button(brand, brand_deep, p.brand_ink, capsule_cut_radius()))
            .on_press(Message::SoulsMod(SoulsModMessage::LoadMapToStudio3D(
                st.map_id.clone()
            ))),
            button(
                text("一键拼接周边 3×3 区块")
                    .size(11.2)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([6, 11])
            .style(flat_button(
                p.brand_soft,
                p.bg_tint_hover,
                brand_deep,
                capsule_cut_radius(),
            ))
            .on_press(Message::SoulsMod(SoulsModMessage::LoadMapRegion3x3ToStudio3D(
                st.map_id.clone()
            ))),
            space::horizontal(),
            shade_btn("白模", ShadingMode::Clay),
            shade_btn("材质", ShadingMode::Material),
            shade_btn("写实", ShadingMode::Rendered),
            button(
                text("重置视角")
                    .size(10.4)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([4, 8])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 7.0.into()))
            .on_press(Message::SoulsMod(SoulsModMessage::MapViewportResetView)),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding(Padding::from([8, 10]))
    .style(move |_| flat_surface(p.bg_paper, 12.0.into()));

    let viewport_area: Element<'a, Message> = if let Some(ref map_3d) = st.map_3d {
        let label = if st.map_3d_label.is_empty() {
            st.map_id.as_str()
        } else {
            st.map_3d_label.as_str()
        };
        view_embedded_3d_viewport(
            map_3d,
            software,
            p,
            label,
            |dx, dy| Message::SoulsMod(SoulsModMessage::MapViewportOrbit(dx, dy)),
            |dx, dy| Message::SoulsMod(SoulsModMessage::MapViewportPan(dx, dy)),
            |dz| Message::SoulsMod(SoulsModMessage::MapViewportZoom(dz)),
        )
    } else {
        container(
            column![
                text("法环专用零解包 3D 地图视口（内嵌 Quick3D WGPU 引擎）")
                    .size(14.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text("直接在本工作台实时渲染 2,600 万面 GPU 硬件实例化真纹理法环开放世界，无需跳转通用 Studio3D，也无需 UXM 62GB 硬盘解包。")
                    .size(11.4)
                    .font(ui_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                row![
                    button(
                        text(format!("加载 {} 单区块 3D", st.map_id))
                            .size(11.6)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(p.brand_ink),
                    )
                    .padding([8, 16])
                    .style(flat_button(brand, brand_deep, p.brand_ink, capsule_cut_radius()))
                    .on_press(Message::SoulsMod(SoulsModMessage::LoadMapToStudio3D(
                        st.map_id.clone()
                    ))),
                    button(
                        text("一键拼接摩恩城 3×3 全景 (768m×768m)")
                            .size(11.6)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([8, 16])
                    .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, capsule_cut_radius()))
                    .on_press(Message::SoulsMod(SoulsModMessage::LoadMapRegion3x3ToStudio3D(
                        st.map_id.clone()
                    ))),
                ]
                .spacing(10),
            ]
            .spacing(10)
            .align_x(Alignment::Center)
            .max_width(540),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_| flat_surface(p.bg_paper, 12.0.into()))
        .into()
    };

    let center_col = column![top_toolbar, viewport_area]
        .spacing(8)
        .width(Length::Fill)
        .height(Length::Fill);

    // ── Right Column (294px): Elden Ring Custom Model Injector + MSBE Tools ──
    let small_input = |label: &'static str, val: &'a str, field: SoulsModField| -> Element<'a, Message> {
        column![
            text(label)
                .size(9.8)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            container(
                text_input("", val)
                    .on_input(move |v| Message::SoulsMod(SoulsModMessage::FieldChanged(field, v)))
                    .size(11.0)
                    .padding([4, 6])
                    .style(borderless_input(p)),
            )
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 6.0.into())),
        ]
        .spacing(2)
        .width(Length::Fill)
        .into()
    };

    let inject_card = container(
        column![
            row![
                text("自定义模型灌入法环")
                    .size(12.2)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(gold_ink),
                space::horizontal(),
                text("FLVER2+TPF+MSB")
                    .size(9.6)
                    .font(mono_font())
                    .color(ink3),
            ]
            .align_y(Alignment::Center),
            text("在通用 Studio3D 建好模型（或导入 .glb/.obj），在此一键编译为法环原生资产并写入当前地图。")
                .size(10.4)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
            button(
                text(if st.inject_busy {
                    "正在编译并灌入法环…"
                } else {
                    "取通用 Studio3D 当前模型一键灌入"
                })
                .size(11.0)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(gold_ink),
            )
            .width(Length::Fill)
            .padding([7, 10])
            .style(flat_button(gold_bg, gold_hover, gold_ink, 8.0.into()))
            .on_press(Message::SoulsMod(SoulsModMessage::InjectFromStudio3DModel)),
            small_input("外部模型路径 (.glb / .obj)", &st.inject_model_path, SoulsModField::InjectModelPath),
            row![
                small_input("新资产 ID (AEG)", &st.inject_asset_id, SoulsModField::InjectAssetId),
                small_input("碰撞模板 AEG", &st.inject_collision_tpl, SoulsModField::InjectCollisionTpl),
            ]
            .spacing(6),
            row![
                small_input("世界 X (m)", &st.inject_pos_x, SoulsModField::InjectPosX),
                small_input("世界 Y (m)", &st.inject_pos_y, SoulsModField::InjectPosY),
                small_input("世界 Z (m)", &st.inject_pos_z, SoulsModField::InjectPosZ),
            ]
            .spacing(5),
            row![
                small_input("朝向 Yaw (°)", &st.inject_yaw, SoulsModField::InjectYaw),
                small_input("缩放倍率", &st.inject_scale, SoulsModField::InjectScale),
            ]
            .spacing(6),
            button(
                text("编译外部模型并灌入当前地图")
                    .size(10.8)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            )
            .width(Length::Fill)
            .padding([6, 10])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 8.0.into()))
            .on_press(Message::SoulsMod(SoulsModMessage::InjectCustomModelFile)),
        ]
        .spacing(6)
        .width(Length::Fill),
    )
    .padding(Padding::from([10, 11]))
    .style(move |_| flat_surface(p.bg_paper, 12.0.into()));

    // Card 2: Riding unlock & MSBE summary
    let mut msbe_col = column![
        text("全图禁马批处理 & 地图体检")
            .size(12.0)
            .font(bold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        row![
            button(
                text("扫描 634 图禁马")
                    .size(10.4)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            )
            .width(Length::Fill)
            .padding([6, 8])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 8.0.into()))
            .on_press(Message::SoulsMod(SoulsModMessage::BatchEditMaps {
                preset: "unlock_riding_everywhere".into(),
                dry_run: true,
            })),
            button(
                text("一键解锁全图骑马")
                    .size(10.4)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(warn_color),
            )
            .width(Length::Fill)
            .padding([6, 8])
            .style(flat_button(
                Color::from_rgba(0.85, 0.52, 0.12, 0.14),
                Color::from_rgba(0.85, 0.52, 0.12, 0.24),
                warn_color,
                8.0.into(),
            ))
            .on_press(Message::SoulsMod(SoulsModMessage::BatchEditMaps {
                preset: "unlock_riding_everywhere".into(),
                dry_run: false,
            })),
        ]
        .spacing(6),
    ]
    .spacing(6)
    .width(Length::Fill);

    if let Some(ref ms) = st.map_summary {
        let mid = ms["map_id"].as_str().unwrap_or("");
        let pc = ms["part_count"].as_u64().unwrap_or(0);
        let rc = ms["region_count"].as_u64().unwrap_or(0);
        let hb = ms["horse_block_regions"].as_u64().unwrap_or(0);
        let cd = ms["collision_disable_torrent_count"].as_u64().unwrap_or(0);
        msbe_col = msbe_col.push(
            text(format!("{mid}：Parts {pc} · Regions {rc}"))
                .size(10.8)
                .font(mono_font())
                .color(ink1),
        );
        msbe_col = msbe_col.push(
            text(format!("禁马立方体: {hb} · 禁马地面: {cd}"))
                .size(10.6)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(if hb + cd > 0 { err_color } else { ok_color }),
        );
    }

    if let Some(ref br) = st.batch_map_report {
        let ms = br["elapsed_ms"].as_u64().unwrap_or(0);
        let af = br["affected_maps"].as_u64().unwrap_or(0);
        let hb = br["total_horse_block_regions"].as_u64().unwrap_or(0);
        let cd = br["total_collision_disable_torrent"].as_u64().unwrap_or(0);
        msbe_col = msbe_col.push(
            text(format!("批处理 ({ms}ms)：命中 {af} 图 · {hb} 框 · {cd} 地"))
                .size(10.4)
                .font(mono_font())
                .color(brand_deep),
        );
    }

    if st.last_exported_obj.is_some() {
        msbe_col = msbe_col.push(
            button(
                text("在通用 Studio3D 中打开当前地图 ↗")
                    .size(10.2)
                    .font(ui_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .width(Length::Fill)
            .padding([5, 8])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 8.0.into()))
            .on_press(Message::SoulsMod(SoulsModMessage::OpenCurrentMapInStudio3D)),
        );
    }

    let msbe_card = container(msbe_col)
        .padding(Padding::from([10, 11]))
        .style(move |_| flat_surface(p.bg_paper, 12.0.into()));

    let right_col = scrollable(column![inject_card, msbe_card].spacing(8).width(Length::Fill))
        .width(Length::Fixed(294.0))
        .height(Length::Fill);

    row![left_panel, center_col, right_col]
        .spacing(10)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
