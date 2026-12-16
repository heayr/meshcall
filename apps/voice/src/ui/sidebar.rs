//! Сайдбар: бренд, профиль, навигация, поиск, строки чатов и пиров, список участников.

use crate::*;
use std::collections::HashMap;
use super::theme::*;
use super::widgets::*;
use iced::widget::{
    button, column, container, image, progress_bar, row,
    scrollable, space, text, text_input, Column, Row,
};
use iced::{
    Alignment, Background, Border, Color, Element, Fill, Pixels, Theme,
};

// ─────────────── пир-строка ───────────────

/// Строка чата в списке (§6): высота 64, hpad 12, аватар 40 → название 14/500 +
/// последнее сообщение 12/400 → время 11 и unread-бейдж (min-w 20, h 20, r10,
/// #7298FF / #101725, 11/600, кап 99+, скрыт при 0).
pub(crate) fn chat_row(
    title: &str,
    unread: u32,
    preview: &str,
    preview_ts: &str,
    active: bool,
    idx: usize,
    s: f32,
) -> Element<'static, Message> {
    let badge: Element<'static, Message> = if unread > 0 {
        let label = if unread > 99 {
            "99+".to_string()
        } else {
            unread.to_string()
        };
        // iced: у контейнера нет min-width — ширина = оценка текста + hpad, кап 20.
        let w = (7.0 * label.chars().count() as f32 + 10.0).max(20.0);
        container(text(label).size(px(11.0, s)).font(F_SEMIBOLD).color(BTN_PRIMARY_TEXT))
            .width(px(w, s))
            .height(px(20.0, s))
            .center_x(px(w, s))
            .center_y(px(20.0, s))
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(C_PRIMARY)),
                // §6: badge radius 10 px (не pill — §6 конкретнее §10).
                border: Border::default().rounded(10.0 * s),
                ..Default::default()
            })
            .into()
    } else {
        space::horizontal().into()
    };
    let right_col: Element<'static, Message> = if unread > 0 || !preview_ts.is_empty() {
        column![
            text(preview_ts.to_string())
                .size(px(11.0, s))
                .font(F_REGULAR)
                .color(C_MUTED),
            badge,
        ]
        .spacing(px(4.0, s))
        .align_x(Alignment::End)
        .into()
    } else {
        space::horizontal().into()
    };
    button(
        row![
            select_indicator(active, s),
            avatar(C_AVATAR_CHAT_BG, C_AVATAR_CHAT_TEXT, initials(title), 40.0, s),
            column![
                text(title.to_string())
                    .size(px(14.0, s))
                    .font(F_MEDIUM)
                    .color(if active { C_TEXT } else { C_TEXT_SECONDARY }),
                text(preview.to_string())
                    .size(px(12.0, s))
                    .font(F_REGULAR)
                    .color(C_MUTED),
            ]
            .spacing(px(2.0, s))
            .width(Fill),
            right_col,
        ]
        .spacing(px(12.0, s))
        .align_y(Alignment::Center)
        .width(Fill),
    )
    .padding([12.0 * s, 12.0 * s])
    .width(Fill)
    .on_press(Message::OpenChat(idx))
    .style(move |_theme, status: button::Status| {
        let bg = match status {
            button::Status::Hovered => C_SURFACE_HOVER,
            button::Status::Pressed => C_SURFACE_PRESSED,
            button::Status::Active if active => C_SELECTED,
            _ => Color::TRANSPARENT,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: C_TEXT,
            border: Border::default().rounded(10.0 * s),
            ..Default::default()
        }
    })
    .into()
}

