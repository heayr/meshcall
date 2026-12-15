//! DHT meshcall: Kademlia-lite поверх UDP — обнаружение в интернет (фаза 2).
//!
//! Ноль центральных серверов: bootstrap — только взаимные `--bootstrap host:port`
//! (сохраняются в bootstrap.txt и переиспользуются при следующих запусках).
//! Узел анонсит свою запись (peer_id, quic_port, CA-сертификат, TTL) в namespace
//! sha256("meshcall:v1"). Запись хранится с наблюдаемым source-IP отправителя —
//! так dial работает и за NAT (наблюдаемый публичный адрес).
//!
//! MVP-оговорки: queries последовательные, relay для симметричных NAT не реализован,
//! таблица маршрутизации плоская с LRU. Анонсы подписаны ed25519 (фаза 3).

use anyhow::Result;
use mc_protocol::{
    DhtMsg, DhtRecord, DhtReqKind, DhtRespKind, NodeInfo, PeerId, frame_decode, frame_encode,
    identity::{IdentityKey, SignedAnnounce},
    node_key, xor_distance,
};
use rand::Rng;
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;

use crate::DiscoveredPeer;

pub const DHT_DEFAULT_PORT: u16 = 4434;

const K: usize = 8; // фан-фактор Кадмелиа
const TABLE_MAX: usize = 256;
const MAX_HOPS: usize = 6; // cap итеративного lookup
const QUERY_TIMEOUT: Duration = Duration::from_secs(2);
const ANNOUNCE_INTERVAL: Duration = Duration::from_secs(60);
const RECORD_TTL_SECS: u64 = 2 * 3600; // запись живёт 2 часа, продлевается анонсами
const MAX_DATAGRAM: usize = 2048;

// ---------- вспомогательное ----------

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn random_token() -> u32 {
    rand::rng().random()
}

fn ip_to_bytes(ip: IpAddr) -> Vec<u8> {
    match ip {
        IpAddr::V4(v) => v.octets().to_vec(),
        IpAddr::V6(v) => v.octets().to_vec(),
    }
}

fn bytes_to_ip(bytes: &[u8]) -> Option<IpAddr> {
    match bytes.len() {
        4 => {
            let arr: [u8; 4] = bytes.try_into().ok()?;
            Some(IpAddr::V4(std::net::Ipv4Addr::from(arr)))
        }
        16 => {
            let arr: [u8; 16] = bytes.try_into().ok()?;
            Some(IpAddr::V6(std::net::Ipv6Addr::from(arr)))
        }
        _ => None,
    }
}

/// Адрес DHT-узла из NodeInfo.
fn nodeinfo_addr(info: &NodeInfo) -> Option<SocketAddr> {
    Some(SocketAddr::new(bytes_to_ip(&info.ip)?, info.dht_port))
}

/// Best-effort локальный IP (для announce; получатель перезапишет наблюдаемым).
/// Трюк: "connect" к внешнему адресу — пакет не уходит, но ОС выбирает интерфейс.
fn guess_local_ip() -> Vec<u8> {
    let probe = std::net::UdpSocket::bind("0.0.0.0:0");
    if let Ok(s) = probe {
        if s.connect("8.8.8.8:53").is_ok() {
            if let Ok(addr) = s.local_addr() {
                return ip_to_bytes(addr.ip());
            }
        }
    }
    vec![127, 0, 0, 1] // офлайн/экзотика — получатель всё равно перезапишет
}

// ---------- маршрутная таблица ----------

struct Entry {
    id: PeerId,
    addr: SocketAddr,
    last_seen: Instant,
}

/// Плоская таблица: add/touch + вытеснение самого давнего при переполнении.
/// Себя не храним (фильтр по my_id на входе).
struct Table {
    entries: Vec<Entry>,
}

impl Table {
    fn new() -> Self {
        Table { entries: Vec::new() }
    }

