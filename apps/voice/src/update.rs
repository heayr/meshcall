//! Обработка сообщений (update): действия пользователя и события mesh.

use crate::*;
use iced::widget::qr_code;
use mc_protocol::{ChatTag, Profile};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;
use mc_protocol::{illicit, links, profanity};

pub(crate) fn update(app: &mut App, msg: Message) -> iced::Task<Message> {
    // Персист: чаты пишем на диск только при изменениях, переписки.
    let dirty = matches!(
        &msg,
        Message::Send
            | Message::DeleteLine(_)
            | Message::DeleteChat
            | Message::MeshEvent(MeshEvent::Chat { .. })
            | Message::MeshEvent(MeshEvent::Deleted { .. })
            // Отправка по кнопке «готово» на Android-клавиатуре.
            | Message::ImeEvent(crate::ime_bridge::ImeEvent::EditorAction(2 | 6 | 7))
    );
    let task = update_inner(app, msg);
    if dirty {
        persist_chats(app);
    }
    task
}

/// Начать исходящий звонок (голос или видео): Ring/VideoRing + ожидание ответа.
fn start_outgoing_call(app: &mut App, peer: PeerId, video: bool) {
    if app.call_busy() {
        return;
    }
    let sent = if video {
        app.mesh.send_video_ring(peer)
    } else {
        app.mesh.send_ring(peer)
    };
    if sent {
        app.calling = Some(peer);
        app.ring_since = Some(Instant::now());
        app.call_outgoing = true;
        app.call_video_request = video;
        app.incoming_video = false;
        app.call_ring_unix = now_unix();
        app.call_started = None;
        app.screen = Screen::Calls;
        app.bottom_tab = 1;
        app.drawer_open = false;
        app.qr_open = false;
        app.qr_data = None;
        app.invite = None;
    } else {
        app.toast("пир оффлайн — звонок не состоялся");
    }
}

/// Входящий звонок/видеозвонок: занято — RingEnd, иначе ринг + экран звонка.
fn handle_incoming_ring(app: &mut App, from: PeerId, video: bool) {
    if app.in_call() {
        let mut inc = app.mesh.incoming.lock().unwrap();
        if *inc == Some(from) {
            *inc = None;
        }
        drop(inc);
        app.mesh.send_ring_end(from);
        return;
    }
    app.incoming = Some(from);
    app.incoming_video = video;
    app.call_outgoing = false;
    app.call_video_request = false;
    app.call_started = None;
    app.call_ring_unix = now_unix();
    app.ring_since = Some(Instant::now());
    app.screen = Screen::Calls;
    app.bottom_tab = 1;
    app.drawer_open = false;
    app.qr_open = false;
    app.qr_data = None;
    app.invite = None;
    // Рингтон: отдельный std-поток, слушает mesh.incoming.
    spawn_ringtone(app.mesh.out_tx.clone(), app.mesh.incoming.clone());
    let name = app.peer_name(from);
    let kind = if video { "видеозвонок" } else { "звонок" };
    app.toast(format!("входящий {} от {}", kind, name));
}

