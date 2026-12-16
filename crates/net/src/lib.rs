//! Сеть meshcall: QUIC-транспорт + discovery (LAN broadcast + DHT в интернет).
//!
//! Модель идентичности (MVP): у каждого узла постоянная пара CA (self-signed,
//! travels в discovery/DHT как якорь доверия) + leaf, подписанный этим CA (для
//! QUIC-handshake). Клиент добавляет CA пира в root store (trust-on-first-use).
//! В фазе 3 — ed25519-подпись анонсов и relay за симметричным NAT.

pub mod dht;

use anyhow::{Result, bail};
use mc_protocol::PeerId;
use quinn::{ClientConfig, Endpoint, ServerConfig};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use std::net::SocketAddr;
use std::time::Duration;

pub const DISCOVERY_PORT: u16 = 4242;
pub const TLS_SERVER_NAME: &str = "meshcall.local";

/// Идентичность узла: CA-сертификат (якорь доверия, передаётся в discovery)
/// + leaf-сертификат (для QUIC-handshake). Самодельный CA нельзя использовать
/// как лист (webpki: CaUsedAsEndEntity), поэтому CA подписывает leaf.
pub struct IdentityCerts {
    pub ca_cert_der: Vec<u8>,
    pub ca_key_der: Vec<u8>,
    pub leaf_cert_der: Vec<u8>,
    pub leaf_key_der: Vec<u8>,
}

/// Генерируем постоянную пару: self-signed CA + leaf, подписанный этим CA.
pub fn gen_identity() -> Result<IdentityCerts> {
    let ca_key = rcgen::KeyPair::generate()?;
    let mut ca_params = rcgen::CertificateParams::new(Vec::new())?;
    ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![rcgen::KeyUsagePurpose::KeyCertSign, rcgen::KeyUsagePurpose::CrlSign];
    let ca_cert = ca_params.self_signed(&ca_key)?;

    let leaf_key = rcgen::KeyPair::generate()?;
    let mut leaf_params = rcgen::CertificateParams::new(vec![TLS_SERVER_NAME.into()])?;
    leaf_params.key_usages = vec![
        rcgen::KeyUsagePurpose::DigitalSignature,
        rcgen::KeyUsagePurpose::KeyEncipherment,
    ];
    leaf_params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
    let leaf_cert = leaf_params.signed_by(&leaf_key, &ca_cert, &ca_key)?;

    Ok(IdentityCerts {
        ca_cert_der: ca_cert.der().to_vec(),
        ca_key_der: ca_key.serialize_der(),
        leaf_cert_der: leaf_cert.der().to_vec(),
        leaf_key_der: leaf_key.serialize_der(),
    })
}

/// QUIC-транспорт для mesh: PING-keepalive каждые 10s + idle-таймаут 120s.
/// Дефолт quinn рвёт простое соединение через 30s — mesh разваливался без
/// трафика (имена/чат не доходили до пиров). Пинги держят связь вечно,
/// а смерть пира обнаруживается за ~2 минуты.
fn keep_alive_transport() -> quinn::TransportConfig {
    let mut tc = quinn::TransportConfig::default();
    tc.keep_alive_interval(Some(Duration::from_secs(10)));
    if let Ok(it) = Duration::from_secs(120).try_into() {
        tc.max_idle_timeout(Some(it));
    }
    tc
}

pub fn server_config(cert_der: Vec<u8>, key_der: Vec<u8>) -> Result<ServerConfig> {
    let chain = vec![CertificateDer::from(cert_der)];
    let key = PrivateKeyDer::try_from(key_der).map_err(|e| anyhow::anyhow!("невалидный ключ: {e}"))?;
    let mut sc = ServerConfig::with_single_cert(chain, key)?;
    // транспорт для ВХОДЯЩИХ соединений
    sc.transport = std::sync::Arc::new(keep_alive_transport());
    Ok(sc)
}

/// Клиент, доверяющий конкретному сертификату пира (root store из одного якоря).
pub fn client_config_for_cert(cert_der: &[u8]) -> Result<ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(cert_der.to_vec()))?;
    let mut cc = ClientConfig::with_root_certificates(std::sync::Arc::new(roots))?;
    // транспорт для ИСХОДЯЩИХ соединений
    cc.transport_config(std::sync::Arc::new(keep_alive_transport()));
    Ok(cc)
}