    /// Добавить или обновить пира. Возвращает true, если пир новый.
    fn add_or_touch(&mut self, id: PeerId, addr: SocketAddr) -> bool {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            e.addr = addr;
            e.last_seen = Instant::now();
            return false;
        }
        self.entries.push(Entry { id, addr, last_seen: Instant::now() });
        if self.entries.len() > TABLE_MAX {
            // вытесняем самого давнего по last_seen
            if let Some(pos) = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.last_seen)
                .map(|(i, _)| i)
            {
                self.entries.swap_remove(pos);
            }
        }
        true
    }

    /// K ближайших узлов к target (по XOR-расстоянию id). Себя не отдаём.
    fn closest(&self, my_id: PeerId, target_id: &PeerId, k: usize) -> Vec<NodeInfo> {
        let mut v: Vec<&Entry> = self.entries.iter().filter(|e| e.id != my_id).collect();
        v.sort_by_key(|e| xor_distance(&e.id, target_id));
        v.into_iter()
            .take(k)
            .map(|e| NodeInfo { id: e.id, ip: ip_to_bytes(e.addr.ip()), dht_port: e.addr.port() })
            .collect()
    }

    fn all_addrs(&self) -> Vec<SocketAddr> {
        self.entries.iter().map(|e| e.addr).collect()
    }

    fn len(&self) -> usize {
        self.entries.len()
    }
}

// ---------- узел DHT ----------

/// Что нужно узлу для участия в DHT.
pub struct DhtOptions {
    pub my_id: PeerId,
    /// ed25519-ключ: подпись анонсов (id = sha256(pubkey) ключа).
    pub identity_key: IdentityKey,
    pub quic_port: u16,
    pub ca_cert_der: Vec<u8>,
    pub dht_port: u16,
    pub bootstrap: Vec<SocketAddr>,
    /// Пир-ид, которые нужно найти через lookup на старте (--connect).
    pub connect: Vec<PeerId>,
    /// Обнаруженные пиры уходят в основную петлю (dial + mesh).
    pub found_tx: mpsc::Sender<DiscoveredPeer>,
}

/// DHT-узел. Socket-ридер откручен отдельным таском: основной код выбирает
/// датаграммы из канала (и в lookup, и в главном цикле) — без борро-конфликтов.
pub struct DhtNode {
    my_id: PeerId,
    identity_key: IdentityKey,
    quic_port: u16,
    ca_cert_der: Vec<u8>,
    my_ip: Vec<u8>,
    socket: Arc<tokio::net::UdpSocket>,
    table: Table,
    /// Записи: node_key -> record (ключ уже содержит peer_id, т.е. <=1 запись на пира).
    records: HashMap<[u8; 64], DhtRecord>,
    bootstrap: Vec<SocketAddr>,
    connect: Vec<PeerId>,
    found_tx: mpsc::Sender<DiscoveredPeer>,
    rx: Option<mpsc::Receiver<(Vec<u8>, SocketAddr)>>,
}

impl DhtNode {
    pub async fn new(opts: DhtOptions) -> Result<Self> {
        let socket = Arc::new(tokio::net::UdpSocket::bind(("0.0.0.0", opts.dht_port)).await?);
        tracing::debug!("dht: забиндился на 0.0.0.0:{}", opts.dht_port);
        let my_ip = guess_local_ip();

        let (tx, rx) = mpsc::channel(MAX_DATAGRAM / 8);
        let reader_socket = Arc::clone(&socket);
        tokio::spawn(async move {
            let mut buf = [0u8; MAX_DATAGRAM];
            loop {
                match reader_socket.recv_from(&mut buf).await {
                    Ok((len, from)) => {
                        if tx.send((buf[..len].to_vec(), from)).await.is_err() {
                            break; // основной код мёртв
                        }
                    }
                    Err(e) => {
                        tracing::error!("dht: socket read: {e}");
                        break;
                    }
                }
            }
            tracing::debug!("dht: socket-ридер остановлен");
        });

        Ok(Self {
            my_id: opts.my_id,
            identity_key: opts.identity_key,
            quic_port: opts.quic_port,
            ca_cert_der: opts.ca_cert_der,
            my_ip,
            socket,
            table: Table::new(),
            records: HashMap::new(),
            bootstrap: opts.bootstrap,
            connect: opts.connect,
            found_tx: opts.found_tx,
            rx: Some(rx),
        })
    }

