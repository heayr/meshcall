//! Экраны секций compact-оболочки: «Звонки» и «Контакты».
//! Логика сети/звонков сюда не переносится — только вёрстка по данным App.

use crate::*;
use super::theme::*;
use super::widgets::*;
use super::shell::{bottom_inset, top_inset};

use iced::widget::{
    button, center, column, container, image::Image, row, scrollable, space, text, text_input,
    Column, Stack,
};

use iced::{
    Alignment, Background, Border, Color, ContentFit, Element, Fill, Padding, Theme,
};

/// Кнопка-действие звонка: цветной круг 64 + подпись снизу (Telegram-style).
fn call_control(
    icon_bytes: &'static [u8],
    label: &str,
    bg: Color,
    msg: Message,
    s: f32,
) -> Element<'static, Message> {
    column![
        solid_round_button(icon_bytes, 26.0, 64.0, bg, msg, s),
        text(label.to_string())
            .size(px(12.0, s))
            .color(C_TEXT_SECONDARY),
    ]
    .spacing(px(8.0, s))
    .align_x(Alignment::Center)
    .into()
}

/// Таймер активного звонка (m:ss) по call_started.
fn call_timer(app: &App) -> String {
    app.call_started
        .map(|t| format_dur(t.elapsed().as_secs().min(u32::MAX as u64) as u32))
        .unwrap_or_default()
}

/// Время записи истории как HH:MM (локально).
fn call_time(at: u64) -> String {
    let Ok(utc) = time::OffsetDateTime::from_unix_timestamp(at as i64) else {
        return String::new();
    };
    let local = time::OffsetDateTime::now_local()
        .map(|n| n.offset())
        .unwrap_or(time::UtcOffset::UTC);
    let t = utc.to_offset(local);
    format!("{:02}:{:02}", t.hour(), t.minute())
}

/// Строка статуса/направления записи истории звонка.
fn call_history_line(e: &CallEntry) -> String {
    let base = match e.outcome.as_str() {
        "answered" => {
            if e.dir_out {
                "Исходящий"
            } else {
                "Входящий"
            }
        }
        "missed" => "Пропущенный",
        "declined" => "Отклонён",
        "cancelled" => "Отменён",
        "no_answer" => "Нет ответа",
        _ => "",
    };
    let mut line = if e.video {
        format!("Видео · {base}")
    } else {
        base.to_string()
    };
    if e.dur > 0 {
        line.push_str(&format!(" · {}", format_dur(e.dur)));
    }
    line
}