fn update_inner(app: &mut App, msg: Message) -> iced::Task<Message> {
    match msg {
        Message::BottomTabSelected(tab_index) => {
            app.bottom_tab = tab_index;
            // Смена таба меняет главный экран.
            match tab_index {
                0 => app.screen = Screen::Chats,
                1 => app.screen = Screen::Calls,
                2 => app.screen = Screen::Contacts,
                3 => app.screen = Screen::Settings,
                _ => {},
            }
            iced::Task::none()
        }
        // Android IME (JNI-мост): Gboard шлёт текст через MeshInputConnection →
        // nativeCommitText/nativeDeleteSurrounding/nativeEditorAction → шина IME_EVENTS
        // → subscription → сюда. winit TextEvent-путь на Android мёртв (IME не идёт
        // в нативную очередь ввода), JNI — единственный живой канал.
        Message::ImeEvent(e) => match e {
            crate::ime_bridge::ImeEvent::Commit(s) => {
                app.input.push_str(&s);
                iced::Task::none()
            }
            crate::ime_bridge::ImeEvent::Delete { before, after } => {
                // Курсор всегда в конце строки (MeshEdit не держит текст, IME не
                // отслеживает позицию): before/after — UTF-16 единицы с хвоста.
                let _ = after;
                let mut units: Vec<u16> = app.input.encode_utf16().collect();
                let n = (before.max(0) as usize).min(units.len());
                units.truncate(units.len() - n);
                app.input = String::from_utf16_lossy(&units);
                iced::Task::none()
            }
            // EditorInfo: DONE=2, GO=6, SEND=7 — кнопка «отправить» на клавиатуре.
            crate::ime_bridge::ImeEvent::EditorAction(action) => {
                if matches!(action, 2 | 6 | 7) {
                    update_inner(app, Message::Send)
                } else {
                    iced::Task::none()
                }
            }
        },
        Message::InputChanged(s) => {
            app.input = s;
            iced::Task::none()
        }
        Message::Send => {
            let text = app.input.trim().to_string();
            if !text.is_empty() {
                let prof_hit = if app.allow_profanity {
                    None
                } else {
                    profanity::check(&text)
                };
                if let Some(hit) = illicit::check(&text) {
                    // Сообщение с запрещённым контентом не уходит в сеть.
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: format!(
                            "сообщение заблокировано фильтром: {} (совпадение: «{}»)",
                            illicit_category_name(hit.category),
                            hit.token
                        ),
                        mine: false,
                    sent_at: None,
                    sent_unix: None,
                    msg_id: None,
                    });
                    trim_chat(app);
                    app.input.clear();
                } else if prof_hit.is_some() {
                    // Собственное сообщение с лексикой не уходит (фильтр включён).
                    // Системное сообщение о блокировке НЕ пишем: ни отправитель,
                    // ни получатель не видят факт фильтрации и само отфильтрованное
                    // слово (фильтр ложно срабатывает часто). Текст остаётся в
                    // композере — видно, что сообщение не ушло.
                } else if !app.allow_links && links::contains_link(&text) {
                    // Ссылки без разрешения юзера не уходят в сеть.
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: "сообщение заблокировано: ссылка без разрешения юзера (разрешите отправку ссылок в меню «...»)".into(),
                        mine: false,
                    sent_at: None,
                    sent_unix: None,
                    msg_id: None,
                    });
                    trim_chat(app);
                    app.input.clear();
                } else if let Some(tag) = app.chats[app.active_chat].id.tag() {
                    let msg_id = app.mesh.send_chat(&tag, &text);
                    let who = if app.my_founder {
                        format!("{} — вы с галочкой", app.my_name)
                    } else {
                        app.my_name.clone()
                    };
                    app.chat_mut().push(ChatLine {
                        who,
                        ts: now_hhmm(),
                        system: false,
                        text,
                        mine: true,
                        sent_at: Some(Instant::now()),
                        sent_unix: Some(now_unix()),
                        msg_id: Some(msg_id),
                    });
                    app.input.clear();
                    trim_chat(app);
                }
            }
            iced::Task::none()
        }
        Message::ToggleMic => {
            app.muted = !app.muted;
            app.mesh.mute.store(app.muted, Ordering::Relaxed);
            save_device(
                "mic_mute.txt",
                Some(if app.muted { "1" } else { "0" }),
            );
            if app.muted {
                app.mic_level = 0.0;
            }
            iced::Task::none()
        }
        Message::ToggleProfanity => {
            // Тихо: без системных строк в чате — статус виден в меню «⋯».
            app.allow_profanity = !app.allow_profanity;
            save_device(
                "profanity.txt",
                Some(if app.allow_profanity { "1" } else { "0" }),
            );
            iced::Task::none()
        }
        Message::ToggleLinks => {
            app.allow_links = !app.allow_links;
            save_device("links.txt", Some(if app.allow_links { "1" } else { "0" }));
            iced::Task::none()
        }
        Message::ToggleMenu => {
            app.menu_open = !app.menu_open;
            iced::Task::none()
        }
        Message::ToggleQr => {
            if app.qr_open {
                app.qr_open = false;
                app.qr_data = None;
                app.invite = None;
            } else if let Some(payload) = invite_payload(
                &app.chats[app.active_chat].id,
                app.my_id,
                app.my_addr.as_deref(),
                &app.mesh.cert_hex,
            ) {
                if let Ok(data) = qr_code::Data::new(payload.clone()) {
                    app.invite = Some(payload);
                    app.qr_data = Some(data);
                    app.qr_open = true;
                }
            }
            iced::Task::none()
        }
        Message::CopyInvite => match app.invite.clone() {
            Some(link) => iced::clipboard::write(link),
            None => iced::Task::none(),
        },
        Message::ConnectChanged(s) => {
            app.connect_draft = s;
            iced::Task::none()
        }
        Message::ConnectInvite => {
            let draft = app.connect_draft.trim().to_string();
            if draft.is_empty() {
                iced::Task::none()
            } else {
                let mesh = app.mesh.clone();
                iced::Task::perform(
                    async move {
                        match parse_invite(&draft) {
                            Ok(inv) => {
                                connect_manual(mesh, inv).await.map_err(|e| format!("{e:#}"))
                            }
                            Err(e) => Err(format!("{e:#}")),
                        }
                    },
                    Message::ConnectDone,
                )
            }
        }
        Message::ConnectDone(res) => {
            match res {
                Ok(InviteKind::Peer(pid)) => {
                    app.connect_draft.clear();
                    let idx = app.ensure_chat(ChatId::System);
                    app.chats[idx].lines.push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: format!(
                            "Подключено к {} — пир появится в списке участников",
                            short_id(pid)
                        ),
                        mine: false,
                        sent_at: None,
                        sent_unix: None,
                        msg_id: None,
                    });
                }
                Ok(InviteKind::Group(code)) => {
                    app.connect_draft.clear();
                    app.open_chat(ChatId::Group(code));
                    app.screen = Screen::Chat;
                    app.qr_open = false;
                    app.qr_data = None;
                    app.invite = None;
                }
                Err(e) => {
                    let idx = app.ensure_chat(ChatId::System);
                    app.chats[idx].lines.push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: format!("подключение не вышло: {e}"),
                        mine: false,
                        sent_at: None,
                        sent_unix: None,
                        msg_id: None,
                    });
                }
            }
            app.new_chat_open = false;
            trim_chat(app);
            iced::Task::none()
        }
        Message::MyAddrChanged(s) => {
            app.my_addr_draft = s;
            iced::Task::none()
        }
        Message::MyAddrSave => {
            let a = app.my_addr_draft.trim().to_string();
            app.my_addr = if a.is_empty() { None } else { Some(a.clone()) };
            save_device("myaddr.txt", Some(&a));
            iced::Task::none()
        }
        Message::DeleteLine(idx) => {
            // Своё сообщение молча удаляем у себя и шлём Delete всем пирам.
            if let Some(line) = app.chats[app.active_chat].lines.get(idx) {
                if line.mine {
                    if let Some(id) = line.msg_id {
                        if let Some(tag) = app.chats[app.active_chat].id.tag() {
                            app.mesh.send_delete(&tag, id);
                        }
                    }
                    app.chats[app.active_chat].lines.remove(idx);
                }
            }
            iced::Task::none()
        }
        Message::VouchPeer(peer_id) => {
            let name = app
                .peers
                .get(&peer_id)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| short_id(peer_id));
            if app.mesh.send_vouch(peer_id) {
                let idx = app.ensure_chat(ChatId::System);
                app.chats[idx].lines.push(ChatLine {
                    who: "система".into(),
                    ts: now_hhmm(),
                    system: true,
                    text: format!("{name} — поручительство выдано"),
                    mine: false,
                    sent_at: None,
                    sent_unix: None,
                    msg_id: None,
                });
                trim_chat_at(app, idx);
            } else {
                let idx = app.ensure_chat(ChatId::System);
                app.chats[idx].lines.push(ChatLine {
                    who: "система".into(),
                    ts: now_hhmm(),
                    system: true,
                    text: format!("пир офлайн — vouche не выдан ({name})"),
                    mine: false,
                    sent_at: None,
                    sent_unix: None,
                    msg_id: None,
                });
                trim_chat_at(app, idx);
            }
            iced::Task::none()
        }
        Message::OpenChat(idx) => {
            if idx < app.chats.len() {
                app.active_chat = idx;
                app.chats[idx].unread = 0;
                app.screen = Screen::Chat;
                app.menu_open = false;
                app.drawer_open = false;
                app.qr_open = false;
                app.qr_data = None;
                app.invite = None;
            }
            iced::Task::none()
        }
        Message::OpenDm(peer_id) => {
            app.open_chat(ChatId::Dm(peer_id));
            app.screen = Screen::Chat;
            app.drawer_open = false;
            app.qr_open = false;
            app.qr_data = None;
            app.invite = None;
            iced::Task::none()
        }
        Message::CallPeer(peer_id) => {
            start_outgoing_call(app, peer_id, false);
            iced::Task::none()
        }
        Message::CallPeerVideo(peer_id) => {
            start_outgoing_call(app, peer_id, true);
            iced::Task::none()
        }
        Message::ToggleVideo => {
            if app.call.is_some() {
                let on = !app.video_on;
                app.set_video_local(on);
            }
            iced::Task::none()
        }
        Message::AnswerCall => {
            if let Some(peer) = app.incoming {
                app.ring_since = None;
                *app.mesh.incoming.lock().unwrap() = None; // рингтон утихнет
                *app.mesh.call.lock().unwrap() = Some(peer);
                if app.mesh.send_ring_ack(peer) {
                    app.incoming = None;
                    app.call = Some(peer);
                    app.call_started = Some(Instant::now());
                    // Во время звонка микрофон сам включается (без персиста).
                    app.muted_before_call = Some(app.muted);
                    app.muted = false;
                    app.mesh.mute.store(false, Ordering::Relaxed);
                    if app.incoming_video {
                        app.set_video_local(true);
                    }
                    // Остаёмся на полноэкранном экране звонка.
                    app.screen = Screen::Calls;
                    app.bottom_tab = 1;
                    app.drawer_open = false;
                    app.qr_open = false;
                    app.qr_data = None;
                    app.invite = None;
                } else {
                    app.finish_call("missed");
                    app.toast("звонок не состоялся — пир оффлайн");
                }
            }
            iced::Task::none()
        }
        Message::DeclineCall => {
            if let Some(peer) = app.incoming {
                app.mesh.send_ring_end(peer);
                app.finish_call("declined");
            }
            iced::Task::none()
        }
        Message::CancelCall => {
            if let Some(peer) = app.calling {
                app.mesh.send_ring_end(peer);
                app.finish_call("cancelled");
            }
            iced::Task::none()
        }
        Message::EndCall => {
            if let Some(peer) = app.call {
                app.mesh.send_ring_end(peer);
                app.finish_call("answered");
                app.toast("звонок завершён");
            }
            iced::Task::none()
        }
        Message::DeleteChat => {
            // Личка/группа удаляется локально; «Система» не удаляется.
            if let Some(key) = app.chats.get(app.active_chat).and_then(|c| c.id.key()) {
                app.chats.remove(app.active_chat);
                if app.active_chat >= app.chats.len() {
                    app.active_chat = app.chats.len() - 1; // System всегда на 0
                }
                app.chat_names.remove(&key);
                save_chat_names(&app.chat_names);
                app.menu_open = false;
            }
            iced::Task::none()
        }
        Message::CreateGroup => {
            // Новая группа: код = короткий hex id, его передаём участникам.
            let code = short_id(PeerId::random());
            app.group_code = code.clone();
            app.open_chat(ChatId::Group(code));
            app.screen = Screen::Chat;
            app.new_chat_open = false;
            app.qr_open = false;
            app.qr_data = None;
            app.invite = None;
            iced::Task::none()
        }
        Message::GroupCodeChanged(s) => {
            app.group_code = s;
            iced::Task::none()
        }
        Message::JoinGroup => {
            let code = app.group_code.trim().to_string();
            let ok = !code.is_empty()
                && code.len() <= 64
                && !code.chars().any(|c| c.is_whitespace() || c.is_control());
            if ok {
                app.open_chat(ChatId::Group(code));
                app.screen = Screen::Chat;
                app.new_chat_open = false;
                app.qr_open = false;
                app.qr_data = None;
                app.invite = None;
            } else {
                app.toast("код чата: 1–64 символа, без пробелов и переводов строк");
            }
            iced::Task::none()
        }
        Message::CreateFounderKey => {
            match create_creator_key() {
                Ok(key) => {
                    app.mesh.creator = Some(Arc::new(key));
                    app.my_founder = true;
                    app.mesh.resend_hellos();
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: "ключ основателя создан — при подключении вас пометят галочкой".into(),
                        mine: false,
                    sent_at: None,
                    sent_unix: None,
                    msg_id: None,
                    });
                    trim_chat(app);
                }
                Err(e) => {
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: format!("не удалось создать ключ основателя: {e}"),
                        mine: false,
                    sent_at: None,
                    sent_unix: None,
                    msg_id: None,
                    });
                    trim_chat(app);
                }
            }
            iced::Task::none()
        }
        Message::SwitchScreen(screen) => {
            app.screen = screen;
            app.drawer_open = false;
            iced::Task::none()
        }
        Message::WindowResized(size) => {
            if app.win_size != size {
                app.win_size = size;
                // Drawer живёт только в Compact/Medium; при переходе
                // в Expanded/Wide закрываем его.
                if matches!(
                    ui::theme::breakpoint_for(size.width),
                    ui::theme::Breakpoint::Expanded | ui::theme::Breakpoint::Wide
                ) {
                    app.drawer_open = false;
                }
            }
            iced::Task::none()
        }
        Message::InsetsChanged(insets) => {
            if app.insets != insets {
                app.insets = insets;
            }
            iced::Task::none()
        }
        Message::ToggleDrawer => {
            app.drawer_open = !app.drawer_open;
            iced::Task::none()
        }
        Message::ToggleNewChat => {
            app.new_chat_open = !app.new_chat_open;
            iced::Task::none()
        }
        Message::CloseDrawer => {
            app.drawer_open = false;
            iced::Task::none()
        }
        Message::Back => {
            if app.in_call() {
                // В полноэкранном звонке «Назад» не открывает drawer/меню.
                return iced::Task::none();
            }
            // Сначала закрываем верхний слой: QR → меню → переименование →
            // новый чат → drawer. Затем экран настроек → чаты. В компактной
            // оболочке «Назад» из чата открывает список чатов (drawer).
            // В корне — сворачиваем приложение (moveTaskToBack на Android).
            if app.qr_open {
                app.qr_open = false;
            } else if app.menu_open {
                app.menu_open = false;
            } else if app.rename_open {
                app.rename_open = false;
            } else if app.new_chat_open {
                app.new_chat_open = false;
            } else if app.drawer_open {
                app.drawer_open = false;
            } else if app.screen == Screen::Settings {
                app.screen = Screen::Chat;
            } else if matches!(
                ui::theme::breakpoint_for(app.win_size.width),
                ui::theme::Breakpoint::Compact | ui::theme::Breakpoint::Medium
            ) {
                app.drawer_open = true;
            } else {
                move_task_to_back();
            }
            iced::Task::none()
        }
        Message::ScaleUp => {
            app.ui_scale = (app.ui_scale + 0.05).clamp(0.75, 2.0);
            save_device("ui_scale.txt", Some(&format!("{:.2}", app.ui_scale)));
            iced::Task::none()
        }
        Message::ScaleDown => {
            app.ui_scale = (app.ui_scale - 0.05).clamp(0.75, 2.0);
            save_device("ui_scale.txt", Some(&format!("{:.2}", app.ui_scale)));
            iced::Task::none()
        }
        Message::ScaleReset => {
            app.ui_scale = 1.0;
            save_device("ui_scale.txt", Some("1.00"));
            iced::Task::none()
        }
        Message::ScaleSet(v) => {
            app.ui_scale = v.clamp(0.75, 2.0);
            save_device("ui_scale.txt", Some(&format!("{:.2}", app.ui_scale)));
            iced::Task::none()
        }
        Message::MicDevice(name) => {
            if app.mesh.audio.mic_device.lock().unwrap().as_deref() != Some(name.as_str()) {
                match app.mesh.audio.set_mic_device(Some(name.clone())) {
                    Ok(effective) => {
                        app.mic_selected = effective.unwrap_or_default();
                    }
                    Err(e) => {
                        tracing::warn!("смена микрофона: {e}");
                        app.chat_mut().push(ChatLine {
                            who: "система".into(),
                            ts: now_hhmm(),
                            system: true,
                            text: format!("микрофон не переключился: {e}"),
                            mine: false,
                        sent_at: None,
                        sent_unix: None,
                        msg_id: None,
                        });
                        trim_chat(app);
                    }
                }
            }
            iced::Task::none()
        }
        Message::SpkDevice(name) => {
            if app.mesh.audio.spk_device.lock().unwrap().as_deref() != Some(name.as_str()) {
                match app.mesh.audio.set_spk_device(Some(name.clone())) {
                    Ok(effective) => {
                        app.spk_selected = effective.unwrap_or_default();
                    }
                    Err(e) => {
                        tracing::warn!("смена динамиков: {e}");
                        app.chat_mut().push(ChatLine {
                            who: "система".into(),
                            ts: now_hhmm(),
                            system: true,
                            text: format!("динамики не переключились: {e}"),
                            mine: false,
                        sent_at: None,
                        sent_unix: None,
                        msg_id: None,
                        });
                        trim_chat(app);
                    }
                }
            }
            iced::Task::none()
        }
        Message::NameChanged(s) => {
            app.name_draft = s;
            iced::Task::none()
        }
        Message::SaveName => {
            let name = app.name_draft.trim().to_string();
            if name.is_empty() {
                app.chat_mut().push(ChatLine {
                    who: "система".into(),
                    ts: now_hhmm(),
                    system: true,
                    text: "имя не может быть пустым".into(),
                    mine: false,
                sent_at: None,
                sent_unix: None,
                msg_id: None,
                });
                trim_chat(app);
            } else if let Some(reason) = name_blocked(&name) {
                // Своё имя проходит тот же фильтр, что и чужие: с таким именем
                // другие клиенты всё равно отключатся при подключении.
                app.chat_mut().push(ChatLine {
                    who: "система".into(),
                    ts: now_hhmm(),
                    system: true,
                    text: format!("нельзя поставить такое имя: {reason}"),
                    mine: false,
                sent_at: None,
                sent_unix: None,
                msg_id: None,
                });
                trim_chat(app);
            } else {
                save_device("name.txt", Some(&name));
                *app.mesh.my_name.lock().unwrap() = name.clone();
                app.my_name = name.clone();
                // Разослать свежий hello всем текущим соединениям — новое имя
                // увидят все, кто сейчас онлайн (не только новые подключения).
                app.mesh.resend_hellos();
                app.chat_mut().push(ChatLine {
                    who: "система".into(),
                    ts: now_hhmm(),
                    system: true,
                    text: format!("имя сохранено: @{name} (разослано всем онлайн)"),
                    mine: false,
                sent_at: None,
                sent_unix: None,
                msg_id: None,
                });
                trim_chat(app);
            }
            iced::Task::none()
        }
        Message::FirstChanged(s) => {
            app.first_draft = s;
            iced::Task::none()
        }
        Message::LastChanged(s) => {
            app.last_draft = s;
            iced::Task::none()
        }
        Message::PhoneChanged(s) => {
            app.phone_draft = s;
            iced::Task::none()
        }
        Message::SaveProfile => {
            let profile = Profile {
                first: app.first_draft.trim().to_string(),
                last: app.last_draft.trim().to_string(),
                phone: app.phone_draft.trim().to_string(),
            };
            save_device("first.txt", Some(&profile.first));
            save_device("last.txt", Some(&profile.last));
            save_device("phone.txt", Some(&profile.phone));
            *app.mesh.profile.lock().unwrap() = Some(profile.clone());
            // Свежий hello всем онлайн — профиль видят все, кто на связи.
            app.mesh.resend_hellos();
            let full = format!("{} {}", profile.first, profile.last)
                .trim()
                .to_string();
            app.chat_mut().push(ChatLine {
                who: "система".into(),
                ts: now_hhmm(),
                system: true,
                text: format!(
                    "профиль сохранён{} (разослан всем онлайн)",
                    if full.is_empty() {
                        String::new()
                    } else {
                        format!(": {full}")
                    }
                ),
                mine: false,
                sent_at: None,
                sent_unix: None,
                msg_id: None,
            });
            trim_chat(app);
            iced::Task::none()
        }
        Message::OpenRename => {
            app.rename_draft = app.chat_title(&app.chats[app.active_chat].id);
            app.rename_open = true;
            app.menu_open = false;
            iced::Task::none()
        }
        Message::RenameChanged(s) => {
            app.rename_draft = s;
            iced::Task::none()
        }
        Message::SaveRename => {
            // Имя чата живёт локально (в сеть не уходит) — фильтр не нужен.
            if let Some(key) = app.chats[app.active_chat].id.key() {
                let name = app.rename_draft.trim().to_string();
                if name.is_empty() {
                    app.chat_names.remove(&key);
                } else {
                    app.chat_names.insert(key, name);
                }
                save_chat_names(&app.chat_names);
            }
            app.rename_open = false;
            iced::Task::none()
        }
        Message::CancelRename => {
            app.rename_open = false;
            iced::Task::none()
        }
        Message::SearchChanged(s) => {
            app.search_query = s;
            iced::Task::none()
        }
        Message::DhtBootChanged(s) => {
            app.dht_boot_draft = s;
            iced::Task::none()
        }
        Message::ToggleDht => {
            // Односторонее за сессию: выключить DHT обратно нельзя — только
            // рестарт приложения (иначе нельзя гарантировать остановку узла).
            if app.dht_on {
                return iced::Task::none();
            }
            let boot = app.dht_boot_draft.trim().to_string();
            let cli: Vec<String> = if boot.is_empty() { vec![] } else { vec![boot] };
            match load_bootstraps(&cli) {
                Ok(bootstraps) => {
                    save_device("dht_on.txt", Some("1"));
                    app.dht_on = true;
                    app.mesh.spawn_dht(bootstraps, vec![]);
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: "DHT включён — ищем пиров в интернете".into(),
                        mine: false,
                        sent_at: None,
                        sent_unix: None,
                        msg_id: None,
                    });
                    trim_chat(app);
                }
                Err(e) => {
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: format!("DHT не включён: {e:#}"),
                        mine: false,
                        sent_at: None,
                        sent_unix: None,
                        msg_id: None,
                    });
                    trim_chat(app);
                }
            }
            iced::Task::none()
        }
        Message::RecoverPassChanged(s) => {
            app.recover_pass = s;
            iced::Task::none()
        }
        Message::RecoverCodeChanged(s) => {
            app.recover_code = s;
            iced::Task::none()
        }
        Message::ExportRecovery => {
            let result = identity_files().and_then(|files| {
                let refs: Vec<(&str, &[u8])> = files
                    .iter()
                    .map(|(n, d)| (n.as_str(), d.as_slice()))
                    .collect();
                recovery::encrypt(&app.recover_pass, &refs)
            });
            match result {
                Ok(code) => {
                    app.recover_code = code;
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: "recovery-код готов — сохрани его вместе с козырьком в надёжном месте".into(),
                        mine: false,
                    sent_at: None,
                    sent_unix: None,
                    msg_id: None,
                    });
                    trim_chat(app);
                }
                Err(e) => {
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: format!("экспорт не удался: {e}"),
                        mine: false,
                    sent_at: None,
                    sent_unix: None,
                    msg_id: None,
                    });
                    trim_chat(app);
                }
            }
            iced::Task::none()
        }
        Message::ImportRecovery => {
            match recovery::decrypt_with(&app.recover_code, &app.recover_pass) {
                Ok(files) => match write_identity_files(&files) {
                    Ok(()) => {
                        app.chat_mut().push(ChatLine {
                            who: "система".into(),
                            ts: now_hhmm(),
                            system: true,
                            text: "идентичность восстановлена — Перезапусти приложение, чтобы она применилась".into(),
                            mine: false,
                        sent_at: None,
                        sent_unix: None,
                        msg_id: None,
                        });
                        trim_chat(app);
                    }
                    Err(e) => {
                        app.chat_mut().push(ChatLine {
                            who: "система".into(),
                            ts: now_hhmm(),
                            system: true,
                            text: format!("запись файлов не удалась: {e}"),
                            mine: false,
                        sent_at: None,
                        sent_unix: None,
                        msg_id: None,
                        });
                        trim_chat(app);
                    }
                },
                Err(e) => {
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: format!("импорт не удался: {e}"),
                        mine: false,
                    sent_at: None,
                    sent_unix: None,
                    msg_id: None,
                    });
                    trim_chat(app);
                }
            }
            iced::Task::none()
        }
        Message::CopyName => {
            iced::clipboard::write(format!("@{}", app.my_name))
        }
        Message::CopyPeerId => {
            iced::clipboard::write(app.my_id.to_hex())
        }
        Message::Tick => {
            let now = Instant::now();
            for ps in app.peers.values_mut() {
                if ps
                    .last_spoke
                    .map(|t| now.duration_since(t) > Duration::from_millis(700))
                    .unwrap_or(false)
                {
                    ps.last_spoke = None;
                }
            }
            app.mic_level *= 0.6;
            // Тосты тухнут через 5с.
            app.toasts.retain(|(_, t)| now.duration_since(*t) < Duration::from_secs(5));
            // Входящий звонок авто-отменяется через 30с.
            let ring_expired = app
                .ring_since
                .is_some_and(|t| now.duration_since(t) > Duration::from_secs(30));
            if ring_expired {
                if let Some(from) = app.incoming {
                    app.mesh.send_ring_end(from);
                    app.finish_call("missed");
                    app.toast("звонок пропущен");
                }
                // Исходящий звонок без ответа — тоже 30с.
                if let Some(peer) = app.calling {
                    app.mesh.send_ring_end(peer);
                    app.finish_call("no_answer");
                    app.toast("нет ответа — звонок отменён");
                }
            }
            iced::Task::none()
        }
        Message::MeshEvent(ev) => {
            match ev {
                MeshEvent::Chat { from, chat, text, id } => {
                    // В какой чат легло сообщение: личка мне, lobby или группа.
                    let chat_idx = match &chat {
                        ChatTag::Personal(p) if *p == app.my_id => {
                            app.ensure_chat(ChatId::Dm(from))
                        }
                        // Старая массовая «Общая» — молча дропаем.
                        ChatTag::Group(g) if g == LOBBY_GROUP => return iced::Task::none(),
                        ChatTag::Group(g) => {
                            match app
                                .chats
                                .iter()
                                .position(|c| c.id == ChatId::Group(g.clone()))
                            {
                                Some(i) => i,
                                None => return iced::Task::none(), // чужая группа — молча дропаем
                            }
                        }
                        // Личка кому-то третьему — не наше дело.
                        ChatTag::Personal(_) => return iced::Task::none(),
                    };
                    // Входящие сообщения — через тот же контент-фильтр.
                    if let Some(hit) = illicit::check(&text) {
                        match hit.category {
                            // Откровенный контент — прячем сообщение, пир остаётся.
                            illicit::IllicitCategory::Explicit => {
                                app.chats[chat_idx].lines.push(ChatLine {
                                    who: "система".into(),
                                    ts: now_hhmm(),
                                    system: true,
                                    text: format!(
                                        "сообщение скрыто: откровенный контент (совпадение: «{}»)",
                                        hit.token
                                    ),
                                    mine: false,
                                sent_at: None,
                                sent_unix: None,
                                msg_id: None,
                                });
                            }
                            // Эксплуатация / товары — жёсткий бан: разрываем соединение.
                            _ => {
                                let name = app
                                    .peers
                                    .get(&from)
                                    .map(|p| p.name.clone())
                                    .unwrap_or_else(|| short_id(from));
                                ban_peer(
                                    app,
                                    from,
                                    &name,
                                    &format!(
                                        "{} (совпадение: «{}»)",
                                        illicit_category_name(hit.category),
                                        hit.token
                                    ),
                                    chat_idx,
                                );
                            }
                        }
                        trim_chat_at(app, chat_idx);
                        return iced::Task::none();
                    }
                    // Мат/оскорбления во входящих — молча прячем (пир остаётся).
                    // Системное сообщение НЕ пишем: получатель не видит, что
                    // сообщение отфильтровано, и отфильтрованное слово не
                    // раскрывается.
                    if !app.allow_profanity && profanity::check(&text).is_some() {
                        return iced::Task::none();
                    }
                    let founder = app.peers.get(&from).map(|p| p.is_founder).unwrap_or(false);
                    let who = app
                        .peers
                        .get(&from)
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| short_id(from));
                    let who = if founder { format!("{who} (основатель)") } else { who };
                    if app.active_chat != chat_idx {
                        app.chats[chat_idx].unread += 1;
                    }
                    // Уведомление: тост всегда, бип — только если чат не перед глазами
                    // (в открытом чате юзер и так видит сообщение, лишний звук раздражает).
                    if app.screen != Screen::Chat || app.active_chat != chat_idx {
                        notify_beep(&app.mesh.out_tx);
                    }
                    let short_from = app.peer_name(from);
                    app.toast(format!("{} — новое сообщение", short_from));
                    app.chats[chat_idx].lines.push(ChatLine {
                        who,
                        ts: now_hhmm(),
                        system: false,
                        text,
                        mine: false,
                        sent_at: None,
                        sent_unix: None,
                        msg_id: Some(id),
                    });
                    trim_chat_at(app, chat_idx);
                }
                MeshEvent::Deleted { from, chat, id } => {
                    // Пир удалил своё сообщение — выкинуть нашу копию по id.
                    let chat_idx = match &chat {
                        ChatTag::Personal(p) if *p == app.my_id => {
                            Some(app.ensure_chat(ChatId::Dm(from)))
                        }
                        // Старая массовая «Общая» — дропаем.
                        ChatTag::Group(g) if g == LOBBY_GROUP => None,
                        ChatTag::Group(g) => app
                            .chats
                            .iter()
                            .position(|c| c.id == ChatId::Group(g.clone())),
                        // Личка кому-то третьему — не наше дело.
                        ChatTag::Personal(_) => None,
                    };
                    if let Some(idx) = chat_idx {
                        app.chats[idx]
                            .lines
                            .retain(|l| l.msg_id != Some(id));
                    }
                }
                MeshEvent::PeerJoined {
                    peer_id,
                    name,
                    profile,
                } => {
                    // Программный бан: имперсонация госоргана или запрещённый
                    // контент в имени — разрываем соединение, пира не показываем.
                    if let Some(reason) = name_blocked(&name) {
                        let idx = app.ensure_chat(ChatId::System);
                        ban_peer(app, peer_id, &name, &reason, idx);
                        return iced::Task::none();
                    }
                    app.peers.insert(
                        peer_id,
                        PeerState {
                            name,
                            last_spoke: None,
                            is_founder: false,
                            profile,
                        },
                    );
                }
                MeshEvent::PeerRenamed {
                    peer_id,
                    name,
                    profile,
                } => {
                    // Смена имени проходит тот же фильтр, что и при join:
                    // запрещённое имя (имперсонация, мат) — разрываем соединение.
                    if let Some(reason) = name_blocked(&name) {
                        let idx = app.ensure_chat(ChatId::System);
                        ban_peer(app, peer_id, &name, &reason, idx);
                        return iced::Task::none();
                    }
                    // Идемпотентный hello: если PeerJoined потерялся (GUI ещё
                    // не подписан на события в момент приёма), повторный hello
                    // добавляет пира.
                    if !app.peers.contains_key(&peer_id) {
                        app.peers.insert(
                            peer_id,
                            PeerState {
                                name,
                                last_spoke: None,
                                is_founder: false,
                                profile,
                            },
                        );
                        return iced::Task::none();
                    }
                    if let Some(ps) = app.peers.get_mut(&peer_id) {
                        if profile.is_some() {
                            ps.profile = profile;
                        }
                        if ps.name != name {
                            let old = std::mem::replace(&mut ps.name, name.clone());
                            let idx = app.ensure_chat(ChatId::System);
                            if let Some(c) = app.chats.get_mut(idx) {
                                c.lines.push(ChatLine {
                                    who: "система".into(),
                                    ts: now_hhmm(),
                                    system: true,
                                    text: format!("@{old} сменил имя на @{name}"),
                                    mine: false,
                                    sent_at: None,
                                    sent_unix: None,
                                    msg_id: None,
                                });
                            }
                            trim_chat_at(app, idx);
                        }
                    }
                }
                MeshEvent::FounderVouch { peer_id } => {
                    if let Some(ps) = app.peers.get_mut(&peer_id) {
                        ps.is_founder = true;
                    }
                }
                MeshEvent::PeerLeft { peer_id } => {
                    app.peers.remove(&peer_id);
                }
                MeshEvent::Voice { from } => {
                    if let Some(ps) = app.peers.get_mut(&from) {
                        ps.last_spoke = Some(Instant::now());
                    }
                }
                MeshEvent::Ring { from } => {
                    handle_incoming_ring(app, from, false);
                }
                MeshEvent::RingVideo { from } => {
                    handle_incoming_ring(app, from, true);
                }
                MeshEvent::RingAck { from } => {
                    // Ответ на наш звонок — соединяемся.
                    if app.calling == Some(from) {
                        app.calling = None;
                        app.ring_since = None;
                        *app.mesh.call.lock().unwrap() = Some(from);
                        app.call = Some(from);
                        app.call_started = Some(Instant::now());
                        // Во время звонка микрофон сам включается (без персиста).
                        app.muted_before_call = Some(app.muted);
                        app.muted = false;
                        app.mesh.mute.store(false, Ordering::Relaxed);
                        if app.call_video_request {
                            app.set_video_local(true);
                        }
                        // Остаёмся на полноэкранном экране звонка.
                        app.screen = Screen::Calls;
                        app.bottom_tab = 1;
                        app.qr_open = false;
                        app.qr_data = None;
                        app.invite = None;
                    } else {
                        // Устаревший ack (звонок отменён/занят) — чистим mesh.
                        let mut call = app.mesh.call.lock().unwrap();
                        if *call == Some(from) {
                            *call = None;
                        }
                    }
                }
                MeshEvent::RingEnd { from } => {
                    // Отклонён/завершён/пир ушёл — если это был наш звонок.
                    if app.incoming == Some(from) {
                        // Входящий не успели принять — пропущенный.
                        app.finish_call("missed");
                        let name = app.peer_name(from);
                        app.toast(format!("пропущенный звонок от {}", name));
                    } else if app.calling == Some(from) {
                        // Пир отклонил/сбросил до ответа.
                        app.finish_call("declined");
                    } else if app.call == Some(from) {
                        app.finish_call("answered");
                        let name = app.peer_name(from);
                        app.toast(format!("звонок с {} завершён", name));
                    }
                }
                MeshEvent::VideoFrame { from, seq, bytes } => {
                    if app.call == Some(from) {
                        app.remote_video_on = true;
                        // Декод в RGBA сразу: Rgba-хендл рисуется синхронно
                        // (util::video_handle), без пропуска кадра → без мерцания.
                        if let Some(handle) = video_handle(&bytes) {
                            app.remote_video = Some((seq, handle));
                        }
                    }
                }
                MeshEvent::LocalVideo { seq, bytes } => {
                    if app.call.is_some() && app.video_on {
                        if let Some(handle) = video_handle(&bytes) {
                            app.local_video = Some((seq, handle));
                        }
                    }
                }
                MeshEvent::VideoState { from, on } => {
                    if app.call == Some(from) {
                        app.remote_video_on = on;
                        if !on {
                            app.remote_video = None;
                        }
                    }
                }
                MeshEvent::MicLevel(level) => {
                    if !app.muted {
                        app.mic_level = level;
                    }
                }
            }
            iced::Task::none()
        }
    }
}
