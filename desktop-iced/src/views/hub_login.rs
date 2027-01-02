//! QuickAgent Hub login view with saved-server quick switching and optional password memory.

use crate::{
    app::Hub,
    icons::{DockIcon, UiIcon, dock_icon, ui_icon},
    state::{HubAction as A, Message},
    theme::*,
    views::{
        bold_font,
        hub::{BtnKind, btn, elevated_card, hairline_h, labeled_input, status_banner},
        semibold_font,
    },
};
use iced::{
    Alignment, Border, Color, Element, Length,
    widget::{button, column, container, row, space, text, text_input},
};

fn short_server_label(server: &str) -> String {
    server
        .trim()
        .strip_prefix("https://")
        .or_else(|| server.trim().strip_prefix("http://"))
        .unwrap_or(server.trim())
        .trim_end_matches('/')
        .to_owned()
}

pub(crate) fn view_login(h: &Hub, p: Palette) -> Element<'_, Message> {
    let ready = !h.busy;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let header = row![
        dock_icon(DockIcon::Hub, 34.0, brand),
        column![
            text("登录 QuickAgent Hub")
                .size(17.0)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            text("团队私聊、群聊协作与实时语音")
                .size(12.0)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        ]
        .spacing(2),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let mut password_input = text_input("8–128 个字符", &h.password)
        .secure(true)
        .size(12.8)
        .padding([8, 11])
        .style(borderless_input(p));
    if ready {
        password_input = password_input
            .on_input(|v| Message::Hub(A::Password(v)))
            .on_submit(Message::Hub(A::Login));
    }
    let password_box = column![
        text("密码")
            .size(12.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink2),
        container(password_input)
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into())),
    ]
    .spacing(5)
    .width(Length::Fill);

    let remember_on = h.remember_login;
    let remember_box = button(
        row![
            container(if remember_on {
                Element::from(ui_icon(UiIcon::Check, 11.0, p.brand_ink))
            } else {
                Element::from(space())
            })
            .width(Length::Fixed(16.0))
            .height(Length::Fixed(16.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| container::Style {
                background: Some(
                    (if remember_on {
                        rgba(p.brand)
                    } else {
                        p.bg_tint_solid
                    })
                    .into(),
                ),
                border: Border {
                    color: if remember_on {
                        rgba(p.brand)
                    } else {
                        rgba(p.ink_4)
                    },
                    width: 1.0,
                    radius: 4.0.into(),
                },
                ..Default::default()
            }),
            text("记住服务器地址、账号和密码（下次一键登录）")
                .size(12.0)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding([2, 0])
    .style(flat_button(
        Color::TRANSPARENT,
        Color::TRANSPARENT,
        ink2,
        6.0.into(),
    ))
    .on_press_maybe(ready.then_some(Message::Hub(A::ToggleRememberLogin)));

    let enabled = ready
        && !h.server.trim().is_empty()
        && !h.name.trim().is_empty()
        && !h.password.is_empty();

    let login_btn = button(
        container(
            text("登录")
                .size(13.2)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(if enabled { p.brand_ink } else { rgba(p.ink_4) }),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center),
    )
    .width(Length::FillPortion(2))
    .padding([9, 14])
    .style(flat_button(
        if enabled { rgba(p.brand) } else { p.bg_tint_solid },
        if enabled { rgba(p.brand_deep) } else { p.bg_tint_solid },
        if enabled { p.brand_ink } else { rgba(p.ink_4) },
        9.0.into(),
    ))
    .on_press_maybe(enabled.then_some(Message::Hub(A::Login)));

    let register_btn = button(
        container(
            text("注册账号")
                .size(12.8)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(if enabled { ink2 } else { rgba(p.ink_4) }),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center),
    )
    .width(Length::FillPortion(1))
    .padding([9, 12])
    .style(flat_button(
        Color::TRANSPARENT,
        if enabled { p.bg_tint_solid } else { Color::TRANSPARENT },
        if enabled { ink1 } else { rgba(p.ink_4) },
        9.0.into(),
    ))
    .on_press_maybe(enabled.then_some(Message::Hub(A::Register)));

    let mut form = column![
        header,
        hairline_h(p),
        text("公网地址必须使用 https:// 加密连接（仅内网或 VPN 允许 http://）。")
            .size(11.8)
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        labeled_input(
            "服务器地址",
            "例如 https://hub.example.com 或内网 http://192.168.99.122:41201",
            &h.server,
            A::Server,
            ready,
            p,
        ),
    ]
    .spacing(12);

    if !h.saved_profiles.is_empty() {
        let mut profiles_col = column![
            text("常用服务器（点击一键填入）")
                .size(11.2)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        ]
        .spacing(5)
        .width(Length::Fill);

        for (idx, prof) in h.saved_profiles.iter().take(5).enumerate() {
            let active = h.server.trim().eq_ignore_ascii_case(prof.server.trim())
                && h.name.trim().eq_ignore_ascii_case(prof.name.trim());
            let has_pwd = !prof.password.is_empty();
            let label = format!(
                "{} · {}{}",
                short_server_label(&prof.server),
                prof.name,
                if has_pwd { " · 已记密码" } else { "" }
            );
            let pick_row = row![
                button(
                    text(label)
                        .size(11.5)
                        .font(if active { semibold_font() } else { crate::views::ui_font() })
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(if active { brand_deep } else { ink2 }),
                )
                .width(Length::Fill)
                .padding([5, 9])
                .style(flat_button(
                    if active { p.brand_mist } else { p.bg_tint_solid },
                    p.brand_mist,
                    if active { brand_deep } else { ink1 },
                    7.0.into(),
                ))
                .on_press_maybe(ready.then_some(Message::Hub(A::SelectSavedProfile(idx)))),
                button(ui_icon(UiIcon::Close, 11.0, ink3))
                    .padding([5, 7])
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.bg_tint_solid,
                        ink3,
                        7.0.into(),
                    ))
                    .on_press_maybe(ready.then_some(Message::Hub(A::RemoveSavedProfile(idx)))),
            ]
            .spacing(4)
            .align_y(Alignment::Center);
            profiles_col = profiles_col.push(pick_row);
        }
        form = form.push(profiles_col);
    }

    form = form
        .push(labeled_input(
            "账号",
            "1–32 个汉字、字母、数字或 ._-",
            &h.name,
            A::Name,
            ready,
            p,
        ))
        .push(password_box)
        .push(remember_box)
        .push(labeled_input(
            "邀请码（公网注册必填，登录留空）",
            "由 Hub 管理员提供的邀请码",
            &h.invite_code,
            A::InviteCode,
            ready,
            p,
        ))
        .push(
            row![login_btn, register_btn]
                .spacing(10)
                .align_y(Alignment::Center),
        );

    if let Some(server) = h.legacy_server() {
        form = form.push(elevated_card(
            column![
                text(format!(
                    "检测到旧版记录，在原服务器 {server} 设置新账号和密码即可升级保留历史。"
                ))
                .size(12.0)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
                btn(
                    "升级旧账号",
                    Some(UiIcon::ArrowUp),
                    A::Upgrade,
                    enabled && h.can_upgrade(),
                    BtnKind::Soft,
                    p,
                ),
            ]
            .spacing(8),
            p,
        ));
    }

    if let Some(banner) = status_banner(h, p) {
        form = form.push(banner);
    }

    form.into()
}

