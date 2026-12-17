//! Левая рейка + колонка чатов/контактов + compact-drawer.

use crate::*;
use std::collections::HashMap;
use super::theme::*;
use super::widgets::*;
use super::shell::top_inset;
use iced::widget::{
    button, column, container, image, progress_bar, row,
    scrollable, space, text, text_input, Column, Row,
};
use iced::{
    Alignment, Background, Border, Color, Element, Fill, Padding, Pixels, Theme,
};

pub(crate) fn truncate_chars(src: &str, max: usize) -> String {
    let mut out = String::new();
    for (i, ch) in src.chars().enumerate() {
        if i >= max {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

// ─────────────── рейка ───────────────

fn rail_nav(
    icon_bytes: &'static [u8],
    active: bool,
    msg: Message,
    s: f32,
) -> Element<'static, Message> {
    button(icon(icon_bytes, 21.0, s))
        .width(px(44.0, s))
        .height(px(44.0, s))
        .padding(0.0)
        .style(move |_theme: &Theme, status: button::Status| {
            let bg = if active {
                Some(Background::Color(C_PRIMARY))
            } else {
                match status {
                    button::Status::Hovered | button::Status::Pressed => {
                        Some(Background::Color(C_SURFACE_HOVER))
                    }
                    _ => None,
                }
            };
            button::Style {
                background: bg,
                text_color: C_TEXT,
                border: Border::default().rounded(22.0 * s),
                ..Default::default()
            }
        })
        .on_press(msg)
        .into()
}

pub(crate) fn rail(app: &App, s: f32, width: f32) -> Element<'_, Message> {
    let brand = container(image(brand_handle()))
        .width(px(40.0, s))
        .height(px(40.0, s))
        .clip(true);

    let chat_active = app.screen == Screen::Chat;
    let settings_active = app.screen == Screen::Settings;

    let chat_btn = rail_nav(
        if chat_active { ICON_NAV_CHAT_ACTIVE } else { ICON_NAV_CHAT },
        chat_active,
        Message::SwitchScreen(Screen::Chat),
        s,
    );
    let settings_btn = rail_nav(
        if settings_active { ICON_NAV_SETTINGS_ACTIVE } else { ICON_NAV_SETTINGS },
        settings_active,
        Message::SwitchScreen(Screen::Settings),
        s,
    );

    let new_chat_open = app.new_chat_open;
    let plus_btn = button(icon(ICON_PLUS, 20.0, s))
        .width(px(42.0, s))
        .height(px(42.0, s))
        .padding(0.0)
        .style(move |_theme: &Theme, status: button::Status| {
            let bg = if new_chat_open {
                Some(Background::Color(C_SELECTED))
            } else {
                match status {
                    button::Status::Hovered | button::Status::Pressed => {
                        Some(Background::Color(C_SURFACE_HOVER))
                    }
                    _ => None,
                }
            };
            button::Style {
                background: bg,
                text_color: C_TEXT,
                border: Border::default().rounded(14.0 * s),
                ..Default::default()
            }
        })
        .on_press(Message::ToggleNewChat);

    let avatar_btn = button(avatar_auto(&app.my_name, 34.0, s))
        .padding(3.0 * s)
        .style(move |_theme: &Theme, status: button::Status| button::Style {
            background: match status {
                button::Status::Hovered | button::Status::Pressed => {
                    Some(Background::Color(C_SURFACE_HOVER))
                }
                _ => None,
            },
            text_color: C_TEXT,
            border: Border::default().rounded(20.0 * s),
            ..Default::default()
        })
        .on_press(Message::SwitchScreen(Screen::Settings));

    container(
        column![
            brand,
            space::vertical().height(px(18.0, s)),
            chat_btn,
            settings_btn,
            space::vertical(),
            plus_btn,
            avatar_btn,
        ]
        .spacing(px(8.0, s))
        .align_x(Alignment::Center)
        .padding([16.0 * s, 0.0]),
    )
    .width(Pixels(width))
    .height(Fill)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(C_PANEL)),
        border: Border::default().width(px(1.0, s)).color(C_BORDER_SUBTLE),
        ..Default::default()
    })
    .into()
}

// ─────────────── строки списка ───────────────