/// Строка пира (§6): высота 60, hpad 12, аватар 40 + ник 14/500 + профиль
/// 12/400 #788596, online dot 9 (gap 8).
pub(crate) fn peer_row(ps: &PeerState, id: PeerId, dup: bool, s: f32) -> Element<'static, Message> {
    let speaking = ps.last_spoke.is_some();
    let mut name = ps.name.clone();
    if dup {
        // Имя не уникально в сети — показываем короткий id, чтобы отличать.
        name = format!("{name} ({})", short_id(id));
    }
    // Основатель — пиля «основатель» 12 px (нет глифов, только текст).
    let founder_pill: Option<Element<'static, Message>> = if ps.is_founder {
        Some(
            container(text("основатель").size(px(12.0, s)).font(F_SEMIBOLD).color(C_SUCCESS))
                .padding([2.0 * s, 8.0 * s])
                .style(move |_theme: &Theme| container::Style {
                    background: Some(Background::Color(C_SUCCESS_SOFT)),
                    border: Border::default().rounded(ui::theme::RADIUS_PILL),
                    ..Default::default()
                })
                .into(),
        )
    } else {
        None
    };
    // Публичный профиль (имя/фамилия/телефон) — второй строкой под ником.
    let profile_line: Option<Element<'static, Message>> = ps.profile.as_ref().and_then(|p| {
        let full = format!("{} {}", p.first, p.last).trim().to_string();
        let phone = p.phone.trim();
        let mut parts = Vec::new();
        if !full.is_empty() {
            parts.push(full);
        }
        if !phone.is_empty() {
            parts.push(phone.to_string());
        }
        if parts.is_empty() {
            None
        } else {
            Some(
                text(parts.join(" · "))
                    .size(px(12.0, s))
                    .font(F_REGULAR)
                    .color(C_MUTED)
                    .width(Fill)
                    .into(),
            )
        }
    });
    let mut name_row: Vec<Element<'static, Message>> = vec![
        text(name.clone())
            .size(px(14.0, s))
            .font(F_MEDIUM)
            .color(C_TEXT)
            .width(Fill)
            .into(),
    ];
    if let Some(pill) = founder_pill {
        name_row.push(pill);
    }
    name_row.push(status_dot(if speaking { C_SUCCESS } else { C_MUTED }, s));
    let mut col: Vec<Element<'static, Message>> = vec![
        Row::from_vec(name_row)
            .spacing(px(8.0, s))
            .width(Fill)
            .align_y(Alignment::Center)
            .into(),
    ];
    if let Some(p) = profile_line {
        col.push(p);
    }
    button(
        row![
            avatar(C_AVATAR_PEER_BG, C_AVATAR_PEER_TEXT, initials(&name), 40.0, s),
            Column::from_vec(col).spacing(px(2.0, s)).width(Fill),
        ]
        .spacing(px(12.0, s))
        .width(Fill)
        .align_y(Alignment::Center),
    )
    .padding([10.0 * s, 12.0 * s])
    .width(Fill)
    .on_press(Message::OpenDm(id))
    .style(move |_theme, status: button::Status| button::Style {
        background: Some(Background::Color(match status {
            button::Status::Hovered => C_SURFACE_HOVER,
            button::Status::Pressed => C_SURFACE_PRESSED,
            _ => Color::TRANSPARENT,
        })),
        text_color: C_TEXT,
        border: Border::default().rounded(10.0 * s),
        ..Default::default()
    })
    .into()
}


// ─────────────── сайдбар + view ───────────────

