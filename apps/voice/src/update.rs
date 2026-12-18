//! Обработка сообщений (update): действия пользователя и события mesh.

use crate::*;
use iced::widget::qr_code;
use mc_protocol::{ChatTag, Profile};
use std::sync::atomic::Ordering;
use std::time::Instant;
use mc_protocol::{illicit, links, profanity};

pub(crate) fn update(app: &mut App, msg: Message) -> iced::Task<Message> {
    // Персист: чаты пишем на диск только при изменениях, переписки.
    // FocusedField не считается изменением чатов — это трекинг поля ввода в Settings.
    let dirty = matches!(
        &msg,
        Message::Send
            | Message::DeleteLine(_)
            | Message::DeleteChat
            | Message::MeshEvent(MeshEvent::Chat { .. })
            | Message::MeshEvent(MeshEvent::Deleted { .. })
            | Message::MeshEvent(MeshEvent::Acked { .. })
            | Message::MeshEvent(MeshEvent::ReadReceipt { .. })
            | Message::MeshEvent(MeshEvent::SyncHistory { .. })
            | Message::MeshEvent(MeshEvent::SyncPushed { .. })
            // Отправка по кнопке «готово» на Android-клавиатуре.
            | Message::ImeEvent(crate::ime_bridge::ImeEvent::EditorAction(2 | 6 | 7))
    );
    let prev_screen = app.screen;
    let task = update_inner(app, msg);
    // Смена экрана → поля перестроены, старый фокус протух: сброс.
    // Новый фокус FocusTracker опубликует при следующем тапе.
    if app.screen != prev_screen {
        app.focused_field = FocusedFieldKind::None;
    }
    if dirty {
        // Не пишем диск в UI-потоке (фриз скролла на SyncHistory/Ack):
        // помечаем, Tick сбрасывает chats.json в фоне (Task).
        app.persist_dirty = true;
    }
    task
}

/// Цель IME: в какую строку пишутся коммиты/бэкспейсы Android JNI-моста.
/// FocusTracker при тапе публикует Message::FocusedField(kind); без фокуса
/// (None) и в композере — приложение (app.input).
fn ime_target_mut(app: &mut App) -> &mut String {
    match app.focused_field {
        FocusedFieldKind::None | FocusedFieldKind::Composer => &mut app.input,
        FocusedFieldKind::Name => &mut app.name_draft,
        FocusedFieldKind::First => &mut app.first_draft,
        FocusedFieldKind::Last => &mut app.last_draft,
        FocusedFieldKind::Phone => &mut app.phone_draft,
        FocusedFieldKind::Email => &mut app.email_draft,
        FocusedFieldKind::GroupCode => &mut app.group_code,
        FocusedFieldKind::ConnectDraft => &mut app.connect_draft,
        FocusedFieldKind::MyAddr => &mut app.my_addr_draft,
        FocusedFieldKind::RecoverPass => &mut app.recover_pass,
        FocusedFieldKind::RecoverCode => &mut app.recover_code,
        FocusedFieldKind::DhtBoot => &mut app.dht_boot_draft,
        FocusedFieldKind::Search => &mut app.search_query,
        FocusedFieldKind::FounderSecret => &mut app.founder_secret_draft,
        FocusedFieldKind::VerifyTarget => &mut app.verify_target_draft,
        FocusedFieldKind::Rename => &mut app.rename_draft,
        FocusedFieldKind::AccountName => &mut app.account_name_draft,
        FocusedFieldKind::AccountPass => &mut app.account_pass_draft,
        FocusedFieldKind::AccountNickname => &mut app.account_nickname_draft,
        FocusedFieldKind::VerifyAccountName => &mut app.verify_account_draft,
        FocusedFieldKind::OnboardInvite => &mut app.onboard_invite_draft,
        FocusedFieldKind::OnboardReqName => &mut app.onboard_req_name,
        FocusedFieldKind::OnboardReqSurname => &mut app.onboard_req_surname,
        FocusedFieldKind::OnboardReqPhone => &mut app.onboard_req_phone,
        FocusedFieldKind::OnboardReqEmail => &mut app.onboard_req_email,
    }
}

/// Отправить конверт на relay; канал полон — тост + false (relay выключен —
/// false без тоста: вызывающий сам проверил relay_tx.is_none()).
fn send_relay_ctl(app: &mut App, ctl: mc_relay::RelayCtl) -> bool {
    match &app.mesh.relay_tx {
        Some(tx) => {
            if tx.try_send(ctl).is_ok() {
                true
            } else {
                app.toast("ретранслятор перегружен — повторите");
                false
            }
        }
        None => false,
    }
}

/// Запушить шифртекст записи в E2EE-историю (SyncPush). Без ключа аккаунта —
/// молча пропускаем (история пишется только когда ты в аккаунте). Слишком
/// длинный конверт (> MAX_FRAME_LEN) тоже пропускаем — relay бы дропнул.
fn push_sync_ct(app: &App, entry: &SyncEntry) {
    let Some(key) = app.account_key else {
        return;
    };
    let ct = encrypt_entry(&key, entry);
    if ct.len() > mc_protocol::MAX_FRAME_LEN {
        return;
    }
    if let Some(tx) = &app.mesh.relay_tx {
        let _ = tx.try_send(mc_relay::RelayCtl::SyncPush { items: vec![ct] });
    }
}