fn chat_row(
    title: &str,
    unread: u32,
    preview: &str,
    preview_ts: &str,
    active: bool,
    idx: usize,
    s: f32,
    touch: bool,
) -> Element<'static, Message> {
    // Бейдж всегда в фикс-слоте 20 px — right_col не меняет ширину при
    // появлении непрочитанных (preview не переносится, высота строки стабильна).
    let badge: Element<'static, Message> = if unread > 0 {
        let label = if unread > 99 {
            "99+".to_string()
        } else {
            unread.to_string()
        };
        let w = (7.0 * label.chars().count() as f32 + 10.0).clamp(20.0, 56.0);
        container(text(label).size(px(11.0, s)).font(F_SEMIBOLD).color(BTN_PRIMARY_TEXT))
            .width(px(w, s))
            .height(px(20.0, s))
            .center_x(px(w, s))
            .center_y(px(20.0, s))
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(C_PRIMARY)),
                border: Border::default().rounded(10.0 * s),
                ..Default::default()
            })
            .into()
    } else {
        container(space::horizontal())
            .width(px(20.0, s))
            .height(px(20.0, s))
            .into()
    };

    // Фикс-ширина 56 px + фикс-высота слота времени: появление ts/бейджа
    // не меняет геометрию строки.
    let right_col: Element<'static, Message> = column![
        container(text(preview_ts.to_string()).size(px(11.0, s)).color(C_MUTED))
            .height(px(16.0, s)),
        badge,
    ]
    .spacing(px(6.0, s))
    .align_x(Alignment::End)
    .width(px(56.0, s))
    .into();

    button(
        row![
            avatar_auto(title, 46.0, s),
            column![
                text(truncate_chars(title, 20))
                    .size(px(14.5, s))
                    .font(F_SEMIBOLD)
                    .color(C_TEXT),
                text(truncate_chars(preview, 28))
                    .size(px(12.0, s))
                    .color(C_MUTED),
            ]
            .spacing(px(3.0, s))
            .width(Fill),
            right_col,
        ]
        .spacing(px(10.0, s))
        .align_y(Alignment::Center)
        .width(Fill),
    )
    .padding([
        if touch { 12.0 } else { 8.0 } * s,
        8.0 * s,
    ])
    .width(Fill)
    .on_press(Message::OpenChat(idx))
    .style(move |_theme: &Theme, status: button::Status| {
        let bg = match status {
            button::Status::Hovered => C_SURFACE_HOVER,
            button::Status::Pressed => C_SURFACE_PRESSED,
            button::Status::Active if active => C_SELECTED,
            _ => Color::TRANSPARENT,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: C_TEXT,
            border: Border::default().rounded(12.0 * s),
            ..Default::default()
        }
    })
    .into()
}

fn peer_row(ps: &PeerState, id: PeerId, dup: bool, s: f32, touch: bool) -> Element<'static, Message> {
    let speaking = ps.last_spoke.is_some();
    let mut name = ps.name.clone();
    if dup {
        name = format!("{name} ({})", short_id(id));
    }
    let founder_pill: Option<Element<'static, Message>> = if ps.is_founder {
        Some(
            container(text("основатель").size(px(11.0, s)).font(F_SEMIBOLD).color(C_SUCCESS))
                .padding([2.0 * s, 6.0 * s])
                .style(move |_theme: &Theme| container::Style {
                    background: Some(Background::Color(C_SUCCESS_SOFT)),
                    border: Border::default().rounded(RADIUS_PILL),
                    ..Default::default()
                })
                .into(),
        )
    } else {
        None
    };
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
                text(truncate_chars(&parts.join(" · "), 30))
                    .size(px(12.0, s))
                    .color(C_MUTED)
                    .width(Fill)
                    .into(),
            )
        }
    });
    let mut name_row: Vec<Element<'static, Message>> = vec![
        text(truncate_chars(&name, 20))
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
            .spacing(px(6.0, s))
            .width(Fill)
            .align_y(Alignment::Center)
            .into(),
    ];
    if let Some(p) = profile_line {
        col.push(p);
    }
    button(
        row![
            avatar_auto(&ps.name, 42.0, s),
            Column::from_vec(col).spacing(px(2.0, s)).width(Fill),
        ]
        .spacing(px(10.0, s))
        .width(Fill)
        .align_y(Alignment::Center),
    )
    .padding([
        if touch { 12.0 } else { 7.0 } * s,
        8.0 * s,
    ])
    .width(Fill)
    .on_press(Message::OpenDm(id))
    .style(move |_theme: &Theme, status: button::Status| button::Style {
        background: Some(Background::Color(match status {
            button::Status::Hovered => C_SURFACE_HOVER,
            button::Status::Pressed => C_SURFACE_PRESSED,
            _ => Color::TRANSPARENT,
        })),
        text_color: C_TEXT,
        border: Border::default().rounded(12.0 * s),
        ..Default::default()
    })
    .into()
}

