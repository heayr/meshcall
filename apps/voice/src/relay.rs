//! Клиентская relay-сессия: WSS до VPS-ретранслятора.
//!
//! Одна фоновая задача: подключается, регистрируется (nonce-challenge),
//! гоняет Data-кадры туда-сюда, при обрыве переподключается с backoff
//! 1s→30s. Incoming-кадры диспетчеризуются теми же helpers, что и QUIC
//! (network.rs): дедуп, звонки, голос, vouch.
//!
//! Отправка: mesh.relay_tx (mpsc, cap 128) — sync-сайт-колы кладут конверты
//! через try_send; writer-таск с другой стороны канала пишет их в WS и
//! шлёт свой Ping каждые 30с (иначе NAT/прокси рвут простои).

use crate::*;
use futures_util::{SinkExt, StreamExt};
use mc_audio::OpusDecoder;
use mc_protocol::{decode, Message as Wire, PeerId};
use mc_relay::{RelayCtl, RelayEvent, decode_event, register_frame};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_tungstenite::{connect_async, tungstenite::Message};

const BACKOFF_MIN: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(30);
/// Сессия длилась не меньше этого — сбрасываем backoff (сеть стабильна).
const LONG_SESSION: Duration = Duration::from_secs(60);

/// Запустить relay-сессию. rx — вход конвертов: mesh.relay_tx должен быть
/// УСТАНОВЛЕН до clone (Sender Clone — общий канал), иначе dispatch не сможет
/// слать hello-ответы. Возвращает ничего; sender отдаёт setup до spawn.
pub(crate) fn spawn(mesh: Mesh, url: &str, mut rx: mpsc::Receiver<RelayCtl>) {
    let url = url.to_string();
    tokio::spawn(async move {
        let mut backoff = BACKOFF_MIN;
        loop {
            let started = Instant::now();
            match session(mesh.clone(), &url, &mut rx).await {
                Ok(()) => {
                    // чистый выход (канал закрыт — приложение умирает)
                    break;
                }
                Err(e) => {
                    tracing::warn!("relay: сессия оборвалась: {e}");
                }
            }
            // сессия жила долго — сеть была стабильна, сбрасываем backoff
            if started.elapsed() >= LONG_SESSION {
                backoff = BACKOFF_MIN;
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(BACKOFF_MAX);
        }
    });
}

/// Одна сессия: connect -> register -> единый цикл r/w (+ свой Ping каждые
/// 30с, держит NAT-маппинг). Err — обрыв (переподключение), Ok(()) — rx
/// закрыт (приложение выключается, выходим навсегда).
async fn session(
    mesh: Mesh,
    url: &str,
    rx: &mut mpsc::Receiver<RelayCtl>,
) -> anyhow::Result<()> {
    let (ws, _) = connect_async(url).await?;
    tracing::info!("relay: подключены к {url}");
    let (mut sink, mut stream) = ws.split();

    let mut decoder = OpusDecoder::new()?;
    let mut buf = vec![0f32; mc_audio::FRAME_SAMPLES * 6];
    let mut ping = tokio::time::interval(Duration::from_secs(30));
    ping.tick().await; // пропустить мгновенный первый тик

    // nonce ждём до первого Data — до регистрации сервер ничего не шлёт,
    // но Register возможен только после Nonce; флаг не нужен: сервер сам
    // отбрасывает Data без Register.
    loop {
        tokio::select! {
            next = stream.next() => match next {
                Some(Ok(Message::Binary(b))) => match decode_event(&b) {
                    Ok(RelayEvent::Nonce { nonce }) => {
                        let frame = register_frame(&mesh.identity_key, mesh.my_id, nonce)?;
                        sink.send(Message::Binary(frame.into())).await?;
                    }
                    Ok(RelayEvent::Registered) => {
                        tracing::info!("relay: зарегистрирован {}", short_id(mesh.my_id));
                        // Auto-login: UI по этому событию шлёт LoginAccount
                        // из account.txt (каждый reconnect — повторный логин).
                        emit(MeshEvent::Registered);
                        // свежие hello видят и relay-only пиры. Сервер дропает
                        // не-конверты, поэтому hello едет внутри Data{to: None}.
                        let hello = mesh.hello_bytes();
                        let ctl = RelayCtl::Data {
                            to: None,
                            frame: hello,
                        };
                        let bytes = mc_relay::encode(&ctl)?;
                        sink.send(Message::Binary(bytes.into())).await?;
                        tracing::info!("relay: hello-broadcast отправлен");
                    }
                    Ok(RelayEvent::Data { from, frame }) => {
                        dispatch(&mesh, from, &frame, &mut decoder, &mut buf).await;
                    }
                    Ok(RelayEvent::Offline { to }) => {
                        // Relay говорит: у пира нет сессии. QUIC-коннект к нему
                        // может быть «мёртвым» (Doze/NAT) — тогда ничего не рвём,
                        // но сообщаем «оффлайн» (UI: тост при исходящем звонке
                        // вместо 30с ожидания). Нет коннекта — полный оффлайн.
                        let quic_alive = mesh.conns.lock().unwrap().contains_key(&to);
                        if !quic_alive {
                            mark_offline(&mesh, to);
                        } else {
                            emit(MeshEvent::PeerOffline { peer_id: to });
                        }
                    }
                    Ok(RelayEvent::VerificationResult { target, level, success, reason }) => {
                        emit(MeshEvent::VerificationResult {
                            target,
                            level,
                            success,
                            reason,
                        });
                    }
                    Ok(RelayEvent::MyVerification { level }) => {
                        emit(MeshEvent::MyVerification { level });
                    }
                    Ok(RelayEvent::AccountResult {
                        ok,
                        name,
                        nickname,
                        level,
                        salt,
                        reason,
                    }) => {
                        emit(MeshEvent::AccountResult {
                            ok,
                            name,
                            nickname,
                            level,
                            salt,
                            reason,
                        });
                    }
                    Ok(RelayEvent::AccountEvent { name, nickname, level }) => {
                        emit(MeshEvent::AccountEvent { name, nickname, level });
                    }
                    Ok(RelayEvent::Denied { reason }) => {
                        emit(MeshEvent::Denied { reason });
                    }
                    Ok(RelayEvent::SyncHistory { items }) => {
                        emit(MeshEvent::SyncHistory { items });
                    }
                    Ok(RelayEvent::SyncPushed { items }) => {
                        emit(MeshEvent::SyncPushed { items });
                    }
                    Ok(RelayEvent::InviteIssued { code, reason }) => {
                        emit(MeshEvent::InviteIssued { code, reason });
                    }
                    Ok(RelayEvent::InviteRedeemed { ok, reason }) => {
                        emit(MeshEvent::InviteRedeemed { ok, reason });
                    }
                    Ok(RelayEvent::VerifyRequestResult { ok, reason }) => {
                        emit(MeshEvent::VerifyRequestResult { ok, reason });
                    }
                    Ok(RelayEvent::VerifyRequests { items }) => {
                        emit(MeshEvent::VerifyRequests { items });
                    }
                    Ok(RelayEvent::FounderResult { vouch, reason }) => {
                        match vouch {
                            Some(v) => {
                                // сервер уже подписал root-ключом — но verify
                                // (root-константа) всё равно проходим: доверяем
                                // только запечённому pub-ключу, а не слову сервера.
                                if v.verify() && v.target == mesh.my_id {
                                    handle_vouch(&mesh, v);
                                    emit(MeshEvent::FounderAuthResult {
                                        ok: true,
                                        note: "вы вошли как основатель — галочка получена".into(),
                                    });
                                } else {
                                    tracing::warn!("relay: vouche не прошёл verify — дроп");
                                    emit(MeshEvent::FounderAuthResult {
                                        ok: false,
                                        note: "сервер выдал невалидный vouche".into(),
                                    });
                                }
                            }
                            None => emit(MeshEvent::FounderAuthResult {
                                ok: false,
                                note: reason.unwrap_or_else(|| "отказ сервера".into()),
                            }),
                        }
                    }
                    Err(e) => return Err(anyhow::anyhow!("relay: decode event: {e}")),
                },
                Some(Ok(Message::Close(_))) | None => {
                    return Err(anyhow::anyhow!("relay: сервер закрыл соединение"));
                }
                Some(Ok(_)) => {} // text/ping/pong — молча пропускаем
                Some(Err(e)) => return Err(anyhow::anyhow!("relay: stream: {e}")),
            },
            ctl = rx.recv() => match ctl {
                Some(ctl) => {
                    let bytes = mc_relay::encode(&ctl)?;
                    sink.send(Message::Binary(bytes.into())).await?;
                }
                None => return Ok(()), // mesh умер — выходим навсегда
            },
            _ = ping.tick() => {
                sink.send(Message::Ping(bytes::Bytes::new())).await?;
                // Периодический re-broadcast hello: лечит потерянный начальный
                // hello (например GUI не успел подписаться к моменту регистрации
                // — emit ушёл в пустой receiver). Пиры видят друг друга даже
                // если старый hello пропал.
                let ctl = RelayCtl::Data {
                    to: None,
                    frame: mesh.hello_bytes(),
                };
                let bytes = mc_relay::encode(&ctl)?;
                sink.send(Message::Binary(bytes.into())).await?;
            }
        }
    }
}

/// Кадр от аутентифицированного сервером пира — те же Wire, что по QUIC.
/// Hello: идентичность аутентифицировал сервер (nonce-challenge), TOFU не
/// нужен; пиры добавляются в список, новый пир получает наш hello обратно.
async fn dispatch(
    mesh: &Mesh,
    from: PeerId,
    frame: &[u8],
    decoder: &mut OpusDecoder,
    buf: &mut [f32],
) {
    match decode(frame) {
        Ok(Wire::Chat { from: f, chat, text, id }) => {
            if f != from {
                tracing::warn!("relay: chat from != auth from — дроп");
                return;
            }
            handle_chat(mesh, from, chat, text, id);
        }
        Ok(Wire::Delete { from: f, chat, id }) => {
            if f == from {
                handle_delete(mesh, from, chat, id);
            }
        }
        Ok(Wire::Ack { from: f, id }) => {
            if f == from {
                handle_ack(mesh, from, id);
            }
        }
        Ok(Wire::Read { from: f, chat, id }) => {
            if f == from {
                handle_read(mesh, from, chat, id);
            }
        }
        Ok(Wire::Vouch { v }) => handle_vouch(mesh, v),
        Ok(Wire::Ring { from: f }) => {
            if f == from {
                handle_ring(mesh, from);
            }
        }
        Ok(Wire::RingAck { from: f }) => {
            if f == from {
                handle_ring_ack(mesh, from, true);
            }
        }
        Ok(Wire::RingEnd { from: f }) => {
            if f == from {
                handle_ring_end(mesh, from);
            }
        }
        Ok(Wire::VideoRing { from: f }) => {
            if f == from {
                handle_video_ring(mesh, from);
            }
        }
        Ok(Wire::VideoState { from: f, on }) => {
            if f == from {
                handle_video_state(mesh, from, on);
            }
        }
        Ok(Wire::VideoFrame { from: f, seq, idx, total, payload }) => {
            if f == from {
                handle_video_frame(mesh, from, seq, idx, total, payload);
            }
        }
        Ok(Wire::VoiceFrame { from: f, seq, payload }) => {
            if f == from {
                handle_voice(mesh, from, seq, &payload, decoder, buf).await;
            }
        }
        Ok(Wire::Hello {
            peer_id: pid,
            display_name,
            founder,
            profile,
        }) => {
            tracing::info!("relay: hello от {} -> {}", short_id(from), short_id(pid));
            // Идентичность аутентифицировал сервер (nonce-challenge): pid должен
            // совпадать с аутентифицированным from. TOFU/register_conn не нужны.
            if pid != from {
                tracing::warn!("relay: hello pid != auth from — дроп");
                return;
            }
            // Удалённое имя/профиль — не доверенные данные: обрезаем.
            let display_name: String = display_name.chars().take(64).collect();
            let profile = profile.map(|mut p| {
                p.first = p.first.chars().take(64).collect();
                p.last = p.last.chars().take(64).collect();
                p.phone = p.phone.chars().take(32).collect();
                p
            });
            // ✅: vouche валиден и привязан именно к этому peer_id.
            if let Some(v) = founder {
                if v.target == pid && v.verify() {
                    emit(MeshEvent::FounderVouch { peer_id: pid });
                }
            }
            if mesh.greeted.lock().unwrap().insert(pid) {
                emit(MeshEvent::PeerJoined {
                    peer_id: pid,
                    name: display_name,
                    profile,
                });
                // Гонка регистрации: пир мог зарегистрироваться ПОСЛЕ нашего
                // hello-бродкаста и не нас видеть. Шлём свой hello юником.
                if let Some(tx) = &mesh.relay_tx {
                    match tx.try_send(RelayCtl::Data {
                        to: Some(pid),
                        frame: mesh.hello_bytes(),
                    }) {
                        Ok(()) => tracing::info!("relay: hello-ответ -> {}", short_id(pid)),
                        Err(e) => tracing::warn!("relay: hello-ответ не встал: {e}"),
                    }
                }
            } else {
                // Повторный hello известного пира — обновляем имя.
                emit(MeshEvent::PeerRenamed {
                    peer_id: pid,
                    name: display_name,
                    profile,
                });
            }
        }
        Err(e) => tracing::debug!("relay: decode: {e}"),
    }
}