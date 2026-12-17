//! Экраны секций compact-оболочки: «Звонки» и «Контакты».
//! Логика сети/звонков сюда не переносится — только вёрстка по данным App.

use crate::*;
use super::theme::*;
use super::widgets::*;
use super::shell::top_inset;

use iced::widget::{
    button, center, column, container, row, scrollable, space, text, text_input, Column, Stack,
};

use iced::{
    Alignment, Background, Border, Color, Element, Fill, Padding, Theme,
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

/// «Звонки». История звонков пока не персистится — честный пустой стейт;
/// при активном звонке — полноэкранный экран звонка (аватар, имя, действия).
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
        let status = if incoming {
            "Входящий звонок"
        } else if calling {
            "Набираем…"
        } else {
            "Идёт звонок"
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
            row![
                call_control(
                    mic_icon,
                    if app.muted { "Вкл. микрофон" } else { "Микрофон" },
                    mic_bg,
                    Message::ToggleMic,
                    s,
                ),
                call_control(ICON_CALL_END, "Завершить", C_DANGER, Message::EndCall, s),
            ]
            .spacing(px(56.0, s))
            .align_y(Alignment::Start)
            .into()
        };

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

    // Пустой стейт в стиле Telegram: иконка в мягком круге + подписи по центру.
    container(center(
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
    .into()
}

/// «Контакты»: найденные пиры. Тап по строке — открыть личку.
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
            button(row_content)
                .width(Fill)
                .height(px(56.0, s))
                .padding(Padding {
                    top: 6.0 * s,
                    right: 16.0 * s,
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
                .on_press(Message::OpenDm(id))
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