fn online_avatar_row(ps: &PeerState, id: PeerId, s: f32) -> Element<'static, Message> {
    let speaking = ps.last_spoke.is_some();
    let name = truncate_chars(&ps.name, 7);
    button(
        column![
            avatar_auto(&ps.name, 44.0, s),
            text(name)
                .size(px(11.0, s))
                .color(if speaking { C_TEXT_SECONDARY } else { C_MUTED }),
        ]
        .spacing(px(4.0, s))
        .align_x(Alignment::Center)
        .width(px(52.0, s)),
    )
    .padding([2.0 * s, 0.0])
    .width(px(54.0, s))
    .style(move |_theme: &Theme, status: button::Status| button::Style {
        background: match status {
            button::Status::Hovered | button::Status::Pressed => {
                Some(Background::Color(C_SURFACE_HOVER))
            }
            _ => None,
        },
        text_color: C_TEXT,
        border: Border::default().rounded(12.0 * s),
        ..Default::default()
    })
    .on_press(Message::OpenDm(id))
    .into()
}

fn section_label(label: &str, s: f32) -> Element<'static, Message> {
    text(label.to_string())
        .size(px(11.0, s))
        .font(F_SEMIBOLD)
        .color(C_MUTED)
        .into()
}

// ─────────────── панель «Новый чат» ───────────────

pub(crate) fn new_chat_panel(app: &App, s: f32) -> Element<'_, Message> {
    let label = |t: &str| -> Element<'static, Message> {
        text(t.to_string())
            .size(px(11.0, s))
            .font(F_SEMIBOLD)
            .color(C_MUTED)
            .into()
    };
    let join_row = row![
        styled_input(text_input("Код чата…", &app.group_code))
            .on_input(Message::GroupCodeChanged)
            .on_submit(Message::JoinGroup)
            .size(px(13.0, s))
            .width(Fill),
        util_button("Войти", Message::JoinGroup, s),
    ]
    .spacing(px(6.0, s))
    .align_y(Alignment::Center);
    let connect_row = row![
        styled_input(text_input("Ссылка-приглашение…", &app.connect_draft))
            .on_input(Message::ConnectChanged)
            .on_submit(Message::ConnectInvite)
            .size(px(13.0, s))
            .width(Fill),
        util_button("Подключить", Message::ConnectInvite, s),
    ]
    .spacing(px(6.0, s))
    .align_y(Alignment::Center);

    container(
        column![
            row![
                text("Новый чат").size(px(14.0, s)).font(F_SEMIBOLD).color(C_TEXT).width(Fill),
                icon_ghost_button(ICON_CLOSE_MUTED, 14.0, Message::ToggleNewChat, s),
            ]
            .align_y(Alignment::Center)
            .width(Fill),
            primary_button("Создать чат", Some(Message::CreateGroup), s),
            label("ВОЙТИ ПО КОДУ"),
            join_row,
            label("ПОДКЛЮЧИТЬСЯ ПО ССЫЛКЕ"),
            connect_row,
        ]
        .spacing(px(8.0, s))
        .width(Fill),
    )
    .padding(10.0 * s)
    .width(Fill)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(C_CARD)),
        border: Border::default().rounded(14.0 * s).color(C_BORDER_SUBTLE),
        ..Default::default()
    })
    .into()
}

// ─────────────── колонка чатов ───────────────