/// DER первого сертификата TLS-цепочки пира — якорь TOFU-привязки pid <-> cert.
pub fn peer_cert_der(conn: &quinn::Connection) -> Option<Vec<u8>> {
    let ids = conn.peer_identity()?;
    let chain = ids
        .downcast::<Vec<rustls::pki_types::CertificateDer<'static>>>()
        .ok()?;
    chain.first().map(|c| c.as_ref().to_vec())
}

/// QUIC endpoint для приёма входящих соединений.
pub fn listen(port: u16, cert_der: Vec<u8>, key_der: Vec<u8>) -> Result<Endpoint> {
    let addr: SocketAddr = format!("[::]:{port}").parse()?;
    Ok(Endpoint::server(server_config(cert_der, key_der)?, addr)?)
}

/// Исходящее QUIC-соединение с доверием к сертификату пира.
pub async fn dial(
    endpoint: &Endpoint,
    addr: SocketAddr,
    cert_der: &[u8],
) -> Result<quinn::Connection> {
    let conn = endpoint
        .connect_with(client_config_for_cert(cert_der)?, addr, TLS_SERVER_NAME)?
        .await?;
    Ok(conn)
}

// ---------- LAN discovery: UDP broadcast ----------

/// Шлём "DISCOVER" в broadcast; отвечаем "HERE <peer_id> <quic_port> <cert_hex>".
/// Возвращаем найденных пиров с их сертификатами.
pub async fn broadcast_discover(
    my_id: &PeerId,
    my_quic_port: u16,
    _my_cert_hex: &str,
    discovery_port: u16,
) -> Result<Vec<DiscoveredPeer>> {
    let socket = tokio::net::UdpSocket::bind("0.0.0.0:0").await?;
    socket.set_broadcast(true)?;
    let msg = format!("DISCOVER|{}|{}", my_id.to_hex(), my_quic_port);
    // шлём и на свой discovery-порт, и на стандартный — вдруг пиры на дефолте
    socket.send_to(msg.as_bytes(), ("255.255.255.255", discovery_port)).await?;
    if discovery_port != DISCOVERY_PORT {
        let _ = socket.send_to(msg.as_bytes(), ("255.255.255.255", DISCOVERY_PORT)).await;
    }
    // subnet-directed broadcast: 255.255.255.255 с проводного интерфейса
    // не маршрутизируется в Wi-Fi-подсеть (и наоборот) — шлём и на
    // directed broadcast каждой подсети, где есть наш адрес.
    for target in subnet_broadcasts() {
        let _ = socket.send_to(msg.as_bytes(), (target, discovery_port)).await;
        if discovery_port != DISCOVERY_PORT {
            let _ = socket.send_to(msg.as_bytes(), (target, DISCOVERY_PORT)).await;
        }
    }
    // loopback: инстансы на одной машине (255.255.255.255 туда не ходит)
    let _ = socket.send_to(msg.as_bytes(), ("127.0.0.1", discovery_port)).await;
    if discovery_port != DISCOVERY_PORT {
        let _ = socket.send_to(msg.as_bytes(), ("127.0.0.1", DISCOVERY_PORT)).await;
    }

    // неблокирующий приём: дедлайн 800 мс, не блокируем executor-поток
    let mut peers = Vec::new();
    let deadline = tokio::time::sleep(Duration::from_millis(800));
    tokio::pin!(deadline);
    let mut buf = [0u8; 4096];
    loop {
        tokio::select! {
            _ = &mut deadline => break,
            res = socket.recv_from(&mut buf) => {
                match res {
                    Ok((len, from)) => {
                        let text = String::from_utf8_lossy(&buf[..len]);
                        if let Some(rest) = text.strip_prefix("HERE|") {
                            if let Some(peer) = parse_here(from, rest) {
                                // не находим самих себя (loopback broadcast)
                                if peer.id != *my_id {
                                    peers.push(peer);
                                }
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
        }
    }
    if peers.is_empty() {
        bail!("не нашёл пиров в LAN (broadcast discovery)");
    }
    Ok(peers)
}

fn parse_here(from: std::net::SocketAddr, rest: &str) -> Option<DiscoveredPeer> {
    let mut parts = rest.split('|');
    let id = mc_protocol::PeerId::from_hex(parts.next()?)?;
    let port: u16 = parts.next()?.parse().ok()?;
    let cert = hex_decode(parts.next()?)?;
    Some(DiscoveredPeer {
        id,
        addr: SocketAddr::from((from.ip(), port)),
        cert,
    })
}

/// Directed-broadcast адреса всех IPv4-подсетей, где есть наш адрес
/// (например 192.168.3.255 для 192.168.3.23/24). Нужны, когда интерфейс
/// проводной, а пир — в Wi-Fi-подсеть: limited broadcast (255.255.255.255)
/// через маршрутизацию не ходит, directed broadcast — ходит внутри подсети.
/// Источник: /proc/net/route (Linux/Android, без зависимостей; на других ОС
/// пусто — discovery работает через limited broadcast + DHT).
fn subnet_broadcasts() -> Vec<std::net::Ipv4Addr> {
    let mut out = Vec::new();
    let Ok(table) = std::fs::read_to_string("/proc/net/route") else {
        return out;
    };
    for (i, line) in table.lines().skip(1).enumerate() {
        // Destination / Gateway / Flags / … / Mask (6-я колонка), hex LE
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 6 || i == 0 {
            continue;
        }
        let mask = match u32::from_str_radix(cols[5], 16) {
            Ok(m) => m,
            Err(_) => continue,
        };
        // /proc/net/route отдаёт mask little-endian; 0.0.0.0 и 255.255.255.255
        // (host-маршруты) broadcast не дают.
        let mask = u32::from_be(mask.to_le());
        if mask == 0 || mask == 0xFFFF_FFFF {
            continue;
        }
        // broadcast = network | !mask
        let dest = match u32::from_str_radix(cols[0], 16) {
            Ok(d) => u32::from_be(d.to_le()),
            Err(_) => continue,
        };
        let b = std::net::Ipv4Addr::from(dest | !mask);
        // не loopback, не дубликаты
        if !b.is_loopback() && !out.contains(&b) {
            out.push(b);
        }
    }
    out
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    // Байт-безопасно: не режем &str по индексам (паника на не-ASCII UDP-пакете).
    let mut out = Vec::with_capacity(s.len() / 2);
    for pair in s.as_bytes().chunks(2) {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        out.push((hi * 16 + lo) as u8);
    }
    Some(out)
}

/// Найденный пир: id + адрес + сертификат.
pub struct DiscoveredPeer {
    pub id: mc_protocol::PeerId,
    pub addr: SocketAddr,
    pub cert: Vec<u8>,
}

/// Фоновый listener: отвечаем на DISCOVER, отдаём найденных пиров через канал.
pub async fn discovery_listener(
    my_id: PeerId,
    my_quic_port: u16,
    my_cert_hex: &str,
    discovery_port: u16,
    found_tx: tokio::sync::mpsc::Sender<DiscoveredPeer>,
) -> Result<()> {
    let socket = tokio::net::UdpSocket::bind(("0.0.0.0", discovery_port)).await?;
    tracing::info!("discovery: listener забиндился на 0.0.0.0:{discovery_port}");
    let mut buf = [0u8; 4096];
    loop {
        // recv_from ошибкой НЕ убиваем луп: логируем и продолжаем
        match socket.recv_from(&mut buf).await {
            Ok((len, from)) => {
                let text = String::from_utf8_lossy(&buf[..len]);
                tracing::info!("discovery: {len} байт от {from}: {text}");
                if text.starts_with("DISCOVER|") {
                    let reply = format!("HERE|{}|{}|{}", my_id.to_hex(), my_quic_port, my_cert_hex);
                    match socket.send_to(reply.as_bytes(), from).await {
                        Ok(n) => tracing::info!("discovery: ответ {n} байт -> {from}"),
                        Err(e) => tracing::warn!("discovery: ответ не удался: {e}"),
                    }
                } else if let Some(rest) = text.strip_prefix("HERE|") {
                    if let Some(peer) = parse_here(from, rest) {
                        if peer.id != my_id {
                            let _ = found_tx.send(peer).await;
                        }
                    }
                }
            }
            Err(e) => tracing::warn!("discovery: recv_from ошибка: {e} — продолжаю"),
        }
    }
}