/// «Звонки»: активный звонок (полноэкранный голос/видео) либо история звонков.
pub(crate) fn calls_screen(app: &App, s: f32) -> Element<'_, Message> {
    let peer = app
        .incoming
        .as_ref()
        .or(app.calling.as_ref())
        .or(app.call.as_ref());
    if let Some(p) = peer {
        let name = app.peer_name(*p);
        let incoming = app.incoming.is_some();
        let calling = app.calling.is_some();
        let active = app.call.is_some();
        let timer = call_timer(app);

        let video_mode = active
            && (app.video_on
                || app.remote_video_on
                || app.remote_video.is_some()
                || app.video_ever
                || app.call_video_request
                || app.incoming_video);

        let status = if incoming {
            if app.incoming_video {
                "Входящий видеозвонок".to_string()
            } else {
                "Входящий звонок".to_string()
            }
        } else if calling {
            if app.call_video_request {
                "Видеозвонок…".to_string()
            } else {
                "Набираем…".to_string()
            }
        } else if timer.is_empty() {
            "Соединение…".to_string()
        } else {
            timer.clone()
        };

        let controls: Element<'_, Message> = if incoming {
            row![
                call_control(ICON_CALL_END, "Отклонить", C_DANGER, Message::DeclineCall, s),
                call_control(ICON_CALL_ACCEPT, "Ответить", C_SUCCESS, Message::AnswerCall, s),
            ]
            .spacing(px(56.0, s))
            .align_y(Alignment::Start)
            .into()
        } else if calling {
            row![call_control(ICON_CALL_END, "Отмена", C_DANGER, Message::CancelCall, s)].into()
        } else {
            let mic_icon = if app.muted {
                ICON_MIC_MUTED_WHITE
            } else {
                ICON_MIC_WHITE
            };
            let mic_bg = if app.muted {
                C_SURFACE_PRESSED
            } else {
                C_SURFACE_RAISED
            };
            let video_icon = if app.video_on {
                ICON_VIDEO_WHITE
            } else {
                ICON_VIDEO_OFF_WHITE
            };
            let video_bg = if app.video_on {
                C_SURFACE_RAISED
            } else {
                C_SURFACE_PRESSED
            };
            row![
                call_control(
                    mic_icon,
                    if app.muted { "Вкл. микро" } else { "Микрофон" },
                    mic_bg,
                    Message::ToggleMic,
                    s,
                ),
                call_control(
                    video_icon,
                    if app.video_on { "Видео" } else { "Видео выкл" },
                    video_bg,
                    Message::ToggleVideo,
                    s,
                ),
                call_control(ICON_CALL_END, "Завершить", C_DANGER, Message::EndCall, s),
            ]
            .spacing(px(28.0, s))
            .align_y(Alignment::Start)
            .into()
        };

        if video_mode {
            // Видеорежим: сверху имя/таймер, по центру кадр собеседника
            // (Fill) с PiP локального превью, снизу кнопки.
            let header: Element<'_, Message> = container(
                column![
                    text(name.clone())
                        .size(px(18.0, s))
                        .font(F_SEMIBOLD)
                        .color(C_TEXT),
                    text(status.clone())
                        .size(px(13.0, s))
                        .color(C_TEXT_SECONDARY),
                ]
                .spacing(px(2.0, s))
                .align_x(Alignment::Center)
                .width(Fill),
            )
            .width(Fill)
            .padding(Padding {
                top: 12.0 * s + top_inset(app),
                right: 16.0 * s,
                bottom: 8.0 * s,
                left: 16.0 * s,
            })
            .into();

            let video_base: Element<'_, Message> = if let Some((_, handle)) = app.remote_video.clone() {
                container(
                    Image::new(handle)
                        .content_fit(ContentFit::Cover)
                        .width(Fill)
                        .height(Fill),
                )
                .width(Fill)
                .height(Fill)
                .style(move |_theme: &Theme| container::Style {
                    background: Some(Background::Color(Color::from_rgb(0.03, 0.04, 0.055))),
                    ..Default::default()
                })
                .into()
            } else {
                let hint = if app.remote_video_on {
                    "Видео собеседника…"
                } else {
                    "Камера собеседника выключена"
                };
                container(center(
                    column![
                        avatar_auto(&name, 112.0, s),
                        text(hint).size(px(14.0, s)).color(C_TEXT_SECONDARY),
                    ]
                    .spacing(px(12.0, s))
                    .align_x(Alignment::Center),
                ))
                .width(Fill)
                .height(Fill)
                .style(move |_theme: &Theme| container::Style {
                    background: Some(Background::Color(Color::from_rgb(0.03, 0.04, 0.055))),
                    ..Default::default()
                })
                .into()
            };

            let video_area: Element<'_, Message> = if let Some((_, handle)) = app.local_video.clone() {
                let pip: Element<'_, Message> = container(
                    Image::new(handle)
                        .content_fit(ContentFit::Cover)
                        .width(px(88.0, s))
                        .height(px(116.0, s)),
                )
                .width(px(88.0, s))
                .height(px(116.0, s))
                .padding(px(2.0, s))
                .style(move |_theme: &Theme| container::Style {
                    background: Some(Background::Color(C_PANEL)),
                    border: Border::default()
                        .rounded(10.0 * s)
                        .width(px(1.0, s))
                        .color(Color::from_rgba(1.0, 1.0, 1.0, 0.35)),
                    ..Default::default()
                })
                .into();
                let pip_layer: Element<'_, Message> = container(pip)
                    .width(Fill)
                    .height(Fill)
                    .padding(Padding {
                        top: 0.0,
                        right: 16.0 * s,
                        bottom: 16.0 * s,
                        left: 0.0,
                    })
                    .align_x(Alignment::End)
                    .align_y(Alignment::End)
                    .into();
                Stack::from_vec(vec![video_base])
                    .width(Fill)
                    .height(Fill)
                    .push(pip_layer)
                    .into()
            } else {
                video_base
            };

            let bottom: Element<'_, Message> = container(controls)
                .width(Fill)
                .center_x(Fill)
                .padding(Padding {
                    top: 12.0 * s,
                    right: 0.0,
                    bottom: 18.0 * s + bottom_inset(app),
                    left: 0.0,
                })
                .into();

            return column![header, video_area, bottom]
                .width(Fill)
                .height(Fill)
                .into();
        }

        return container(center(
            column![
                avatar_auto(&name, 112.0, s),
                column![
                    text(name).size(px(22.0, s)).font(F_SEMIBOLD).color(C_TEXT),
                    text(status).size(px(14.0, s)).color(C_TEXT_SECONDARY),
                ]
                .spacing(px(4.0, s))
                .align_x(Alignment::Center),
                container(controls).padding(Padding {
                    top: 28.0 * s,
                    ..Default::default()
                }),
            ]
            .spacing(px(16.0, s))
            .align_x(Alignment::Center),
        ))
        .width(Fill)
        .height(Fill)
        .into();
    }

    // История звонков: пустой стейт или список (calls.json, новые первыми).
    if app.call_log.is_empty() {
        return container(center(
            column![
                container(center(icon(ICON_PHONE, 34.0, s)))
                    .width(px(96.0, s))
                    .height(px(96.0, s))
                    .style(move |_theme: &Theme| container::Style {
                        background: Some(Background::Color(C_SURFACE)),
                        border: Border::default().rounded(48.0 * s),
                        ..Default::default()
                    }),
                text("Звонков пока нет")
                    .size(px(16.0, s))
                    .font(F_SEMIBOLD)
                    .color(C_TEXT),
                text("История звонков появится здесь")
                    .size(px(13.0, s))
                    .color(C_MUTED),
            ]
            .spacing(px(8.0, s))
            .align_x(Alignment::Center),
        ))
        .width(Fill)
        .height(Fill)
        .padding(Padding::from(24.0 * s))
        .into();
    }

    let idle = !app.call_busy();
    let empty_slot = || -> Element<'static, Message> {
        container(space::horizontal())
            .width(px(44.0, s))
            .height(px(44.0, s))
            .into()
    };
    let items: Vec<Element<'_, Message>> = app
        .call_log
        .iter()
        .map(|e| {
            let name = e.name.clone();
            let peer_id = PeerId::from_hex(&e.peer);
            let missed = e.outcome == "missed" || (e.outcome == "declined" && !e.dir_out);
            let icon_bytes = if missed {
                ICON_CALL_MISSED
            } else if e.dir_out {
                ICON_CALL_OUT
            } else {
                ICON_CALL_IN
            };
            let status_color = if missed {
                C_DANGER
            } else if e.outcome == "answered" {
                C_TEXT_SECONDARY
            } else {
                C_MUTED
            };
            let status_line = call_history_line(e);
            let when = call_time(e.at);

            let info = column![
                text(truncate_chat_text(&name, 22))
                    .size(px(15.0, s))
                    .font(F_MEDIUM)
                    .color(if missed { C_DANGER } else { C_TEXT }),
                row![
                    icon(icon_bytes, 13.0, s),
                    text(truncate_chat_text(&status_line, 28))
                        .size(px(12.0, s))
                        .color(status_color),
                ]
                .spacing(px(4.0, s))
                .align_y(Alignment::Center),
            ]
            .spacing(px(3.0, s))
            .width(Fill);

            let phone_btn: Element<'_, Message> = match peer_id {
                Some(id) if idle => {
                    icon_ghost_button(ICON_PHONE, 18.0, Message::CallPeer(id), s)
                }
                _ => empty_slot(),
            };
            let video_btn: Element<'_, Message> = match peer_id {
                Some(id) if idle => {
                    icon_ghost_button(ICON_VIDEO, 18.0, Message::CallPeerVideo(id), s)
                }
                _ => empty_slot(),
            };

            container(
                row![
                    avatar_auto(&name, 44.0, s),
                    info,
                    container(text(when).size(px(11.5, s)).color(C_MUTED))
                        .padding(Padding {
                            top: 0.0,
                            right: 4.0 * s,
                            bottom: 0.0,
                            left: 0.0,
                        }),
                    phone_btn,
                    video_btn,
                ]
                .spacing(px(8.0, s))
                .align_y(Alignment::Center)
                .width(Fill),
            )
            .width(Fill)
            .padding(Padding {
                top: 6.0 * s,
                right: 8.0 * s,
                bottom: 6.0 * s,
                left: 12.0 * s,
            })
            .into()
        })
        .collect();

    let list = Column::from_vec(items).spacing(px(0.0, s)).width(Fill);
    scrollable(container(list).width(Fill).padding([4.0 * s, 0.0]))
        .width(Fill)
        .height(Fill)
        .into()
}

