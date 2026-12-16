//! Экран чата: лента сообщений, пузыри, шапка, композер, QR-панель.

use crate::*;
use super::theme::*;
use super::widgets::*;
use iced::widget::{
    button, column, container, qr_code, row,
    scrollable, space, text, text_input, Column, Row,
};
use iced::{
    Alignment, Background, Border, Color, Element, Fill, Pixels, Theme,
};

/// Строка чата. `max_w` — макс. ширина пузыря в spec-px (70% ленты, кап 680).
pub(crate) fn chat_line(line: &ChatLine, idx: usize, s: f32, max_w: f32) -> Element<'static, Message> {
    if line.system {
        // §7.3: системное событие — по центру, #171D26, r10, max 90% ленты.
        return container(
            text(format!("· {} ·", line.text)).size(px(12.0, s)).color(C_MUTED),
        )
        .padding([6.0 * s, 12.0 * s])
        .max_width(px(max_w, s))
        .center_x(px(max_w, s))
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(C_SYSTEM)),
            border: Border::default().rounded(10.0 * s),
            ..Default::default()
        })
        .into();
    }

    let who = line.who.clone();
    let ts = line.ts.clone();
    let body = line.text.clone();
    let mine = line.mine;

    let mut inner: Vec<Element<'static, Message>> = Vec::new();
    // Имя отправителя — только если непустое (личка: пусто).
    if !who.is_empty() {
        inner.push(text(who).size(px(12.0, s)).color(C_MUTED).into());
    }
    // §7.3: текст сверху (15 px), время снизу 11 px #AAB5C4.
    inner.push(
        text(body)
            .size(px(15.0, s))
            .color(if mine { C_TEXT } else { C_THEIRS_TEXT })
            .into(),
    );
    inner.push(text(ts).size(px(11.0, s)).color(C_TEXT_SECONDARY).into());

    // §7.3: базовый радиус 14; у «свох» сплюснут правый верх, у чужих —
    // левый верх (6 px) — хвост пузыря указывает на автора.
    let radius = if mine {
        iced::border::Radius::new(px(14.0, s)).top_right(px(6.0, s))
    } else {
        iced::border::Radius::new(px(14.0, s)).top_left(px(6.0, s))
    };
    let bubble: Element<'static, Message> = container(Column::from_vec(inner).spacing(px(6.0, s)))
        .padding([12.0 * s, 14.0 * s])
        .max_width(px(max_w, s))
        .style(move |_theme: &Theme| container::Style {
            // §7.3: свои — #253A5C / рамка #354D73, чужие — #1B222D / #303B4A.
            background: Some(Background::Color(if mine { C_MINE } else { C_THEIRS })),
            border: Border::default()
                .rounded(radius)
                .color(if mine { C_MINE_BORDER } else { C_BORDER }),
            ..Default::default()
        })
        .into();

    // Удаление доступно только своим сообщениям в первые 60 секунд.
    let can_delete = mine
        && line.msg_id.is_some()
        && line
            .sent_at
            .map(|t| t.elapsed() < Duration::from_secs(60))
            .unwrap_or(false);

    if mine {
        // Кнопка удаления — вплотную слева от пузыря; лента прижата к правому краю.
        let mut cells: Vec<Element<'static, Message>> = vec![bubble];
        if can_delete {
            // §1: реальный SVG вместо текстового «×».
            cells.insert(0, icon_ghost_button(ICON_CLOSE, 14.0, Message::DeleteLine(idx), s));
        }
        container(Row::from_vec(cells).spacing(px(6.0, s)).align_y(Alignment::End))
            .width(Fill)
            .align_x(iced::alignment::Horizontal::Right)
            .into()
    } else {
        row![bubble, space::horizontal()]
            .spacing(px(6.0, s))
            .width(Fill)
            .align_y(Alignment::End)
            .into()
    }
}