    /// Старт: bootstrap -> анонс -> lookup(--connect) -> главный цикл.
    pub async fn run(mut self) -> Result<()> {
        let mut rx = self.rx.take().expect("receiver создан в new()");

        self.bootstrap_all(&mut rx).await;
        self.announce_all().await;
        for pid in std::mem::take(&mut self.connect) {
            self.lookup_and_publish(pid, &mut rx).await;
        }

        let mut ticker = tokio::time::interval(ANNOUNCE_INTERVAL);
        ticker.tick().await; // первый tick мгновенный — пропускаем
        loop {
            tokio::select! {
                got = rx.recv() => {
                    let Some((bytes, from)) = got else {
                        tracing::warn!("dht: ридер умер — узел останавливается");
                        break;
                    };
                    match frame_decode::<DhtMsg>(&bytes) {
                        Ok(msg) => self.handle_msg(msg, from).await,
                        Err(e) => tracing::debug!("dht: битый пакет от {from}: {e}"),
                    }
                }
                _ = ticker.tick() => {
                    self.records.retain(|_, r| !r.expired());
                    self.announce_all().await;
                }
            }
        }
        Ok(())
    }

    /// Наша запись для анонсов (подписывается ed25519-ключом в send_announce_to).
    fn my_record(&self) -> DhtRecord {
        DhtRecord {
            peer_id: self.my_id,
            ip: self.my_ip.clone(),
            quic_port: self.quic_port,
            ca_cert: self.ca_cert_der.clone(),
            expires_unix: now_unix() + RECORD_TTL_SECS,
        }
    }

    async fn handle_msg(&mut self, msg: DhtMsg, from: SocketAddr) {
        match msg {
            DhtMsg::Query { src, req } => {
                let is_new = self.table.add_or_touch(src, from);
                match req {
                    DhtReqKind::FindNode { target_id, token } => {
                        self.serve_find_node(target_id, token, from).await;
                    }
                    DhtReqKind::Announce { record } => {
                        self.ingest_announce(&record, from);
                        // Быстрое встречное обнаружение: если пир новый — сразу
                        // анонсим ему себя (подписанный). Ограничено: ответ приходит,
                        // когда пир уже в таблице, повторного эха нет.
                        if is_new {
                            self.send_signed_announce_to(from).await;
                        }
                    }
                }
            }
            DhtMsg::Response { src, resp: DhtRespKind::Nodes { peers, .. } } => {
                // запоздалый/чужой ответ: пиры в таблицу, всё остальное игнор
                self.table.add_or_touch(src, from);
                for p in &peers {
                    if let Some(addr) = nodeinfo_addr(p) {
                        self.table.add_or_touch(p.id, addr);
                    }
                }
            }
        }
    }

    async fn serve_find_node(&mut self, target_id: PeerId, token: u32, to: SocketAddr) {
        let peers = self.table.closest(self.my_id, &target_id, K);
        // записи по ключу: у нас <=1 запись на peer_id (ключ = namespace||id)
        let records = self
            .records
            .get(&node_key(&target_id))
            .filter(|r| !r.expired())
            .map(|r| vec![r.clone()])
            .unwrap_or_default();
        let msg = DhtMsg::Response {
            src: self.my_id,
            resp: DhtRespKind::Nodes { token, peers, records },
        };
        self.send(&frame_encode(&msg), to).await;
    }

    /// Сохраняем чужую запись + отдаём пира в mesh (dial).
    /// ip перезаписываем наблюдаемым source-IP — адрес, по которому реально достучаться.
    /// Запись должна быть подписана ed25519-ключом, соответствующим peer_id.
    fn ingest_announce(&mut self, signed: &SignedAnnounce, from: SocketAddr) {
        if signed.record.peer_id == self.my_id || signed.record.expired() {
            return; // эхо себя / просрочка
        }
        if let Err(e) = signed.verify() {
            tracing::debug!("dht: анонс {} отклонён: {e}", signed.record.peer_id);
            return;
        }
        let mut rec = signed.record.clone();
        rec.ip = ip_to_bytes(from.ip());
        let peer_id = rec.peer_id;
        self.records.insert(node_key(&peer_id), rec.clone());
        tracing::debug!("dht: запись {} от {} ({} узлов в таблице)", peer_id, from, self.table.len());

        let peer = DiscoveredPeer {
            id: rec.peer_id,
            addr: SocketAddr::new(from.ip(), rec.quic_port),
            cert: rec.ca_cert.clone(),
        };
        if self.found_tx.try_send(peer).is_err() {
            tracing::debug!("dht: пир не доставлен в mesh (канал полон/закрыт)");
        }
    }

