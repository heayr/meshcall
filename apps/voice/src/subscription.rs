//! Подписки iced: шина событий mesh, тик, ресайз окна, Ctrl+=/-/0.

use crate::*;
use std::time::Duration;
use tokio_stream::wrappers::BroadcastStream;

pub(crate) fn subscription(_app: &App) -> iced::Subscription<Message> {
    iced::Subscription::batch([
        iced::Subscription::run(|| {
            use tokio_stream::StreamExt;
            BroadcastStream::new(EVENTS.get().unwrap().subscribe())
                .filter_map(|r| r.ok())
                .map(Message::MeshEvent)
        }),
        // Android IME (JNI-мост): мёртвая шина на desktop, безвредна.
        iced::Subscription::run(|| {
            use tokio_stream::StreamExt;
            BroadcastStream::new(ime_sender().subscribe())
                .filter_map(|r| r.ok())
                .map(Message::ImeEvent)
        }),
        // Android-пермишены (JNI-мост): итог диалога RECORD_AUDIO.
        // Мёртвая шина на desktop, безвредна.
        iced::Subscription::run(|| {
            use tokio_stream::StreamExt;
            BroadcastStream::new(perm_sender().subscribe())
                .filter_map(|r| r.ok())
                .map(Message::MicPermissionResult)
        }),
        // Android window insets (JNI-мост): мёртвая шина на desktop.
        // Первичное значение — до/at старта подписки: JNI мог отправить до
        // появления receiver'а (broadcast без receiver'ов теряется).
        iced::Subscription::run(|| {
            use tokio_stream::StreamExt;
            BroadcastStream::new(insets_subscribe())
                .filter_map(|r| r.ok())
                .chain(tokio_stream::iter(vec![insets_current()]))
                .map(Message::InsetsChanged)
        }),
        // Тик раз в 500мс: чаще — полное view() (дорого на ленте),
        // тосты/ринг-таймауты 500мс granularity — достаточно.
        iced::time::every(Duration::from_millis(500)).map(|_| Message::Tick),
        iced::event::listen_with(window_events),
        {
            use iced::keyboard::{Event as KeyboardEvent, Key, Modifiers, key::Named};
            iced::keyboard::listen().filter_map(|event| {
                if let KeyboardEvent::KeyPressed { key, modifiers, .. } = event {
                    if key == Key::Named(Named::BrowserBack)
                        || key == Key::Named(Named::Escape)
                    {
                        return Some(Message::Back);
                    }
                    if modifiers.contains(Modifiers::CTRL) {
                        if let Key::Character(c) = key {
                            match c.as_str() {
                                "+" | "=" => return Some(Message::ScaleUp),
                                "-" | "_" => return Some(Message::ScaleDown),
                                "0" => return Some(Message::ScaleReset),
                                _ => {}
                            }
                        }
                    }
                }
                None
            })
        },
    ])
}

/// Фильтр runtime-событий: только ресайз окна → Message::WindowResized (UI-only).
/// Сигнатура listen_with требует fn item, не замыкание.
pub(crate) fn window_events(
    event: iced::Event,
    _status: iced::event::Status,
    _window: iced::window::Id,
) -> Option<Message> {
    match event {
        iced::Event::Window(iced::window::Event::Resized(size)) => {
            Some(Message::WindowResized(size))
        }
        _ => None,
    }
}