/// Слить одну запись истории в чат (дедуп по msg_id внутри чата).
/// Системный чат не сливается (у него нет ключа — в историю не пушится).
fn merge_sync_entry(app: &mut App, entry: &SyncEntry) {
    let Some(mut chat_id) = ChatId::from_key(&entry.chat_key) else {
        return;
    };
    // Адресована ли запись мне: исходный ключ лички указывает на мой peer —
    // отправитель ключил личку «со мной», значит я получатель (store-and-
    // forward / fan-out входящего). Ловим ДО переназначения: после него
    // chat_id — уже чат с отправителем. Нужно для ack-подтверждения доставки.
    let addressed_to_me = matches!(chat_id, ChatId::Dm(p) if p == app.my_id);
    // Ключ чата device-local: другое устройство аккаунта ключит личку с собой.
    // Если ключ указывает на наш собственный peer — переназначаем в чат с
    // отправителем (иначе born self-чат); отправитель не известен (старый
    // блоб без `from`) — дропаем запись.
    if let ChatId::Dm(peer) = chat_id {
        if peer == app.my_id {
            match PeerId::from_hex(&entry.from) {
                Some(from) if from != app.my_id => {
                    chat_id = ChatId::Dm(from);
                }
                _ => return,
            }
        }
    }
    // Своё vs чужое: entry.mine — флаг отправителя (он пушит true для своих).
    // На получателях это входящее (false), но если from == наш peer — наше.
    let from_self = PeerId::from_hex(&entry.from).map(|p| p == app.my_id).unwrap_or(false);
    let mine = from_self;
    let idx = app.ensure_chat(chat_id);
    if let Some(id) = entry.msg_id {
        if app.chats[idx].lines.iter().any(|l| l.msg_id == Some(id)) {
            return;
        }
    }
    app.chats[idx].lines.push(ChatLine {
        who: entry.who.clone(),
        ts: unix_hhmm(entry.ts),
        system: false,
        text: entry.text.clone(),
        mine,
        sent_at: None,
        sent_unix: if mine { Some(entry.ts) } else { None },
        msg_id: entry.msg_id,
    });
    trim_chat_at(app, idx);
    // Входящее адресованное мне — подтверждаем доставку отправителю (одна
    // галочка у него). После переназначения chat_id — чат с отправителем,
    // entry.from — его peer-id. Свои (mine) и чужие не-мне не ack-аем.
    if !mine && addressed_to_me {
        if let (Some(from), Some(id)) = (PeerId::from_hex(&entry.from), entry.msg_id) {
            app.mesh.send_ack(from, id);
        }
    }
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
        app.qr_open = false;
        app.qr_data = None;
        app.invite = None;
    } else {
        app.toast("пир оффлайн — звонок не состоялся");
    }
}