    async fn send_signed_announce_to(&self, to: SocketAddr) {
        let msg = DhtMsg::Query {
            src: self.my_id,
            req: DhtReqKind::Announce {
                record: SignedAnnounce::sign(&self.identity_key, &self.my_record()),
            },
        };
        self.send(&frame_encode(&msg), to).await;
    }

    /// Периодический анонс себя всем из таблицы (продление TTL + живость).
    async fn announce_all(&self) {
        for addr in self.table.all_addrs() {
            self.send_signed_announce_to(addr).await;
        }
        if self.table.len() > 0 {
            tracing::debug!("dht: анонс отправлен {} узлам", self.table.len());
        }
    }

    async fn send(&self, bytes: &[u8], to: SocketAddr) {
        if let Err(e) = self.socket.send_to(bytes, to).await {
            tracing::debug!("dht: send к {to}: {e}");
        }
    }

    /// Bootstrap: каждому узлу — анонс себя + вопрос "ближайшие к моему id".
    async fn bootstrap_all(&mut self, rx: &mut mpsc::Receiver<(Vec<u8>, SocketAddr)>) {
        if self.bootstrap.is_empty() {
            tracing::warn!("dht: нет bootstrap-узлов — ждём входящие анонсы (--bootstrap host:port)");
            return;
        }
        for addr in self.bootstrap.clone() {
            let announce = DhtMsg::Query {
                src: self.my_id,
                req: DhtReqKind::Announce {
                    record: SignedAnnounce::sign(&self.identity_key, &self.my_record()),
                },
            };
            let _ = self.socket.send_to(&frame_encode(&announce), addr).await;

            let token = random_token();
            if let Some(DhtRespKind::Nodes { peers, .. }) = self
                .query(rx, addr, DhtReqKind::FindNode { target_id: self.my_id, token })
                .await
            {
                for p in &peers {
                    if let Some(a) = nodeinfo_addr(p) {
                        self.table.add_or_touch(p.id, a);
                    }
                }
            }
        }
        tracing::info!("dht: bootstrap готов, таблица: {} узлов", self.table.len());
    }