pub(crate) fn chat_list_panel(app: &App, s: f32, width: Pixels) -> Element<'_, Message> {
    // Сенсорный режим (Compact/Medium): крупнее строки и поля, шестерёнка
    // настроек в шапке (в drawer рейки нет).
    let touch = matches!(
        ui::theme::breakpoint_for(win_size_width(app)),
        ui::theme::Breakpoint::Compact | ui::theme::Breakpoint::Medium
    );
    // Шапка: мой аватар + имя + подпись, справа «+» и (на сенсоре) настройки.
    let mut header_cells: Vec<Element<'_, Message>> = vec![
        avatar_auto(&app.my_name, 40.0, s),
        column![
            text(truncate_chars(&app.my_name, 18))
                .size(px(15.0, s))
                .font(F_SEMIBOLD)
                .color(C_TEXT),
            row![
                text("P2P mesh").size(px(11.5, s)).color(C_MUTED),
                if app.my_founder {
                    text(" · основатель").size(px(11.5, s)).color(C_SUCCESS)
                } else {
                    text("").size(px(11.5, s))
                },
            ],
        ]
        .spacing(px(1.0, s))
        .width(Fill)
        .into(),
        icon_ghost_button(ICON_PLUS, 18.0, Message::ToggleNewChat, s),
    ];
    if touch {
        header_cells.push(icon_ghost_button(
            ICON_NAV_SETTINGS,
            18.0,
            Message::SwitchScreen(Screen::Settings),
            s,
        ));
    }
    let header = Row::from_vec(header_cells)
        .spacing(px(if touch { 4.0 } else { 10.0 }, s))
        .align_y(Alignment::Center)
        .width(Fill);

    // Поиск.
    let search = container(
        row![
            icon(ICON_SEARCH, 16.0, s),
            text_input("Поиск чатов и людей…", &app.search_query)
                .on_input(Message::SearchChanged)
                .padding(if touch { [12.0 * s, 8.0 * s] } else { [9.0 * s, 8.0 * s] })
                .size(px(if touch { 14.0 } else { 13.0 }, s))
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
        .spacing(px(6.0, s))
        .align_y(Alignment::Center)
        .width(Fill),
    )
    .width(Fill)
    .height(px(if touch { 48.0 } else { 40.0 }, s))
    .padding([0.0, 10.0 * s])
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(C_SURFACE_INPUT)),
        border: Border::default()
            .rounded(12.0 * s)
            .color(C_BORDER_SUBTLE)
            .width(px(1.0, s)),
        ..Default::default()
    });

    let q = app.search_query.trim().to_lowercase();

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

    // Совпадения чатов.
    let chat_rows: Vec<Element<'static, Message>> = {
        let rows: Vec<Element<'static, Message>> = app
            .chats
            .iter()
            .enumerate()
            .filter(|(_, c)| q.is_empty() || app.chat_title(&c.id).to_lowercase().contains(q.as_str()))
            .map(|(i, c)| {
                let last = c.lines.iter().rev().find(|l| !l.system);
                let preview = last
                    .map(|l| l.text.clone())
                    .unwrap_or_else(|| {
                        if matches!(c.id, ChatId::System) {
                            "События и подключения".to_string()
                        } else {
                            "Нет сообщений".to_string()
                        }
                    });
                chat_row(
                    &app.chat_title(&c.id),
                    c.unread,
                    &preview,
                    last.map(|l| l.ts.as_str()).unwrap_or(""),
                    i == app.active_chat,
                    i,
                    s,
                    touch,
                )
            })
            .collect();
        rows
    };

    let mut middle: Vec<Element<'static, Message>> = Vec::new();
    if q.is_empty() {
        // «В сети» — горизонтальный ряд аватаров (до 5 + счётчик).
        if !peers.is_empty() {
            let mut online_row: Vec<Element<'static, Message>> = peers
                .iter()
                .take(5)
                .map(|(pid, ps)| online_avatar_row(ps, **pid, s))
                .collect();
            if peers.len() > 5 {
                let more = peers.len() - 5;
                online_row.push(
                    container(
                        text(format!("+{more}"))
                            .size(px(12.0, s))
                            .font(F_SEMIBOLD)
                            .color(C_TEXT_SECONDARY),
                    )
                    .width(px(44.0, s))
                    .height(px(44.0, s))
                    .center_x(px(44.0, s))
                    .center_y(px(44.0, s))
                    .style(move |_theme: &Theme| container::Style {
                        background: Some(Background::Color(C_SURFACE_RAISED)),
                        border: Border::default().rounded(22.0 * s),
                        ..Default::default()
                    })
                    .into(),
                );
            }
            middle.push(
                row![
                    section_label(&format!("В СЕТИ · {}", peers.len()), s),
                ]
                .width(Fill)
                .into(),
            );
            middle.push(
                Row::from_vec(online_row)
                    .spacing(px(4.0, s))
                    .width(Fill)
                    .into(),
            );
        }
        middle.push(section_label(&format!("ЧАТЫ · {}", app.chats.len()), s));
        if chat_rows.is_empty() {
            middle.push(
                text("Чатов пока нет")
                    .size(px(12.0, s))
                    .color(C_MUTED)
                    .into(),
            );
        } else {
            middle.extend(chat_rows);
        }
    } else {
        // Поиск: люди + чаты вертикальным списком.
        if !peers.is_empty() {
            middle.push(section_label(&format!("ЛЮДИ · {}", peers.len()), s));
            let mut counts: HashMap<String, usize> = HashMap::new();
            for (_, ps) in peers.iter() {
                *counts.entry(ps.name.to_lowercase()).or_default() += 1;
            }
            for (pid, ps) in peers.iter() {
                let dup = counts.get(&ps.name.to_lowercase()).copied().unwrap_or(0) > 1;
                middle.push(peer_row(ps, **pid, dup, s, touch));
            }
        }
        middle.push(section_label(&format!("ЧАТЫ · {}", chat_rows.len()), s));
        if chat_rows.is_empty() && peers.is_empty() {
            middle.push(
                text("Ничего не найдено")
                    .size(px(12.0, s))
                    .color(C_MUTED)
                    .into(),
            );
        } else if chat_rows.is_empty() {
            middle.push(
                text("Чатов не найдено")
                    .size(px(12.0, s))
                    .color(C_MUTED)
                    .into(),
            );
        } else {
            middle.extend(chat_rows);
        }
    }

    let list = scrollable(
        Column::from_vec(middle)
            .spacing(px(4.0, s))
            .width(Fill),
    )
    .width(Fill)
    .height(Fill);

    // Микрофон внизу списка: иконка + подпись + тумблер + уровень.
    let mic_foot = column![
        subtle_rule(s),
        row![
            icon(if app.muted { ICON_MIC_MUTED } else { ICON_MIC }, 18.0, s),
            column![
                row![
                    text("Микрофон")
                        .size(px(13.0, s))
                        .color(C_TEXT_SECONDARY)
                        .width(Fill),
                    toggle(!app.muted, Message::ToggleMic, s),
                ]
                .align_y(Alignment::Center)
                .width(Fill),
                progress_bar(0.0..=1.0, (app.mic_level * 5.0).clamp(0.0, 1.0))
                    .length(Fill)
                    .girth(px(4.0, s))
                    .style(move |_theme: &Theme| progress_bar::Style {
                        background: Background::Color(C_SURFACE_INPUT),
                        bar: Background::Color(if app.muted { C_MUTED } else { C_PRIMARY }),
                        border: Border::default().rounded(2.0 * s),
                    }),
            ]
            .spacing(px(6.0, s))
            .width(Fill),
        ]
        .spacing(px(10.0, s))
        .align_y(Alignment::Center)
        .width(Fill),
    ]
    .spacing(px(10.0, s))
    .width(Fill);

    let mut col: Vec<Element<'_, Message>> = vec![header.into(), search.into()];
    if app.new_chat_open {
        col.push(new_chat_panel(app, s));
    }
    col.push(list.into());
    col.push(mic_foot.into());

    container(
        Column::from_vec(col)
            .spacing(px(12.0, s))
            .padding([14.0 * s, 12.0 * s])
            .width(Fill)
            .height(Fill),
    )
    .width(width)
    .height(Fill)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(C_PANEL)),
        ..Default::default()
    })
    .into()
}

/// Compact-drawer: только список чатов во всю ширину (без рейки —
/// настройки открываются шестерёнкой в шапке списка).
pub(crate) fn drawer_sidebar(app: &App, s: f32, width: f32) -> Element<'_, Message> {
    container(chat_list_panel(app, s, Pixels(width)))
        .width(Pixels(width))
        .height(Fill)
        .padding(Padding {
            top: top_inset(app),
            ..Default::default()
        })
        .style(move |_theme| container::Style {
            background: Some(Background::Color(C_PANEL)),
            border: Border::default()
                .width(px(1.0, s))
                .color(C_BORDER)
                .rounded(iced::border::Radius::new(px(0.0, s)).top_right(px(16.0, s)).bottom_right(px(16.0, s))),
            ..Default::default()
        })
        .into()
}

fn win_size_width(app: &App) -> f32 {
    app.win_size.width
}