pub(crate) fn sidebar(app: &App, s: f32, width: Pixels) -> Element<'_, Message> {
    // Бренд-хедер §8: иконка 32×32 + «Meshcall» 20px, gap 10.
    let brand = row![
        image(brand_handle()).width(px(32.0, s)).height(px(32.0, s)),
        text("Meshcall").size(px(20.0, s)).font(F_SEMIBOLD).color(C_TEXT),
    ]
    .spacing(px(10.0, s))
    .align_y(Alignment::Center)
    .width(Fill);

    // §8: карточка профиля — ник 14, #id 12, статус-строка 11 с точкой 7px.
    let founder_chip: Element<'static, Message> = if app.my_founder {
        container(text("основатель").size(px(12.0, s)).font(F_SEMIBOLD).color(C_SUCCESS))
            .padding([2.0 * s, 8.0 * s])
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(C_SUCCESS_SOFT)),
                border: Border::default().rounded(ui::theme::RADIUS_PILL),
                ..Default::default()
            })
            .into()
    } else {
        space::horizontal().into()
    };
    let profile_card = container(
        column![
            row![
                text(app.my_name.clone()).size(px(14.0, s)).color(C_TEXT),
                founder_chip,
            ]
            .spacing(px(8.0, s))
            .align_y(Alignment::Center),
            text(format!("#{}", short_id(app.my_id))).size(px(12.0, s)).color(C_PRIMARY),
            row![
                container(space::horizontal())
                    .width(px(7.0, s))
                    .height(px(7.0, s))
                    .style(move |_theme: &Theme| container::Style {
                        background: Some(Background::Color(C_SUCCESS)),
                        border: Border::default().rounded(3.5 * s),
                        ..Default::default()
                    }),
                text("P2P mesh, без серверов").size(px(12.0, s)).color(C_MUTED),
            ]
            .spacing(px(6.0, s))
            .align_y(Alignment::Center),
        ]
        .spacing(px(3.0, s))
        .width(Fill),
    )
    .padding(12.0 * s)
    .width(Fill)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(C_PROFILE)),
        border: Border::default().rounded(10.0 * s).color(C_BORDER),
        ..Default::default()
    });

    // §8: навигация — SVG-иконки (цвет вшит; активный — accent-вариант).
    let nav_chat = nav_button(
        if app.screen == Screen::Chat {
            ICON_NAV_CHAT_ACTIVE
        } else {
            ICON_NAV_CHAT
        },
        "Чат",
        app.screen == Screen::Chat,
        Message::SwitchScreen(Screen::Chat),
        s,
    );
    let nav_settings = nav_button(
        if app.screen == Screen::Settings {
            ICON_NAV_SETTINGS_ACTIVE
        } else {
            ICON_NAV_SETTINGS
        },
        "Настройки",
        app.screen == Screen::Settings,
        Message::SwitchScreen(Screen::Settings),
        s,
    );

    // Поиск: фильтрует и пиров (ник/имя/фамилия/телефон/короткий id),
    // и чаты (название). Пустой запрос — показываем всё.
    let q = app.search_query.trim().to_lowercase();
    // §8: поиск — контейнер 40 px (#131922, рамка #303B4A, r10) с SVG-иконкой
    // и borderless-инпутом внутри (SVG нельзя в .icon() — он font-based).
    let search_field = container(
        row![
            icon(ICON_SEARCH, 16.0, s),
            text_input("Поиск", &app.search_query)
                .on_input(Message::SearchChanged)
                .padding([11.0 * s, 10.0 * s])
                .size(px(13.0, s))
                .width(Fill)
                .style(move |_theme: &Theme, _status: text_input::Status| {
                    iced::widget::text_input::Style {
                        background: Background::Color(Color::TRANSPARENT),
                        border: Border::default(),
                        icon: C_MUTED,
                        placeholder: C_MUTED,
                        value: C_TEXT,
                        selection: C_PRIMARY,
                    }
                }),
        ]
        .spacing(px(8.0, s))
        .align_y(Alignment::Center)
        .width(Fill),
    )
    .width(Fill)
    .height(px(40.0, s))
    .padding([0.0, 10.0 * s])
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(C_SURFACE_INPUT)),
        border: Border::default()
            .rounded(10.0 * s)
            .color(C_BORDER)
            .width(px(1.0, s)),
        ..Default::default()
    });
    // Аннотация фиксирует Renderer (Element по умолчанию) — иначе E0283.
    let search_row: Element<'_, Message> = container(search_field).width(Fill).into();

    let mut peers: Vec<(&PeerId, &PeerState)> = app.peers.iter().collect();
    if !q.is_empty() {
        peers.retain(|(pid, ps)| {
            let mut hay = ps.name.to_lowercase();
            hay.push(' ');
            if let Some(p) = &ps.profile {
                hay.push_str(&p.first.to_lowercase());
                hay.push(' ');
                hay.push_str(&p.last.to_lowercase());
                hay.push(' ');
                hay.push_str(&p.phone.to_lowercase());
            }
            hay.contains(q.as_str()) || short_id(**pid).to_lowercase().contains(q.as_str())
        });
    }
    peers.sort_by(|a, b| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()));
    let peer_rows: Vec<Element<'static, Message>> = if peers.is_empty() {
        vec![text(if q.is_empty() {
            "Никого нет — ждём пиров…"
        } else {
            "Никого не найдено"
        })
        .size(px(13.0, s))
        .color(C_MUTED)
        .into()]
    } else {
        // Двойники: два пира с одинаковым ником — помечаем коротким id,
        // чтобы нельзя было «встать» на чужое имя и притворяться тобой.
        let mut counts: HashMap<String, usize> = HashMap::new();
        for (_, ps) in peers.iter() {
            *counts.entry(ps.name.to_lowercase()).or_default() += 1;
        }
        peers
            .iter()
            .map(|(pid, ps)| {
                let dup = counts.get(&ps.name.to_lowercase()).copied().unwrap_or(0) > 1;
                peer_row(ps, **pid, dup, s)
            })
            .collect()
    };
    let peer_count = peers.len();
    let peer_list =
        scrollable(Column::from_vec(peer_rows).spacing(px(4.0, s)).width(Fill))
            .width(Fill)
            .height(Fill);

    // Список чатов: системный лог, лички, группы + создание/вход в группу.
    // Поиск фильтрует по названию (индексы сохраняются — OpenChat работает).
    let chat_rows: Vec<Element<'static, Message>> = {
        let rows: Vec<Element<'static, Message>> = app
            .chats
            .iter()
            .enumerate()
            .filter(|(_, c)| q.is_empty() || app.chat_title(&c.id).to_lowercase().contains(q.as_str()))
            .map(|(i, c)| {
                // §6: превью и время — последнее не-системное сообщение чата.
                let last = c.lines.iter().rev().find(|l| !l.system);
                chat_row(
                    &app.chat_title(&c.id),
                    c.unread,
                    last.map(|l| l.text.as_str()).unwrap_or(""),
                    last.map(|l| l.ts.as_str()).unwrap_or(""),
                    i == app.active_chat,
                    i,
                    s,
                )
            })
            .collect();
        if rows.is_empty() {
            vec![text("Чатов не найдено")
                .size(px(13.0, s))
                .color(C_MUTED)
                .into()]
        } else {
            rows
        }
    };
    let chat_list = scrollable(Column::from_vec(chat_rows).spacing(px(4.0, s)).width(Fill))
        .width(Fill)
        .height(Fill);
    // §8: поля входа в группу/подключения — инпут и кнопка одной высоты (pad 10, текст 14).
    let group_row = row![
        styled_input(text_input("Код чата…", &app.group_code))
            .on_input(Message::GroupCodeChanged)
            .size(px(14.0, s))
            .width(Fill),
        util_button("Войти", Message::JoinGroup, s),
    ]
    .spacing(px(6.0, s))
    .align_y(Alignment::Center);
    let connect_row = row![
        styled_input(text_input("Ссылка приглашения (meshcall:…)", &app.connect_draft))
            .on_input(Message::ConnectChanged)
            .on_submit(Message::ConnectInvite)
            .size(px(14.0, s))
            .width(Fill),
        util_button("Подключить", Message::ConnectInvite, s),
    ]
    .spacing(px(6.0, s))
    .align_y(Alignment::Center);

    // §4: индикатор уровня микрофона — тонкий rounded-бар (трек #131922, заполнение #7298FF).
    let mic_meter = progress_bar(0.0..=1.0, (app.mic_level * 5.0).clamp(0.0, 1.0))
        .length(Fill)
        .girth(px(6.0, s))
        .style(move |_theme: &Theme| progress_bar::Style {
            background: Background::Color(C_SURFACE_INPUT),
            bar: Background::Color(C_PRIMARY),
            border: Border::default().rounded(3.0 * s),
        });
    let mic_row = row![
        text("Микрофон").size(px(12.0, s)).color(C_MUTED),
        toggle(!app.muted, Message::ToggleMic, s),
        mic_meter,
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);

    // §8: секция «Создать чат» — SVG-плюс, не текстовый глиф; во всю ширину, по центру.
    let create_chat_btn = button(
        container(
            row![icon(ICON_PLUS, 14.0, s), text("Создать чат").size(px(13.0, s)).font(F_MEDIUM)]
                .spacing(px(8.0, s))
                .align_y(Alignment::Center),
        )
        .width(Fill)
        .align_x(iced::alignment::Horizontal::Center),
    )
    .width(Fill)
    .padding([8.0 * s, 12.0 * s])
    .style(move |_theme: &Theme, status: button::Status| button::Style {
        background: match status {
            button::Status::Hovered | button::Status::Pressed => {
                Some(Background::Color(C_SURFACE_HOVER))
            }
            _ => None,
        },
        text_color: C_PRIMARY,
        border: Border::default().rounded(10.0 * s).color(C_BORDER),
        ..Default::default()
    })
    .on_press(Message::CreateGroup)
    .into();

    // §8: padding 16, gap секций 16 (между nav-пунктами — колонка spacing 4).
    container(
        column![
            brand,
            profile_card,
            Column::from_vec(vec![nav_chat, nav_settings])
                .spacing(px(4.0, s))
                .width(Fill),
            subtle_rule(s),
            search_row,
            text("ЧАТЫ").size(px(11.0, s)).font(F_SEMIBOLD).color(C_MUTED),
            chat_list,
            Column::from_vec(vec![
                create_chat_btn,
                group_row.into(),
                connect_row.into(),
            ])
            .spacing(px(6.0, s))
            .width(Fill),
            subtle_rule(s),
            text(format!("УЧАСТНИКИ · {}", peer_count))
                .size(px(11.0, s))
                .font(F_SEMIBOLD)
                .color(C_MUTED),
            peer_list,
            mic_row,
        ]
        .spacing(px(16.0, s))
        .padding(16.0 * s)
        .width(Fill)
        .height(Fill),
    )
    .width(width)
    .height(Fill)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(C_PANEL)),
        // §8: правая граница сайдбара 1 px #252E3A (C_BORDER_SUBTLE), не #303B4A.
        border: Border::default().width(px(1.0, s)).color(C_BORDER_SUBTLE),
        ..Default::default()
    })
    .into()
}