/// Входящий звонок/видеозвонок: занято — RingEnd, иначе ринг + экран звонка.
fn handle_incoming_ring(app: &mut App, from: PeerId, video: bool) {
    // Дубликат Ring (двойная доставка QUIC+relay): уже звоним этому пиру или
    // в звонке с ним — игнор (иначе повторный тост и второй рингтон).
    if app.incoming == Some(from) || app.call == Some(from) {
        return;
    }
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
        Message::FocusedField(kind) => {
            app.focused_field = kind;
            iced::Task::none()
        }
        Message::BottomTabSelected(tab_index) => {
            // Запоминаем экран до перехода — системная «Назад» из Настроек
            // вернётся сюда.
            if app.screen != Screen::Settings {
                app.prev_screen = app.screen;
            }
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
        Message::CheckMyVerification => {
            if let Some(tx) = &app.mesh.relay_tx {
                if tx.try_send(mc_relay::RelayCtl::CheckMyVerification).is_err() {
                    app.toast("ретранслятор перегружен — повторите");
                }
            } else {
                app.toast("ретранслятор выключен — проверка невозможна");
            }
            iced::Task::none()
        }
        Message::VerifyTargetChanged(s) => {
            app.verify_target_draft = s;
            iced::Task::none()
        }
        Message::VerifyLevelSelected(level) => {
            app.verify_level = level;
            iced::Task::none()
        }
        Message::DoVerifyUser => {
            let target = match PeerId::from_hex(&app.verify_target_draft) {
                Some(id) => id,
                None => {
                    app.toast("неверный формат Peer ID (нужно 64 hex-символа)");
                    return iced::Task::none();
                }
            };
            if let Some(tx) = &app.mesh.relay_tx {
                if tx
                    .try_send(mc_relay::RelayCtl::VerifyUser { target, level: app.verify_level })
                    .is_err()
                {
                    app.toast("ретранслятор перегружен — повторите");
                }
            } else {
                app.toast("ретранслятор выключен — верификация невозможна");
            }
            iced::Task::none()
        }
        // ─── Аккаунт (один аккаунт — все устройства) ───
        Message::AccountNameChanged(s) => {
            app.account_name_draft = s;
            iced::Task::none()
        }
        Message::AccountPassChanged(s) => {
            app.account_pass_draft = s;
            iced::Task::none()
        }
        Message::AccountNicknameChanged(s) => {
            app.account_nickname_draft = s;
            iced::Task::none()
        }
        Message::AccountCreate => {
            let name = app.account_name_draft.trim().to_string();
            let pass = app.account_pass_draft.clone();
            if !valid_name(&name) {
                app.account_status = Some("имя: 3–32 символа, без пробелов".into());
            } else if !valid_pass(&pass) {
                app.account_status = Some("пароль: 6–128 символов".into());
            } else if app.mesh.relay_tx.is_none() {
                app.toast("ретранслятор выключен — аккаунт невозможен");
            } else {
                if send_relay_ctl(
                    app,
                    mc_relay::RelayCtl::CreateAccount { name, pass: pass.clone() },
                ) {
                    app.account_pass_pending = Some(pass);
                }
            }
            iced::Task::none()
        }
        Message::AccountLogin => {
            let name = app.account_name_draft.trim().to_string();
            let pass = app.account_pass_draft.clone();
            if !valid_name(&name) {
                app.account_status = Some("имя: 3–32 символа, без пробелов".into());
            } else if !valid_pass(&pass) {
                app.account_status = Some("пароль: 6–128 символов".into());
            } else if app.mesh.relay_tx.is_none() {
                app.toast("ретранслятор выключен — вход невозможен");
            } else {
                if send_relay_ctl(
                    app,
                    mc_relay::RelayCtl::LoginAccount { name, pass: pass.clone() },
                ) {
                    app.account_pass_pending = Some(pass);
                }
            }
            iced::Task::none()
        }
        Message::AccountLogout => {
            clear_account();
            app.account_name = None;
            app.account_nickname = None;
            app.account_level = 0;
            app.account_salt = [0u8; 16];
            app.account_key = None;
            app.account_pass_pending = None;
            app.account_status = None;
            app.onboard_invite_code = None;
            app.onboard_qr_data = None;
            app.onboard_status = None;
            app.account_nickname_draft.clear();
            app.sync_cursor = 0;
            app.sync_fetching = false;
            app.toast("вы вышли из аккаунта (другие устройства останутся привязаны до перезахода)");
            iced::Task::none()
        }
        Message::AccountNicknameSave => {
            let nick = app.account_nickname_draft.trim().to_string();
            if app.account_name.is_none() {
                app.account_status = Some("вы не в аккаунте".into());
            } else if !valid_nick(&nick) {
                app.account_status = Some("ник: 1–32 символа, без переводов строк".into());
            } else if !send_relay_ctl(app, mc_relay::RelayCtl::SetNickname { nickname: nick }) {
                app.toast("ретранслятор перегружен — повторите");
            }
            iced::Task::none()
        }
        Message::VerifyAccountNameChanged(s) => {
            app.verify_account_draft = s;
            iced::Task::none()
        }
        Message::VerifyAccountLevelSelected(level) => {
            app.verify_account_level = level;
            iced::Task::none()
        }
        Message::VerifyAccountDo => {
            let name = app.verify_account_draft.trim().to_string();
            if !valid_name(&name) {
                app.account_status = Some("имя: 3–32 символа, без пробелов".into());
            } else if !send_relay_ctl(
                app,
                mc_relay::RelayCtl::VerifyAccount { name, level: app.verify_account_level },
            ) {
                app.toast("ретранслятор перегружен — повторите");
            }
            iced::Task::none()
        }
        // ─── онбординг: коды-приглашения и заявки основателю ───
        Message::OnboardInviteChanged(s) => {
            app.onboard_invite_draft = s;
            iced::Task::none()
        }
        Message::IssueInvite => {
            if !send_relay_ctl(app, mc_relay::RelayCtl::IssueInvite) {
                app.toast("ретранслятор перегружен — повторите");
            }
            iced::Task::none()
        }
        Message::RedeemInvite => {
            let code = app.onboard_invite_draft.trim().to_uppercase();
            if code.is_empty() {
                app.onboard_status = Some("введите код-приглашение".into());
            } else if !send_relay_ctl(app, mc_relay::RelayCtl::RedeemInvite { code }) {
                app.toast("ретранслятор перегружен — повторите");
            }
            iced::Task::none()
        }
        Message::OnboardReqNameChanged(s) => {
            app.onboard_req_name = s;
            iced::Task::none()
        }
        Message::OnboardReqSurnameChanged(s) => {
            app.onboard_req_surname = s;
            iced::Task::none()
        }
        Message::OnboardReqPhoneChanged(s) => {
            app.onboard_req_phone = s;
            iced::Task::none()
        }
        Message::OnboardReqEmailChanged(s) => {
            app.onboard_req_email = s;
            iced::Task::none()
        }
        Message::RequestVerification => {
            let name = app.onboard_req_name.trim().to_string();
            let surname = app.onboard_req_surname.trim().to_string();
            let phone = app.onboard_req_phone.trim().to_string();
            let email = app.onboard_req_email.trim().to_string();
            if name.is_empty() || phone.is_empty() || email.is_empty() {
                app.onboard_status = Some("заполните имя, телефон и email".into());
            } else if !send_relay_ctl(
                app,
                mc_relay::RelayCtl::RequestVerification { name, surname, phone, email },
            ) {
                app.toast("ретранслятор перегружен — повторите");
            }
            iced::Task::none()
        }
        Message::RefreshVerifyRequests => {
            if !send_relay_ctl(app, mc_relay::RelayCtl::ListVerifyRequests) {
                app.toast("ретранслятор перегружен — повторите");
            }
            iced::Task::none()
        }
        Message::ApproveVerifyRequest(name) => {
            if !send_relay_ctl(
                app,
                mc_relay::RelayCtl::VerifyAccount { name, level: 1 },
            ) {
                app.toast("ретранслятор перегружен — повторите");
            }
            iced::Task::none()
        }
        Message::ScanQr => {
            #[cfg(target_os = "android")]
            crate::video::start_qr_scan();
            #[cfg(not(target_os = "android"))]
            {
                app.onboard_status =
                    Some("QR-сканирование доступно только на Android".into());
            }
            iced::Task::none()
        }
        // Android IME (JNI-мост): Gboard шлёт текст через MeshInputConnection →
        // nativeCommitText/nativeDeleteSurrounding/nativeEditorAction → шина IME_EVENTS
        // → subscription → сюда. winit TextEvent-путь на Android мёртв (IME не идёт
        // в нативную очередь ввода), JNI — единственный живой канал.
        Message::ImeEvent(e) => match e {
            crate::ime_bridge::ImeEvent::State {
                text,
                sel_start,
                sel_end,
            } => {
                let kind = app.focused_field;
                *ime_target_mut(app) = text.clone();
                let start = sel_start.max(0) as usize;
                let end = sel_end.max(0) as usize;
                crate::ime_bridge::note_java_state(kind, &text, start, end);
                iced::Task::none()
            }
            crate::ime_bridge::ImeEvent::Commit(s) => {
                ime_target_mut(app).push_str(&s);
                iced::Task::none()
            }
            crate::ime_bridge::ImeEvent::Delete { before, after } => {
                // Курсор всегда в конце строки (MeshEdit не держит текст, IME не
                // отслеживает позицию): before/after — UTF-16 единицы с хвоста.
                let _ = after;
                let target = ime_target_mut(app);
                let mut units: Vec<u16> = target.encode_utf16().collect();
                let n = (before.max(0) as usize).min(units.len());
                units.truncate(units.len() - n);
                *target = String::from_utf16_lossy(&units);
                iced::Task::none()
            }
            // EditorInfo: DONE=2, GO=6, SEND=7 — кнопка «отправить» на клавиатуре.
            crate::ime_bridge::ImeEvent::EditorAction(action) => {
                if matches!(action, 2 | 6 | 7) {
                    // Send только из композера. В остальных полях «готово» —
                    // no-op: фокус остаётся, следующий ввод правит то же поле.
                    if matches!(
                        app.focused_field,
                        FocusedFieldKind::None | FocusedFieldKind::Composer
                    ) {
                        update_inner(app, Message::Send)
                    } else {
                        iced::Task::none()
                    }
                } else {
                    iced::Task::none()
                }
            }
        },
        // Android: итог диалога RECORD_AUDIO (perm_bridge → subscription).
        // Выдано — перезапускаем захват (на старте без пермишена микрофон
        // открыть было нельзя; setup его не блокирует). Отказано — только лог:
        // микрофон по дефолту выключен, пользователь включает сам.
        Message::MicPermissionResult(granted) => {
            if granted {
                match app.mesh.audio.restart_capture() {
                    Ok(()) => tracing::info!("микрофон перезапущен после выдачи пермишена"),
                    Err(e) => tracing::warn!("захват после пермишена не поднялся: {e:#}"),
                }
            } else {
                tracing::warn!("RECORD_AUDIO не выдан — микрофон недоступен");
            }
            iced::Task::none()
        }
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
                    let ts = now_unix();
                    // E2EE-история: пуш шифртекста на relay (только в аккаунте).
                    if let Some(chat_key) = app.chats[app.active_chat].id.key() {
                        push_sync_ct(
                            app,
                            &SyncEntry {
                                chat_key,
                                who: who.clone(),
                                text: text.clone(),
                                msg_id: Some(msg_id),
                                ts,
                                mine: true,
                                from: app.my_id.to_hex(),
                            },
                        );
                    }
                    app.chat_mut().push(ChatLine {
                        who,
                        ts: now_hhmm(),
                        system: false,
                        text,
                        mine: true,
                        sent_at: Some(Instant::now()),
                        sent_unix: Some(ts),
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
        Message::SelectLine(idx) => {
            // Тап по пузырю — выделение сообщения (toggle). Верхние слои
            // (меню ⋮, переименование) при выделении закрываются.
            app.menu_open = false;
            app.rename_open = false;
            app.selected_line = if app.selected_line == Some(idx) {
                None
            } else if idx < app.chats[app.active_chat].lines.len() {
                Some(idx)
            } else {
                None
            };
            iced::Task::none()
        }
        Message::CopySelected => match app
            .selected_line
            .and_then(|idx| app.chats[app.active_chat].lines.get(idx))
            .map(|l| l.text.clone())
        {
            Some(t) => {
                app.selected_line = None;
                iced::clipboard::write(t)
            }
            None => iced::Task::none(),
        },
        Message::DeleteLine(idx) => {
            // Своё сообщение молча удаляем у себя и шлём Delete всем пирам.
            if app.selected_line == Some(idx) {
                app.selected_line = None;
            }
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
        Message::FounderSecretChanged(s) => {
            app.founder_secret_draft = s;
            iced::Task::none()
        }
        Message::OpenChat(idx) => {
            if idx < app.chats.len() {
                app.active_chat = idx;
                app.chats[idx].unread = 0;
                app.screen = Screen::Chat;
                app.menu_open = false;
                app.selected_line = None;
                app.qr_open = false;
                app.qr_data = None;
                app.invite = None;
                app.mark_chat_read(idx);
            }
            iced::Task::none()
        }
        Message::OpenDm(peer_id) => {
            app.open_chat(ChatId::Dm(peer_id));
            app.screen = Screen::Chat;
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
                    // Звонки строго через relay: рвём LAN QUIC-коннект к
                    // звонящему, чтобы медиа шли relay-веткой — симметрично
                    // стороне звонящего (RingAck через relay дропает коннекты).
                    // При --no-relay (relay_tx = None) коннект единственный —
                    // не трогаем, звонок идёт по QUIC.
                    if app.mesh.relay_tx.is_some() {
                        app.mesh.drop_all_conns(peer);
                    }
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
                app.selected_line = None;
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
        Message::FounderLogin => {
            let secret = app.founder_secret_draft.trim().to_string();
            if secret.is_empty() {
                app.toast("введите секрет основателя");
            } else if let Some(tx) = &app.mesh.relay_tx {
                let name = app.mesh.my_name.lock().unwrap().clone();
                if tx
                    .try_send(mc_relay::RelayCtl::FounderAuth { secret, name })
                    .is_err()
                {
                    app.toast("ретранслятор перегружен — повторите");
                }
            } else {
                app.chat_mut().push(ChatLine {
                    who: "система".into(),
                    ts: now_hhmm(),
                    system: true,
                    text: "ретранслятор выключен — вход основателем невозможен".into(),
                    mine: false,
                    sent_at: None,
                    sent_unix: None,
                    msg_id: None,
                });
                trim_chat(app);
            }
            iced::Task::none()
        }
        Message::SwitchScreen(screen) => {
            app.screen = screen;
            iced::Task::none()
        }
        Message::WindowResized(size) => {
            if app.win_size != size {
                app.win_size = size;
            }
            iced::Task::none()
        }
        Message::InsetsChanged(insets) => {
            if app.insets != insets {
                app.insets = insets;
            }
            iced::Task::none()
        }
        Message::ToggleNewChat => {
            app.new_chat_open = !app.new_chat_open;
            iced::Task::none()
        }
        Message::Back => {
            if app.in_call() {
                // Во время звонка «Назад» не листает навигацию: завершение
                // звонка — отдельное действие (кнопка «Завершить»).
                return iced::Task::none();
            }
            // Стандартная Android-навигация: сначала закрываем верхний слой
            // (QR → меню ⋮ → переименование → bottom-sheet «Новый чат»),
            // затем экран — назад к предыдущему (чат → список чатов,
            // настройки → экран до их открытия). В корне (Чаты/Звонки/
            // Контакты) возвращаться некуда — сворачиваем приложение
            // (moveTaskToBack на Android). Drawer исключён из навигации.
            if app.selected_line.is_some() {
                app.selected_line = None;
            } else if app.qr_open {
                app.qr_open = false;
            } else if app.menu_open {
                app.menu_open = false;
            } else if app.rename_open {
                app.rename_open = false;
            } else if app.new_chat_open {
                app.new_chat_open = false;
            } else if app.screen == Screen::Chat {
                app.screen = Screen::Chats;
                app.bottom_tab = 0;
            } else if app.screen == Screen::Settings {
                let prev = match app.prev_screen {
                    // Чат — дочерний экран таба «Чаты», не корень навигации.
                    Screen::Settings | Screen::Chat => Screen::Chats,
                    other => other,
                };
                app.screen = prev;
                app.bottom_tab = match prev {
                    Screen::Chats => 0,
                    Screen::Calls => 1,
                    Screen::Contacts => 2,
                    Screen::Settings | Screen::Chat => 0,
                };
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
        Message::EmailChanged(s) => {
            app.email_draft = s;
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
            // Email — только локально (email.txt), в wire не ходит.
            save_device("email.txt", Some(app.email_draft.trim()));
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
        Message::Persisted => {
            app.persist_running = false;
            iced::Task::none()
        }
        Message::MoreHistory => {
            app.chat_window = app.chat_window.saturating_add(80);
            iced::Task::none()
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
            // Не мутируем, когда уровень уже около нуля — безболтанный state.
            if app.mic_level > 0.001 {
                app.mic_level *= 0.6;
            }
            // Тосты тухнут через 5с.
            app.toasts.retain(|(_, t)| now.duration_since(*t) < Duration::from_secs(5));
            // Исходящий звонок без ответа — 30с. Но сначала ~6с ждём, затем
            // ретранслируем Ring через relay (QUIC-коннект может быть «мёртвым»:
            // пиру froze/Doze, NAT выжег — датagrams исчезают молча).
            if let Some(peer) = app.calling {
                if app.ring_since.is_some_and(|t| now.duration_since(t) > Duration::from_secs(6)) {
                    let retried = app
                        .ring_retried
                        .is_none_or(|t| now.duration_since(t) > Duration::from_secs(6));
                    if retried {
                        app.ring_retried = Some(now);
                        if app.call_video_request {
                            app.mesh.send_video_ring(peer);
                        } else {
                            app.mesh.send_ring(peer);
                        }
                    }
                }
            }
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
            // Дебаунс-персист: chats.json пишем В ФОНЕ (Task), UI-поток не
            // блокируем — иначе SyncHistory-страницы и каждый Ack фризят скролл.
            if app.persist_dirty
                && !app.persist_running
                && now.duration_since(app.last_persist) >= Duration::from_secs(1)
            {
                app.persist_dirty = false;
                app.persist_running = true;
                app.last_persist = now;
                let saved = build_saved_chats(app);
                // blocking = thread::spawn: fs::write исполняется В ПОТОКЕ.
                // Task::perform(async …) с sync-телом поллится синхронно на
                // UI-потоке (iced_winit) → фриз при каждой грязной переписке.
                return iced_runtime::task::blocking(move |mut sender| {
                    // try_send: канал cap=1, единственный отправитель — без
                    // SinkExt/await (send() вернёт необязатый future).
                    let _ = sender.try_send(save_chats_file(&saved));
                })
                .map(|res| {
                    if let Err(e) = res {
                        tracing::warn!("chats.json: {e}");
                    }
                    Message::Persisted
                });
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
                    // Дедуп: то же сообщение могло уже прийти sync-фан-аутом
                    // (тот же msg_id) — вторую строку не пушим. Ack всё равно
                    // шлём, иначе отправитель не увидит галочку доставки.
                    if app.chats[chat_idx].lines.iter().any(|l| l.msg_id == Some(id)) {
                        app.mesh.send_ack(from, id);
                        return iced::Task::none();
                    }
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
                    // E2EE-история: входящее тоже пушим (на других устройствах
                    // аккаунта — та же история; дедуп по msg_id при слиянии).
                    if let Some(chat_key) = app.chats[chat_idx].id.key() {
                        push_sync_ct(
                            app,
                            &SyncEntry {
                                chat_key,
                                who: who.clone(),
                                text: text.clone(),
                                msg_id: Some(id),
                                ts: now_unix(),
                                mine: false,
                                from: app.my_id.to_hex(),
                            },
                        );
                    }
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
                    // Подтверждение доставки (одна галочка у отправителя);
                    // если чат открыт перед глазами — сразу и watermark прочтения.
                    // Для групп: ack шлём from (отправитель получит, если он онлайн).
                    app.mesh.send_ack(from, id);
                    if app.active_chat == chat_idx && app.screen == Screen::Chat {
                        match &chat {
                            ChatTag::Personal(_) => {
                                // Тег прочтения — id отправителя: отправитель
                                // матчит Personal(my_id) (как mark_chat_read).
                                // Здесь `*p` был бы наш собственный peer-id —
                                // отправитель его не сматчил бы, и ✓✓ не
                                // загорелась бы никогда.
                                app.mesh.send_read(from, &ChatTag::Personal(from), id);
                            }
                            ChatTag::Group(g) => {
                                app.mesh.send_read(from, &ChatTag::Group(g.clone()), id);
                            }
                        }
                    }
                    trim_chat_at(app, chat_idx);
                }
                MeshEvent::Acked { id } => {
                    // Наше сообщение доставлено получателем — одна галочка.
                    if app.receipts.len() > 8192 {
                        app.receipts.clear();
                    }
                    app.receipts.entry(id).or_insert((false, false)).0 = true;
                }
                MeshEvent::ReadReceipt { from, chat, id } => {
                    // Watermark прочтения: всё наше в этом чате с msg_id <= id
                    // — доставлено и прочитано (две галочки).
                    let chat_idx = match &chat {
                        ChatTag::Personal(p) if *p == app.my_id => {
                            Some(app.ensure_chat(ChatId::Dm(from)))
                        }
                        ChatTag::Group(g) => app
                            .chats
                            .iter()
                            .position(|c| c.id == ChatId::Group(g.clone())),
                        _ => None,
                    };
                    if let Some(idx) = chat_idx {
                        if let Some(c) = app.chats.get(idx) {
                            for line in &c.lines {
                                if let Some(mid) = line.msg_id.filter(|_| line.mine) {
                                    if mid <= id {
                                        let e = app
                                            .receipts
                                            .entry(mid)
                                            .or_insert((false, false));
                                        e.0 = true;
                                        e.1 = true;
                                    }
                                }
                            }
                        }
                    }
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
                        // Индексы могли сдвинуться — выделение сбрасываем.
                        if idx == app.active_chat {
                            app.selected_line = None;
                        }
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
                MeshEvent::FounderAuthResult { ok, note } => {
                    app.my_founder = ok || app.mesh.is_me_founder();
                    if ok {
                        app.founder_secret_draft.clear();
                        // Основатель = уровень 2 (relay записал это в свой
                        // реестр при успешной авторизации).
                        app.verification_level = 2;
                    }
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: note,
                        mine: false,
                        sent_at: None,
                        sent_unix: None,
                        msg_id: None,
                    });
                    trim_chat(app);
                }
                MeshEvent::PeerLeft { peer_id } => {
                    app.peers.remove(&peer_id);
                }
                MeshEvent::PeerOffline { peer_id } => {
                    // Relay: пира нет. Если прямо сейчас звоним/он звонит нам —
                    // быстрый фидбек вместо 30с ожидания (QUIC-коннект мёртв).
                    if (app.calling == Some(peer_id) || app.incoming == Some(peer_id))
                        && app.ring_since.is_some()
                    {
                        app.toast("пир оффлайн");
                    }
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
                MeshEvent::RingAck { from, via_relay } => {
                    // Дубликат ack (двойная доставка QUIC+relay): уже в звонке
                    // с этим пиром — игнор, состояние не трогаем.
                    if app.call == Some(from) {
                        // уже соединены
                    } else if app.calling == Some(from) {
                        app.calling = None;
                        app.ring_since = None;
                        app.ring_retried = None;
                        // Звонки строго через relay: при включённом relay
                        // коннект дропается НЕЗАВИСИМО от пути ack. Иначе старый
                        // пир (alpha.3) шлёт ack и по QUIC, и по relay — QUIC-ветка
                        // приходит первой, дедуп гасит relay-ветку, и звонок
                        // уползает обратно на LAN QUIC.
                        if via_relay || app.mesh.relay_tx.is_some() {
                            app.mesh.drop_all_conns(from);
                        }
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
                        // Пир отклонил/сбросил до ответа (или ушёл оффлайн —
                        // mark_offline тоже шлёт RingEnd). Фидбек нужен.
                        let name = app.peer_name(from);
                        app.finish_call("declined");
                        app.toast(format!("{} отклонил звонок", name));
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
                MeshEvent::VerificationResult { target, level, success, reason } => {
                    app.verification_status = if success {
                        Some(format!("пользователь {} верифицирован как уровень {}", short_id(target), level))
                    } else {
                        reason.clone().or_else(|| Some(format!("верификация {} не удалась", short_id(target))))
                    };
                }
                MeshEvent::MyVerification { level } => {
                    app.verification_level = level;
                }
                MeshEvent::Registered => {
                    // Авто-логин: account.txt есть — LoginAccount (каждый
                    // reconnect, в т.ч. после рестарта relay).
                    if let Some(creds) = load_account() {
                        app.account_pass_pending = Some(creds.pass.clone());
                        if !send_relay_ctl(
                            app,
                            mc_relay::RelayCtl::LoginAccount {
                                name: creds.name,
                                pass: creds.pass,
                            },
                        ) {
                            app.account_pass_pending = None;
                        }
                    }
                }
                MeshEvent::AccountResult {
                    ok,
                    name,
                    nickname,
                    level,
                    salt,
                    reason,
                } => {
                    if !ok {
                        app.account_status = reason;
                        app.account_pass_pending = None;
                        // Авто-логин не удался и мы не в аккаунте: стираем
                        // account.txt — иначе цикл ретраев каждый reconnect.
                        if app.account_name.is_none() {
                            clear_account();
                        }
                    } else if let Some(pass) = app.account_pass_pending.take() {
                        // Свой Create/Login: креды на диск, ключ истории,
                        // выборка страницы записей.
                        save_account(&name, &pass);
                        app.account_name = Some(name.clone());
                        app.account_nickname =
                            if nickname.is_empty() { None } else { Some(nickname.clone()) };
                        app.account_level = level;
                        app.account_salt = salt;
                        app.account_pass_draft.clear();
                        if let Some(key) = derive_account_key(&pass, &salt) {
                            app.account_key = Some(key);
                            app.sync_cursor = 0;
                            app.sync_fetching = true;
                            if !send_relay_ctl(
                                app,
                                mc_relay::RelayCtl::SyncFetch { after_seq: 0 },
                            ) {
                                app.sync_fetching = false;
                            }
                        }
                        app.account_status = None;
                        app.toast(format!("Добро пожаловать, @{name}"));
                    } else if salt != [0u8; 16]
                        && app
                            .account_name
                            .as_deref()
                            .is_some_and(|n| n.eq_ignore_ascii_case(&name))
                    {
                        // Итог SetNickname своего аккаунта (соль настоящая).
                        app.account_nickname =
                            if nickname.is_empty() { None } else { Some(nickname) };
                        app.account_level = level;
                        app.account_status = None;
                        app.toast("Ник обновлён");
                    }
                    // Иначе — итог VerifyAccount для верификатора (salt [0;16],
                    // имя — цель): только статус, своё состояние не трогаем.
                }
                MeshEvent::AccountEvent { name, nickname, level } => {
                    // Ник/уровень аккаунта сменили на другом устройстве.
                    if app
                        .account_name
                        .as_deref()
                        .is_some_and(|n| n.eq_ignore_ascii_case(&name))
                    {
                        app.account_nickname =
                            if nickname.is_empty() { None } else { Some(nickname) };
                        app.account_level = level;
                    }
                }
                MeshEvent::Denied { reason } => {
                    app.toast(reason);
                }
                MeshEvent::SyncPushed { items } => {
                    // Fan-out с другого устройства аккаунта: мержим (дедуп по
                    // msg_id), курсор пагинации и SyncFetch не трогаем — иначе
                    // прыжок seq пропустит ещё не выкачанные страницы.
                    if let Some(key) = app.account_key {
                        for item in &items {
                            if let Some(entry) = decrypt_entry(&key, &item.ct) {
                                merge_sync_entry(app, &entry);
                            }
                        }
                    }
                }
                MeshEvent::SyncHistory { items } => {
                    if items.is_empty() {
                        // Пустая страница — история выкачана до конца.
                        app.sync_fetching = false;
                    } else if let Some(key) = app.account_key {
                        let mut max_seq = app.sync_cursor;
                        for item in &items {
                            if let Some(entry) = decrypt_entry(&key, &item.ct) {
                                merge_sync_entry(app, &entry);
                            }
                            max_seq = max_seq.max(item.seq);
                        }
                        app.sync_cursor = max_seq;
                        // Следующая страница (страница ограничена, seq строго
                        // растёт — цикл завершится пустой страницей).
                        if !send_relay_ctl(
                            app,
                            mc_relay::RelayCtl::SyncFetch { after_seq: max_seq },
                        ) {
                            app.sync_fetching = false;
                        }
                    } else {
                        app.sync_fetching = false;
                    }
                }
                MeshEvent::InviteIssued { code, reason } => {
                    if code.is_empty() {
                        app.onboard_status = Some(reason.unwrap_or_else(|| "отказ".into()));
                    } else {
                        app.onboard_status = None;
                        app.onboard_invite_code = Some(code.clone());
                        app.onboard_qr_data = qr_code::Data::new(code).ok();
                    }
                }
                MeshEvent::InviteRedeemed { ok, reason } => {
                    match ok {
                        true => {
                            app.onboard_status = None;
                            app.onboard_invite_draft.clear();
                            app.onboard_invite_code = None;
                            app.onboard_qr_data = None;
                            app.toast("код активирован — аккаунт верифицирован");
                        }
                        false => {
                            app.onboard_status =
                                Some(reason.unwrap_or_else(|| "код не принят".into()));
                        }
                    }
                }
                MeshEvent::VerifyRequestResult { ok, reason } => {
                    match ok {
                        true => {
                            app.onboard_status = Some("заявка отправлена основателю".into());
                            app.onboard_req_name.clear();
                            app.onboard_req_surname.clear();
                            app.onboard_req_phone.clear();
                            app.onboard_req_email.clear();
                        }
                        false => {
                            app.onboard_status =
                                Some(reason.unwrap_or_else(|| "заявка отклонена".into()));
                        }
                    }
                }
                MeshEvent::VerifyRequests { items } => {
                    app.verify_requests = items;
                }
                MeshEvent::QrScanned { text } => {
                    // Кадр отсканирован — активируем код и глушим камеру.
                    #[cfg(target_os = "android")]
                    crate::video::stop_qr_scan();
                    let code = text.trim().to_uppercase();
                    if !code.is_empty() {
                        app.onboard_invite_draft = code.clone();
                        if !send_relay_ctl(app, mc_relay::RelayCtl::RedeemInvite { code }) {
                            app.toast("ретранслятор перегружен — повторите");
                        }
                    }
                }
                MeshEvent::QrStatus { text } => {
                    app.onboard_status = Some(text);
                }
                MeshEvent::QrCancel => {
                    #[cfg(target_os = "android")]
                    crate::video::stop_qr_scan();
                    app.onboard_status = Some("сканирование QR отменено".into());
                }
            }
            iced::Task::none()
        }
    }
}