/// «Контакты»: найденные пиры. Тап по строке — открыть личку,
/// кнопки справа — голосовой/видеозвонок.
pub(crate) fn contacts_screen(app: &App, s: f32) -> Element<'_, Message> {
    let mut rows: Vec<(PeerId, String)> = app
        .peers
        .iter()
        .map(|(id, st)| (*id, st.name.clone()))
        .collect();
    rows.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));

    if rows.is_empty() {
        let body: Element<'_, Message> = container(
            column![
                text("Контактов пока нет").size(px(14.0, s)).color(C_MUTED),
                text("Пиром рядом — он появится здесь").size(px(12.0, s)).color(C_TEXT_DISABLED),
            ]
            .spacing(px(4.0, s))
            .align_x(Alignment::Center)
            .width(Fill),
        )
        .padding(Padding {
            top: 48.0 * s,
            right: 16.0 * s,
            bottom: 48.0 * s,
            left: 16.0 * s,
        })
        .width(Fill)
        .into();
        return scrollable(container(body).width(Fill).height(Fill))
            .width(Fill)
            .height(Fill)
            .into();
    }

    let idle = !app.call_busy();
    let empty_slot = || -> Element<'static, Message> {
        container(space::horizontal())
            .width(px(40.0, s))
            .height(px(40.0, s))
            .into()
    };
    let items: Vec<Element<'_, Message>> = rows
        .into_iter()
        .map(|(id, name)| {
            let row_content = row![
                avatar_auto(&name, 44.0, s),
                column![
                    text(name.clone())
                        .size(px(14.0, s))
                        .font(F_MEDIUM)
                        .color(C_TEXT),
                    text(short_id(id)).size(px(12.0, s)).color(C_MUTED),
                ]
                .spacing(px(2.0, s)),
            ]
            .spacing(px(12.0, s))
            .align_y(Alignment::Center);
            let open_btn = button(row_content)
                .width(Fill)
                .height(px(56.0, s))
                .padding(Padding {
                    top: 6.0 * s,
                    right: 8.0 * s,
                    bottom: 6.0 * s,
                    left: 16.0 * s,
                })
                .style(move |_theme: &Theme, status: button::Status| {
                    let background = match status {
                        button::Status::Hovered | button::Status::Pressed => {
                            Some(Background::Color(C_SURFACE_HOVER))
                        }
                        _ => None,
                    };
                    button::Style {
                        background,
                        text_color: C_TEXT,
                        border: Border::default().width(0.0),
                        ..Default::default()
                    }
                })
                .on_press(Message::OpenDm(id));
            let phone_btn: Element<'_, Message> = if idle {
                icon_ghost_button(ICON_PHONE, 18.0, Message::CallPeer(id), s)
            } else {
                empty_slot()
            };
            let video_btn: Element<'_, Message> = if idle {
                icon_ghost_button(ICON_VIDEO, 18.0, Message::CallPeerVideo(id), s)
            } else {
                empty_slot()
            };
            container(
                row![open_btn, phone_btn, video_btn]
                    .spacing(px(0.0, s))
                    .align_y(Alignment::Center)
                    .width(Fill),
            )
            .width(Fill)
            .padding(Padding {
                top: 0.0,
                right: 8.0 * s,
                bottom: 0.0,
                left: 0.0,
            })
            .into()
        })
        .collect();

    let list = Column::from_vec(items).spacing(0.0).width(Fill);
    scrollable(container(list).width(Fill))
        .width(Fill)
        .height(Fill)
        .into()
}
/// Ограничение длины текста без разрыва UTF-8.
fn truncate_chat_text(src: &str, max: usize) -> String {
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

/// Телефонный список чатов в стиле Telegram (compact: таб «Чаты»).
pub(crate) fn chats_screen(app: &App, s: f32) -> Element<'_, Message> {
    let q = app.search_query.trim().to_lowercase();

    // Заголовок: крупный, ниже статуса Android (без бургера — меню не нужно).
    let header = container(
        text("Чаты").size(px(23.0, s)).font(F_SEMIBOLD).color(C_TEXT),
    )
    .width(Fill)
    .padding(Padding {
        top: 4.0 * s + top_inset(app),
        right: 16.0 * s,
        bottom: 4.0 * s,
        left: 16.0 * s,
    });

    // Поиск.
    let search = container(
        row![
            icon(ICON_SEARCH, 16.0, s),
            tracked_input(
                text_input("Поиск…", &app.search_query)
                    .on_input(Message::SearchChanged)
                    .size(px(14.0, s))
                    .padding([0.0, 0.0])
                    .width(Fill)
                    .style(
                        move |_theme: &Theme, _status: text_input::Status| {
                            text_input::Style {
                                background: Background::Color(Color::TRANSPARENT),
                                border: Border::default(),
                                icon: C_MUTED,
                                placeholder: C_MUTED,
                                value: C_TEXT,
                                selection: C_PRIMARY,
                            }
                        },
                    ),
                FocusedFieldKind::Search,
            ),
        ]
        .spacing(px(10.0, s))
        .align_y(Alignment::Center)
        .width(Fill),
    )
    .width(Fill)
    .height(px(44.0, s))
    .padding([0.0, 12.0 * s])
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(C_SURFACE_INPUT)),
        border: Border::default()
            .rounded(12.0 * s)
            .color(C_BORDER_SUBTLE)
            .width(px(1.0, s)),
        ..Default::default()
    });

    // Отбираем чаты по названию.
    let filtered: Vec<(usize, &ChatMeta)> = app
        .chats
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            q.is_empty() || app.chat_title(&c.id).to_lowercase().contains(q.as_str())
        })
        .collect();

    // Система не считается пользовательским чатом.
    let has_user_chats = filtered.iter().any(|(_, c)| !matches!(c.id, ChatId::System));

    let mut items: Vec<Element<'_, Message>> = Vec::new();

    if !has_user_chats {
        items.push(
            container(
                text("Чатов пока нет").size(px(13.0, s)).color(C_MUTED),
            )
            .width(Fill)
            .padding(Padding {
                top: 8.0 * s,
                right: 12.0 * s,
                bottom: 12.0 * s,
                left: 12.0 * s,
            })
            .into(),
        );
    }

    for (i, c) in filtered {
        let title = app.chat_title(&c.id);

        // Последнее пользовательское сообщение.
        let last = c.lines.iter().rev().find(|line| !line.system);

        let preview = last
            .map(|line| line.text.clone())
            .unwrap_or_else(|| {
                if matches!(c.id, ChatId::System) {
                    "События и подключения".to_string()
                } else {
                    "Нет сообщений".to_string()
                }
            });

        let preview_ts = last.map(|line| line.ts.clone()).unwrap_or_default();

        let is_system = matches!(c.id, ChatId::System);

        // Название и последнее сообщение.
        let info = column![
            text(truncate_chat_text(&title, 24))
                .size(px(15.0, s))
                .font(F_SEMIBOLD)
                .color(C_TEXT),
            text(truncate_chat_text(&preview, 34))
                .size(px(13.0, s))
                .color(C_MUTED),
        ]
        .spacing(px(4.0, s))
        .width(Fill);

        // Непрочитанные (фикс-слот против джиттера, у Системы — пусто).
        let badge: Element<'_, Message> = if c.unread > 0 && !is_system {
            let label = if c.unread > 99 { "99+".to_string() } else { c.unread.to_string() };
            let badge_width = (7.0 * label.chars().count() as f32 + 10.0).clamp(20.0, 56.0);
            container(
                text(label)
                    .size(px(11.0, s))
                    .font(F_SEMIBOLD)
                    .color(BTN_PRIMARY_TEXT),
            )
            .width(px(badge_width, s))
            .height(px(20.0, s))
            .center_x(px(badge_width, s))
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

        // Время и бейдж.
        let right = column![
            container(text(preview_ts).size(px(11.5, s)).color(C_MUTED))
                .height(px(16.0, s)),
            badge,
        ]
        .spacing(px(6.0, s))
        .align_x(Alignment::End)
        .width(px(56.0, s));

        // Строка чата: аватар 52, текст, время/бейдж. Тач-таргет 72 px.
        let row_content = row![avatar_auto(&title, 52.0, s), info, right]
            .spacing(px(10.0, s))
            .align_y(Alignment::Center)
            .width(Fill);

        let active = i == app.active_chat;

        let chat_button = button(row_content)
            .width(Fill)
            .height(px(72.0, s))
            .padding(Padding {
                top: 10.0 * s,
                right: 12.0 * s,
                bottom: 10.0 * s,
                left: 12.0 * s,
            })
            .style(move |_theme: &Theme, status: button::Status| {
                let background = match status {
                    button::Status::Hovered | button::Status::Pressed => C_SURFACE_HOVER,
                    _ if active => C_SELECTED,
                    _ => Color::TRANSPARENT,
                };
                button::Style {
                    background: Some(Background::Color(background)),
                    text_color: C_TEXT,
                    border: Border::default().rounded(12.0 * s),
                    ..Default::default()
                }
            })
            .on_press(Message::OpenChat(i));

        items.push(chat_button.into());
    }

    let list = scrollable(
        container(
            Column::from_vec(items).spacing(px(2.0, s)).width(Fill),
        )
        .width(Fill)
        .padding([0.0, 8.0 * s]),
    )
    .width(Fill)
    .height(Fill);

    let base: Element<'_, Message> = container(
        column![
            header,
            container(search).width(Fill).padding([0.0, 16.0 * s]),
            list,
        ]
        .spacing(px(8.0, s))
        .width(Fill)
        .height(Fill),
    )
    .width(Fill)
    .height(Fill)
    .into();

    // FAB «Новый чат» (Telegram-style): круглая accent-кнопка справа снизу,
    // в зоне большого пальца; открывает bottom sheet с действиями.
    let fab = button(icon(ICON_PLUS_DARK, 24.0, s))
        .width(px(56.0, s))
        .height(px(56.0, s))
        .padding(0.0)
        .style(move |_theme: &Theme, status: button::Status| {
            let bg = match status {
                button::Status::Hovered => BTN_PRIMARY_HOVER,
                button::Status::Pressed => BTN_PRIMARY_PRESSED,
                _ => C_PRIMARY,
            };
            button::Style {
                background: Some(Background::Color(bg)),
                text_color: BTN_PRIMARY_TEXT,
                border: Border::default().rounded(28.0 * s),
                shadow: iced::Shadow {
                    color: Color::from_rgba(0.0, 0.0, 0.0, 0.35),
                    offset: iced::Vector::new(0.0, 3.0 * s),
                    blur_radius: 8.0 * s,
                },
                ..Default::default()
            }
        })
        .on_press(Message::ToggleNewChat);
    let fab_layer: Element<'_, Message> = container(fab)
        .width(Fill)
        .height(Fill)
        .padding(Padding {
            top: 0.0,
            right: 16.0 * s,
            bottom: 16.0 * s,
            left: 0.0,
        })
        .align_x(Alignment::End)
        .align_y(Alignment::End)
        .into();

    Stack::from_vec(vec![base])
        .width(Fill)
        .height(Fill)
        .push(fab_layer)
        .into()
}