pub(crate) fn chat_screen(app: &App, s: f32) -> Element<'_, Message> {
    let title = app.chat_title(&app.chats[app.active_chat].id);
    // QR-приглашение есть у лички и групп; у системного лога смысла нет.
    let qr_btn = if app.chats[app.active_chat].id.has_qr() {
        ghost_button(
            if app.qr_open {
                "Скрыть"
            } else {
                "Приглашение"
            },
            Message::ToggleQr,
            s,
        )
    } else {
        space::horizontal().into()
    };
    // 📞 — только в личке и когда звонок не идёт.
    let call_btn: Element<'_, Message> = match &app.chats[app.active_chat].id {
        ChatId::Dm(p) if app.call.is_none() && app.calling.is_none() && app.incoming.is_none() => {
            ghost_button("звонок", Message::CallPeer(*p), s)
        }
        _ => space::horizontal().into(),
    };
    // §7.1: хедер 64 px — аватар 36 + имя 16/600 + статус 12 (dot + текст).
    let chat_id = &app.chats[app.active_chat].id;
    let online = match chat_id {
        ChatId::Dm(p) => app
            .peers
            .get(p)
            .and_then(|ps| ps.last_spoke)
            .map(|t| t.elapsed() < Duration::from_secs(120))
            .unwrap_or(false),
        _ => false,
    };
    // §7.1: статусные строки и цвета; группа/система — свои подписи.
    let (status_line, status_color) = match chat_id {
        ChatId::System => ("системный лог · только чтение", C_MUTED),
        ChatId::Group(_) => ("группа", C_MUTED),
        ChatId::Dm(_) if online => ("В сети", C_SUCCESS),
        ChatId::Dm(_) => ("Не в сети", Color::from_rgb(0.471, 0.522, 0.588)), // #788596
    };
    let header_row = row![
        avatar(C_AVATAR_CHAT_BG, C_AVATAR_CHAT_TEXT, initials(&title), 36.0, s),
        column![
            text(title).size(px(16.0, s)).font(F_SEMIBOLD).color(C_TEXT),
            row![
                status_dot(if online { C_SUCCESS } else { Color::from_rgb(0.471, 0.522, 0.588) }, s),
                text(status_line.to_string())
                    .size(px(12.0, s))
                    .color(status_color),
            ]
            .spacing(px(6.0, s))
            .align_y(Alignment::Center),
        ]
        .spacing(px(2.0, s))
        .width(Fill),
        qr_btn,
        call_btn,
        icon_ghost_button(ICON_MORE, 16.0, Message::ToggleMenu, s),
    ]
    .spacing(px(10.0, s))
    .align_y(Alignment::Center)
    // Fill — имя-колонка забирает свободное место, кнопки прижаты к правому краю.
    .width(Fill);
    let header: Element<'_, Message> = container(
        column![header_row, subtle_rule(s)].spacing(px(12.0, s)).width(Fill),
    )
    .padding([12.0 * s, 24.0 * s])
    .width(Fill)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(C_PANEL)),
        ..Default::default()
    })
    .into();

    // Скрытое подменю «⋯»: переименование + тумблеры живут здесь.
    let menu: Option<Element<'_, Message>> = if app.menu_open {
        let mut items: Vec<Element<'static, Message>> = Vec::new();
        // Переименовать можно личку и группу; у системного лога — нет.
        if app.chats[app.active_chat].id.key().is_some() {
            items.push(ghost_button("Переименовать чат", Message::OpenRename, s).into());
            // Удалить чат — только локально; пир продолжит писать, чат вернётся.
            items.push(
                // §3 Danger: hover #3D252B, граница #754047, r10.
                button(text("Удалить чат".to_string()).size(px(13.0, s)).color(C_DANGER))
                    .padding([8.0 * s, 12.0 * s])
                    .style(move |_theme: &Theme, status: button::Status| {
                        let background = match status {
                            button::Status::Hovered | button::Status::Pressed => {
                                Some(Background::Color(C_DANGER_SOFT))
                            }
                            _ => None,
                        };
                        button::Style {
                            background,
                            text_color: C_DANGER,
                            border: Border::default()
                                .rounded(10.0 * s)
                                .color(C_DANGER_BORDER)
                                .width(px(1.0, s)),
                            ..Default::default()
                        }
                    })
                    .on_press(Message::DeleteChat)
                    .into(),
            );
        }
        items.push(
            row![
                toggle(app.allow_profanity, Message::ToggleProfanity, s),
                text(if app.allow_profanity {
                    "Нецензурная лексика: разрешена"
                } else {
                    "Нецензурная лексика: скрыта"
                })
                .size(px(14.0, s))
                .font(F_REGULAR)
                .color(C_TEXT),
            ]
            .spacing(px(10.0, s))
            .align_y(Alignment::Center)
            .into(),
        );
        items.push(
            row![
                toggle(app.allow_links, Message::ToggleLinks, s),
                text(if app.allow_links {
                    "Ссылки: разрешены"
                } else {
                    "Ссылки: заблокированы"
                })
                .size(px(14.0, s))
                .font(F_REGULAR)
                .color(C_TEXT),
            ]
            .spacing(px(10.0, s))
            .align_y(Alignment::Center)
            .into(),
        );
        items.push(
            text("Фильтр запрещённого контента включён всегда и не отключается.")
                .size(px(11.0, s))
                .color(C_MUTED)
                .into(),
        );
        Some(
            container(Column::from_vec(items).spacing(px(8.0, s)).width(Fill))
                .padding(10.0 * s)
                .width(Fill)
                .style(move |_theme| container::Style {
                    background: Some(Background::Color(C_SURFACE_RAISED)),
                    border: Border::default().rounded(10.0 * s).color(C_BORDER),
                    ..Default::default()
                })
                .into(),
        )
    } else {
        None
    };

    // Инлайн-переименование: поле + сохранить/отмена (открывается из «⋯»).
    let rename_row: Option<Element<'_, Message>> = if app.rename_open {
        Some(
            container(
                row![
                    styled_input(text_input("Название чата…", &app.rename_draft))
                        .on_input(Message::RenameChanged)
                        .on_submit(Message::SaveRename)
                        .width(Fill),
                    ghost_button("Сохранить", Message::SaveRename, s),
                    ghost_button("Отмена", Message::CancelRename, s),
                ]
                .spacing(px(8.0, s))
                .align_y(Alignment::Center)
                .width(Fill),
            )
            .padding(8.0 * s)
            .width(Fill)
            .style(move |_theme| container::Style {
                background: Some(Background::Color(C_SURFACE_RAISED)),
                border: Border::default().rounded(10.0 * s).color(C_BORDER),
                ..Default::default()
            })
            .into(),
        )
    } else {
        None
    };

    // §7.3: макс. ширина пузыря — 70% ленты, кап 680 px.
    // Desktop-лента = win − sidebar − 2×24; compact — win − 2×16.
    let compact = matches!(
        ui::theme::breakpoint_for(app.win_size.width),
        ui::theme::Breakpoint::Compact | ui::theme::Breakpoint::Medium
    );
    let feed_w = if compact {
        app.win_size.width - 32.0
    } else {
        app.win_size.width - ui::theme::SIDEBAR_WIDTH - 48.0
    };
    let max_w = (0.7 * feed_w).clamp(240.0, 680.0);

    let lines: Vec<Element<'static, Message>> = app
        .chats[app.active_chat]
        .lines
        .iter()
        .enumerate()
        .map(|(idx, line)| chat_line(line, idx, s, max_w))
        .collect();
    let chat = scrollable(Column::from_vec(lines).spacing(px(12.0, s)).width(Fill))
        .width(Fill)
        .height(Fill)
        .anchor_bottom();

    // QR-панель: код + ссылка-приглашение на белом фоне, чтобы телефон
    // отсканировал или человек скопировал ссылку.
    let qr_panel: Option<Element<'_, Message>> =
        match (&app.qr_data, app.qr_open, app.invite.clone()) {
            (Some(data), true, Some(link)) => {
                // Длинная ссылка (с сертификатом) — QR плотнее:меньшим клетки.
                let cell = if link.len() > 300 { 2.0 } else { 4.0 };
                // Полный link не влезает в панель — показываем превью,
                // копируется всегда полный link (кнопка ниже).
                let preview = if link.len() > 110 {
                    format!("{}…", &link[..110])
                } else {
                    link.clone()
                };
                let caption = if app.chats[app.active_chat].id.has_qr() {
                    "QR или ссылка-приглашение — отправь собеседнику:".to_string()
                } else {
                    String::new()
                };
                Some(
                    container(
                        column![
                            qr_code(data)
                                .cell_size(px(cell, s))
                                .style(|_: &Theme| qr_code::Style {
                                    cell: Color::BLACK,
                                    background: Color::WHITE,
                                }),
                            text(caption)
                                .size(px(11.0, s))
                                .color(Color::from_rgb(0.35, 0.35, 0.40)),
                            text(preview)
                                .size(px(11.0, s))
                                .color(Color::from_rgb(0.25, 0.25, 0.30))
                                .width(Fill),
                            copy_link_button("Копировать ссылку", s),
                        ]
                        .spacing(px(6.0, s))
                        .align_x(Alignment::Center)
                        .width(Fill),
                    )
                    .padding(12.0 * s)
                    .width(Fill)
                    .style(move |_theme: &Theme| container::Style {
                        background: Some(Background::Color(Color::WHITE)),
                        border: Border::default().rounded(10.0 * s),
                        ..Default::default()
                    })
                    .into(),
                )
            }
            _ => None,
        };

    // §7.4: композер — поле #131922/#303B4A r14 (~48 px) + mic 48×48 + send 48×48.
    let composer_field = text_input("Написать сообщение…", &app.input)
        .on_input(Message::InputChanged)
        .on_submit(Message::Send)
        .padding([14.0 * s, 14.0 * s])
        .size(px(14.0, s))
        .width(Fill)
        .style(move |_theme: &Theme, status: text_input::Status| {
            let (bg, border_color, border_width) = match status {
                text_input::Status::Focused { .. } => (C_SURFACE_INPUT, C_PRIMARY, 2.0),
                text_input::Status::Hovered => (
                    C_SURFACE_INPUT,
                    Color::from_rgb(0.275, 0.325, 0.400), // #465366
                    1.0,
                ),
                text_input::Status::Disabled => (C_CARD, C_BORDER_SUBTLE, 1.0),
                text_input::Status::Active => (C_SURFACE_INPUT, C_BORDER, 1.0),
            };
            iced::widget::text_input::Style {
                background: Background::Color(bg),
                border: Border::default()
                    .rounded(14.0 * s)
                    .color(border_color)
                    .width(Pixels(border_width)),
                icon: C_MUTED,
                placeholder: C_MUTED,
                value: C_TEXT,
                selection: C_PRIMARY,
            }
        });
    let input_row = row![
        composer_field,
        mic_icon_button(app.muted, s),
        send_icon_button(
            if app.input.trim().is_empty() {
                None
            } else {
                Some(Message::Send)
            },
            s,
        ),
    ]
    .spacing(px(10.0, s))
    .align_y(Alignment::Center);
    let composer: Element<'_, Message> = container(
        column![
            subtle_rule(s),
            container(input_row.width(Fill)).padding([12.0 * s, 24.0 * s]).width(Fill),
        ]
        .width(Fill),
    )
    .width(Fill)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(C_PANEL)),
        ..Default::default()
    })
    .into();

    let mut body = column![]
        .spacing(px(8.0, s))
        .width(Fill)
        .height(Fill);
    if let Some(m) = menu {
        body = body.push(m);
    }
    if let Some(r) = rename_row {
        body = body.push(r);
    }
    // §7.3: лента — vpad 20 / hpad 24, фон C_BG.
    body = body.push(
        container(chat)
            .padding([20.0 * s, 24.0 * s])
            .width(Fill)
            .height(Fill),
    );
    if let Some(q) = qr_panel {
        body = body.push(q);
    }
    // Системный лог — только чтение, поля ввода нет.
    if app.chats[app.active_chat].id.has_qr() {
        body = body.push(composer);
    } else {
        body = body.push(
            container(column![
                subtle_rule(s),
                container(text("системный лог — только чтение").size(px(12.0, s)).color(C_MUTED))
                    .padding([12.0 * s, 24.0 * s])
                    .width(Fill),
            ]
            .width(Fill))
            .width(Fill)
            .style(move |_theme| container::Style {
                background: Some(Background::Color(C_PANEL)),
                ..Default::default()
            }),
        );
    }

    // §7.1: хедер flush сверху (C_PANEL), остальное без внешнего padding.
    container(column![header, body].width(Fill).height(Fill)).into()
}
