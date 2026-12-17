//! Экраны секций compact-оболочки: «Звонки» и «Контакты».
//! Логика сети/звонков сюда не переносится — только вёрстка по данным App.

use crate::*;
use super::theme::*;
use super::widgets::*;
use iced::widget::{button, column, container, row, scrollable, text, Column};
use iced::{Alignment, Background, Border, Element, Fill, Padding, Theme};

/// «Звонки». История звонков пока не персистится — честный пустой стейт;
/// при активном звонке показываем карточку текущего состояния.
pub(crate) fn calls_screen(app: &App, s: f32) -> Element<'_, Message> {
    let peer = app
        .incoming
        .as_ref()
        .or(app.calling.as_ref())
        .or(app.call.as_ref());
    let body: Element<'_, Message> = match peer {
        Some(p) => {
            let name = app.peer_name(*p);
            let status = if app.incoming.is_some() {
                "Входящий звонок"
            } else if app.calling.is_some() {
                "Набираем…"
            } else {
                "Идёт звонок"
            };
            container(
                column![
                    avatar_auto(&name, 64.0, s),
                    text(name).size(px(16.0, s)).font(F_MEDIUM).color(C_TEXT),
                    text(status).size(px(13.0, s)).color(C_TEXT_SECONDARY),
                ]
                .spacing(px(8.0, s))
                .align_x(Alignment::Center)
                .width(Fill),
            )
            .padding(Padding {
                top: 32.0 * s,
                right: 16.0 * s,
                bottom: 32.0 * s,
                left: 16.0 * s,
            })
            .width(Fill)
            .into()
        }
        None => container(
            column![
                text("Звонков пока нет").size(px(14.0, s)).color(C_MUTED),
                text("Здесь появится история звонков").size(px(12.0, s)).color(C_TEXT_DISABLED),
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
        .into(),
    };
    scrollable(container(body).width(Fill).height(Fill))
        .width(Fill)
        .height(Fill)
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