#[cfg(test)]
mod tests {
    use crate::QuickAgentApp;
    use crate::state::{HubAction as A, HubDevice, HubReply, HubSavedProfile, Message};

    #[test]
    fn remember_login_saves_profile_switches_servers_and_clears_when_unchecked() {
        let mut app = QuickAgentApp::boot_headless(iced::Size::new(1280.0, 800.0), 1.0);
        app.hub.open = true;
        app.hub.remember_login = true;
        app.hub.saved_profiles = vec![HubSavedProfile {
            server: "http://10.254.0.1:41201".into(),
            name: "梁辰".into(),
            password: "oldpassword123".into(),
        }];

        // Enter new OpenVPN LAN server + credentials and simulate login success
        let _ = app.update(Message::Hub(A::Server("http://192.168.99.122:41201".into())));
        assert!(app.hub.password.is_empty(), "switching to unknown server clears password");
        let _ = app.update(Message::Hub(A::Name("梁辰".into())));
        let _ = app.update(Message::Hub(A::Password("lansecret999".into())));
        let _ = app.update(Message::Hub(A::Login));

        // Complete login session reply (matches latest serial)
        let _ = app.update(Message::Hub(A::Finished {
            serial: 1,
            op: "login",
            result: Ok(HubReply::Session(HubDevice {
                server: "http://192.168.99.122:41201".into(),
                id: "u_lc".into(),
                name: "梁辰".into(),
                token: "tok_lan".into(),
            })),
        }));
        assert_eq!(app.hub.saved_profiles.len(), 2);
        assert_eq!(app.hub.saved_profiles[0].server, "http://192.168.99.122:41201");
        assert_eq!(app.hub.saved_profiles[0].password, "lansecret999");

        // Sign out -> auto-restores server, name, and remembered password
        app.hub.confirming = true;
        let _ = app.update(Message::Hub(A::Logout));
        let _ = app.update(Message::Hub(A::Finished {
            serial: 3,
            op: "logout",
            result: Ok(HubReply::Done),
        }));
        assert!(app.hub.device.is_none());
        assert_eq!(app.hub.server, "http://192.168.99.122:41201");
        assert_eq!(app.hub.name, "梁辰");
        assert_eq!(app.hub.password, "lansecret999");

        // One-click switch to the second saved server fills its saved password
        let _ = app.update(Message::Hub(A::SelectSavedProfile(1)));
        assert_eq!(app.hub.server, "http://10.254.0.1:41201");
        assert_eq!(app.hub.password, "oldpassword123");

        // Unchecking remember_login wipes saved passwords immediately
        let _ = app.update(Message::Hub(A::ToggleRememberLogin));
        assert!(!app.hub.remember_login);
        assert!(app.hub.saved_profiles.iter().all(|p| p.password.is_empty()));

        // Removing a saved profile works cleanly
        let _ = app.update(Message::Hub(A::RemoveSavedProfile(0)));
        assert_eq!(app.hub.saved_profiles.len(), 1);
    }
}