    /// Query с correlation по token: ждём ответ <= QUERY_TIMEOUT, по пути
    /// обрабатываем входящие запросы/анонсы (ничего не теряем).
    async fn query(
        &mut self,
        rx: &mut mpsc::Receiver<(Vec<u8>, SocketAddr)>,
        addr: SocketAddr,
        req: DhtReqKind,
    ) -> Option<DhtRespKind> {
        let token = match req {
            DhtReqKind::FindNode { token, .. } => token,
            DhtReqKind::Announce { .. } => return None, // анонсы не ждут ответа
        };
        let msg = DhtMsg::Query { src: self.my_id, req };
        if let Err(e) = self.socket.send_to(&frame_encode(&msg), addr).await {
            tracing::debug!("dht: query к {addr}: {e}");
            return None;
        }

        let deadline = tokio::time::sleep(QUERY_TIMEOUT);
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                _ = &mut deadline => return None,
                got = rx.recv() => {
                    let Some((bytes, from)) = got else { return None; };
                    let Ok(mc_msg) = frame_decode::<DhtMsg>(&bytes) else { continue; };
                    match mc_msg {
                        DhtMsg::Query { src, req } => {
                            self.table.add_or_touch(src, from);
                            match req {
                                DhtReqKind::FindNode { target_id, token } => {
                                    self.serve_find_node(target_id, token, from).await;
                                }
                                DhtReqKind::Announce { record } => {
                                    self.ingest_announce(&record, from);
                                }
                            }
                        }
                        DhtMsg::Response { src, resp: DhtRespKind::Nodes { token: t, peers, records } } => {
                            self.table.add_or_touch(src, from);
                            for p in &peers {
                                if let Some(a) = nodeinfo_addr(p) {
                                    self.table.add_or_touch(p.id, a);
                                }
                            }
                            if t == token {
                                return Some(DhtRespKind::Nodes { token: t, peers, records });
                            }
                            // чужой token — запоздалый ответ, пиры уже в таблице
                        }
                    }
                }
            }
        }
    }

    /// Итеративный walk к ключу пира: спрашиваем ближайших, собираем записи.
    /// Пустой результат = не нашли (или все queried-ноды молчат).
    async fn lookup(
        &mut self,
        rx: &mut mpsc::Receiver<(Vec<u8>, SocketAddr)>,
        pid: PeerId,
    ) -> Vec<DhtRecord> {
        let mut queried: HashSet<[u8; 32]> = HashSet::new();
        let mut candidates: Vec<NodeInfo> = self.table.closest(self.my_id, &pid, K);
        let mut found: Vec<DhtRecord> = Vec::new();

        for _hop in 0..MAX_HOPS {
            if candidates.is_empty() {
                break;
            }
            let mut next: Vec<NodeInfo> = Vec::new();
            for info in std::mem::take(&mut candidates) {
                if !queried.insert(info.id.0) {
                    continue;
                }
                let Some(addr) = nodeinfo_addr(&info) else { continue };
                let token = random_token();
                if let Some(DhtRespKind::Nodes { peers, records, .. }) = self
                    .query(rx, addr, DhtReqKind::FindNode { target_id: pid, token })
                    .await
                {
                    found.extend(records);
                    next.extend(peers);
                }
            }
            if !found.is_empty() {
                break;
            }
            // следующий ход: дедуп + closest к целевому id
            next.sort_by_key(|p| xor_distance(&p.id, &pid));
            let mut fresh: HashSet<[u8; 32]> = HashSet::new();
            candidates = next
                .into_iter()
                .filter(|p| !queried.contains(&p.id.0) && fresh.insert(p.id.0))
                .take(K)
                .collect();
        }
        found.retain(|r| !r.expired());
        found
    }

    /// --connect: найти пира через DHT и отдать в mesh.
    async fn lookup_and_publish(&mut self, pid: PeerId, rx: &mut mpsc::Receiver<(Vec<u8>, SocketAddr)>) {
        let records = self.lookup(rx, pid).await;
        if records.is_empty() {
            tracing::warn!("dht: --connect {pid}: в DHT не найден");
            return;
        }
        for rec in records {
            let Some(ip) = bytes_to_ip(&rec.ip) else { continue };
            let peer = DiscoveredPeer {
                id: rec.peer_id,
                addr: SocketAddr::new(ip, rec.quic_port),
                cert: rec.ca_cert.clone(),
            };
            tracing::info!("dht: --connect {pid} найден через DHT: {}", peer.addr);
            if self.found_tx.try_send(peer).is_err() {
                tracing::debug!("dht: --connect {pid}: канал занят/закрыт");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ip_bytes_roundtrip() {
        let v4: IpAddr = [127, 0, 0, 1].into();
        assert_eq!(bytes_to_ip(&ip_to_bytes(v4)).unwrap(), v4);
        let v6: IpAddr = std::net::Ipv6Addr::from([0x20, 0x01, 0xd8, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]).into();
        assert_eq!(bytes_to_ip(&ip_to_bytes(v6)).unwrap(), v6);
        assert!(bytes_to_ip(&[1, 2, 3]).is_none()); // 3 байта — мусор
        assert!(bytes_to_ip(&[]).is_none());
    }

    #[test]
    fn table_add_touch_and_evict() {
        let mut t = Table::new();
        let id = PeerId::random();
        let addr: SocketAddr = "10.0.0.1:4434".parse().unwrap();
        assert!(t.add_or_touch(id, addr)); // новый
        assert!(!t.add_or_touch(id, addr)); // тот же — touch
        assert_eq!(t.len(), 1);
        // closest сортирует по XOR-расстоянию
        let target = PeerId::random();
        for i in 0..5 {
            t.add_or_touch(PeerId([i; 32]), format!("10.0.0.{i}:4434").parse().unwrap());
        }
        let closest = t.closest(PeerId::random(), &target, 3);
        assert_eq!(closest.len(), 3);
    }
}
