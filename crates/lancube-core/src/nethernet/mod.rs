mod media;
mod wire;

use crate::{NETHERNET_PORT, Target, bedrock::PROTOCOL_2670, lan, metadata::Probe};
use anyhow::{Context, Result};
use nethernet::protocol::{Signal, SignalType};
use std::{
    collections::{HashMap, hash_map::Entry},
    future::Future,
    net::SocketAddr,
    time::Duration,
};
use tokio::{
    net::UdpSocket,
    sync::{mpsc, watch},
    task::JoinSet,
    time::{Instant, MissedTickBehavior, interval, sleep},
};
use wire::{DiscoveryPacket, PacketKind};

const MAX_JOINS: usize = 16;
const MAX_PEERS: usize = 512;
const MAX_SIGNAL_PACKETS: usize = 1024;
const PEER_LIFETIME: Duration = Duration::from_secs(60);
const SEEN_LIFETIME: Duration = Duration::from_secs(15);
const REFRESH_INTERVAL: Duration = Duration::from_secs(30);
const METADATA_RETRY_INTERVAL: Duration = Duration::from_secs(5);
const RETRY_DELAYS_MS: [u64; 7] = [100, 200, 400, 500, 500, 500, 500];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Availability {
    pub advertised: bool,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct Peer {
    id: u64,
    address: SocketAddr,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct MessageId {
    peer: Peer,
    nonce: u64,
    sequence: u64,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct JoinId {
    peer: Peer,
    connection: u64,
}

struct Pending {
    bytes: Vec<u8>,
    next: Instant,
    attempts: usize,
}

#[derive(Default)]
struct Signaling {
    peers: HashMap<Peer, (u64, Instant)>,
    seen: HashMap<MessageId, Instant>,
    pending: HashMap<MessageId, Pending>,
    sequence: u64,
}

impl Signaling {
    fn observe(&mut self, peer: Peer, packet: &DiscoveryPacket, now: Instant) -> bool {
        let version = packet.version.max(u64::from(packet.reliable));
        let room = self.peers.len() < MAX_PEERS;
        match self.peers.entry(peer) {
            Entry::Occupied(mut entry) => {
                entry.insert((entry.get().0.max(version), now));
                false
            }
            Entry::Vacant(entry) if room => {
                entry.insert((version, now));
                true
            }
            Entry::Vacant(_) => false,
        }
    }

    fn first_copy(&mut self, id: MessageId, now: Instant) -> bool {
        if self.seen.contains_key(&id) || self.seen.len() >= MAX_SIGNAL_PACKETS {
            return false;
        }
        self.seen.insert(id, now);
        true
    }

    async fn send(
        &mut self,
        socket: &UdpSocket,
        world: u64,
        nonce: u64,
        peer: Peer,
        signal: &Signal,
    ) -> Result<()> {
        let text = signal.to_string();
        if self
            .peers
            .get(&peer)
            .is_some_and(|(version, _)| *version >= 1)
        {
            anyhow::ensure!(
                self.pending.len() < MAX_SIGNAL_PACKETS,
                "Signaling queue is full"
            );
            self.sequence = self.sequence.wrapping_add(1);
            let id = MessageId {
                peer,
                nonce,
                sequence: self.sequence,
            };
            let bytes = wire::build_reliable(world, peer.id, nonce, id.sequence, &text)?;
            socket.send_to(&bytes, peer.address).await?;
            self.pending.insert(
                id,
                Pending {
                    bytes,
                    next: Instant::now() + Duration::from_millis(RETRY_DELAYS_MS[0]),
                    attempts: 0,
                },
            );
        } else {
            let bytes = wire::build_message(world, peer.id, &text)?;
            socket.send_to(&bytes, peer.address).await?;
        }
        Ok(())
    }

    async fn tick(&mut self, socket: &UdpSocket, now: Instant) {
        self.peers
            .retain(|_, (_, seen)| now.duration_since(*seen) < PEER_LIFETIME);
        self.seen
            .retain(|_, seen| now.duration_since(*seen) < SEEN_LIFETIME);
        self.pending
            .retain(|_, item| item.attempts < RETRY_DELAYS_MS.len());
        for (id, item) in &mut self.pending {
            if item.next <= now {
                let _ = socket.send_to(&item.bytes, id.peer.address).await;
                item.attempts += 1;
                if let Some(delay) = RETRY_DELAYS_MS.get(item.attempts) {
                    item.next = now + Duration::from_millis(*delay);
                }
            }
        }
    }
}

struct Advertisement {
    bytes: Vec<u8>,
    protocol: u32,
}

async fn refresh(
    probe: Probe,
    target: Target,
    world: u64,
    nonce: String,
    cards: watch::Sender<Option<Advertisement>>,
    status: watch::Sender<Availability>,
    refresh_interval: Duration,
) {
    let retry_interval = refresh_interval.min(METADATA_RETRY_INTERVAL);
    loop {
        let mut info = probe.query(&target).await;
        if let Err(error) = &info
            && cards.borrow().is_some()
        {
            tracing::debug!(%error, "NetherNet metadata refresh failed; checking again before withdrawing");
            sleep(retry_interval).await;
            info = probe.query(&target).await;
        }
        let result = async {
            let info = info?;
            anyhow::ensure!(
                info.protocol == PROTOCOL_2670,
                "No Rust NetherNet join template verified for upstream protocol {} (prototype targets {PROTOCOL_2670})",
                info.protocol
            );
            let bytes = wire::build_advertisement(world, &info, &nonce)?;
            Ok::<_, anyhow::Error>(Advertisement { bytes, protocol: info.protocol })
        }.await;
        let availability = match result {
            Ok(card) => {
                if cards.borrow().is_none() {
                    tracing::info!(protocol = card.protocol, "NetherNet listing available");
                }
                cards.send_replace(Some(card));
                Availability {
                    advertised: true,
                    error: None,
                }
            }
            Err(error) => {
                let error = format!("{error:#}");
                let previous = cards.send_replace(None);
                if previous.is_some() {
                    tracing::warn!(%error, "NetherNet listing withdrawn");
                } else if status.borrow().error.as_deref() != Some(&error) {
                    tracing::warn!(%error, "NetherNet metadata unavailable");
                }
                Availability {
                    advertised: false,
                    error: Some(error),
                }
            }
        };
        let delay = if availability.advertised {
            refresh_interval
        } else {
            retry_interval
        };
        status.send_if_modified(|previous| {
            if *previous == availability {
                return false;
            }
            *previous = availability;
            true
        });
        sleep(delay).await;
    }
}

/// Owns the discovery socket, upstream refresh, and all local joins until shutdown.
pub async fn serve(
    target: Target,
    adapter: Option<lan::Adapter>,
    status: watch::Sender<Availability>,
    shutdown: impl Future<Output = ()> + Send,
) -> Result<()> {
    serve_on_port(NETHERNET_PORT, target, adapter, status, shutdown).await
}

pub(crate) async fn serve_on_port(
    port: u16,
    target: Target,
    adapter: Option<lan::Adapter>,
    status: watch::Sender<Availability>,
    shutdown: impl Future<Output = ()> + Send,
) -> Result<()> {
    let result = match lan::bind(port, adapter.as_ref())
        .with_context(|| format!("Bind NetherNet UDP {port}"))
    {
        Ok(socket) => {
            serve_until(
                socket,
                target,
                adapter,
                status.clone(),
                shutdown,
                REFRESH_INTERVAL,
            )
            .await
        }
        Err(error) => Err(error),
    };
    status.send_replace(Availability {
        advertised: false,
        error: result.as_ref().err().map(|error| format!("{error:#}")),
    });
    result
}

async fn serve_until(
    socket: UdpSocket,
    target: Target,
    adapter: Option<lan::Adapter>,
    status: watch::Sender<Availability>,
    shutdown: impl Future<Output = ()> + Send,
    refresh_interval: Duration,
) -> Result<()> {
    let port = socket.local_addr()?.port();
    let probe = Probe::new()?;
    let world = rand::random::<u64>() | (1 << 62);
    let nonce = rand::random::<u64>();
    let card_nonce = format!("{:032x}", rand::random::<u128>());
    let (cards, current_card) = watch::channel(None);
    let update = refresh(
        probe,
        target.clone(),
        world,
        card_nonce,
        cards,
        status,
        refresh_interval,
    );
    tokio::pin!(update, shutdown);
    tracing::info!(port, adapter = ?adapter.as_ref().map(|a| a.address), "NetherNet socket bound");

    let mut state = Signaling::default();
    let mut sessions = JoinSet::new();
    let mut active: HashMap<JoinId, (mpsc::Sender<Signal>, tokio::task::AbortHandle)> =
        HashMap::new();
    let (outbound, mut output) = mpsc::channel(MAX_JOINS * 4);
    let mut retry = interval(Duration::from_millis(50));
    retry.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut buffer = vec![0; 65536];

    let result = loop {
        tokio::select! {
            () = &mut shutdown => break Ok(()),
            () = &mut update => break Err(anyhow::anyhow!("NetherNet metadata refresh stopped unexpectedly")),
            _ = retry.tick() => state.tick(&socket, Instant::now()).await,
            Some((join, signal)) = output.recv() => {
                if active.contains_key(&join)
                    && let Err(error) = state.send(&socket, world, nonce, join.peer, &signal).await
                {
                    tracing::debug!(%error, "Could not send NetherNet signaling");
                }
            }
            Some(finished) = sessions.join_next_with_id(), if !sessions.is_empty() => {
                match finished {
                    Ok((task, (join, result))) => {
                        if active.get(&join).is_some_and(|(_, handle)| handle.id() == task) {
                            active.remove(&join);
                        }
                        if let Err(error) = result {
                            tracing::debug!(%error, "NetherNet local join ended");
                        }
                    }
                    Err(error) => {
                        active.retain(|_, (_, handle)| handle.id() != error.id());
                    }
                }
            }
            received = socket.recv_from(&mut buffer) => {
                let (size, address) = match received {
                    Ok(value) => value,
                    // Windows can return ICMP unreachable after a peer closes its UDP socket.
                    Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => continue,
                    Err(error) => break Err(error).context("Read NetherNet discovery socket"),
                };
                let Ok(packet) = wire::open_packet(&buffer[..size]) else { continue };
                if packet.sender == world {
                    continue;
                }
                let peer = Peer { id: packet.sender, address };
                match packet.kind {
                    PacketKind::Request => {
                        let fresh = state.observe(peer, &packet, Instant::now());
                        let reply = current_card.borrow().as_ref().map(|card| card.bytes.clone());
                        if let Some(reply) = reply {
                            if fresh {
                                tracing::debug!(%address, "NetherNet discovery request");
                            }
                            let _ = socket.send_to(&reply, address).await;
                        }
                    }
                    PacketKind::Ack if packet.recipient == world => {
                        state.pending.remove(&MessageId {
                            peer, nonce: packet.nonce, sequence: packet.sequence,
                        });
                    }
                    PacketKind::Message if packet.recipient == world => {
                        let now = Instant::now();
                        state.observe(peer, &packet, now);
                        if packet.reliable {
                            let ack = match wire::build_ack(world, peer.id, packet.nonce, packet.sequence) {
                                Ok(ack) => ack,
                                Err(error) => break Err(error),
                            };
                            let _ = socket.send_to(&ack, address).await;
                            if !state.first_copy(MessageId {
                                peer, nonce: packet.nonce, sequence: packet.sequence,
                            }, now) {
                                continue;
                            }
                        }
                        if !state.peers.contains_key(&peer) {
                            continue;
                        }
                        let Ok(signal) = Signal::from_string(&packet.data, peer.id.to_string()) else {
                            continue;
                        };
                        let join = JoinId { peer, connection: signal.connection_id };
                        if let Some((input, _)) = active.get(&join) {
                            if matches!(signal.signal_type, SignalType::Candidate | SignalType::Error) {
                                let _ = input.try_send(signal);
                            }
                        } else if signal.signal_type == SignalType::Offer && active.len() < MAX_JOINS {
                            let protocol = current_card.borrow().as_ref().map(|card| card.protocol);
                            if let Some(protocol) = protocol {
                                let (input, candidates) = mpsc::channel(32);
                                let (signals, mut events) = mpsc::channel(8);
                                let outbound = outbound.clone();
                                let target = target.clone();
                                let adapter = adapter.clone();
                                let task = sessions.spawn(async move {
                                    let session = media::run(signal, address, adapter, target, protocol, candidates, signals);
                                    tokio::pin!(session);
                                    let result = loop {
                                        tokio::select! {
                                            result = &mut session => break result,
                                            Some(signal) = events.recv() => {
                                                if outbound.send((join, signal)).await.is_err() {
                                                    break Ok(());
                                                }
                                            }
                                        }
                                    };
                                    (join, result)
                                });
                                active.insert(join, (input, task));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    };
    drop(socket);
    sessions.shutdown().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
        sync::{Notify, oneshot},
        time::timeout,
    };

    #[test]
    fn reliable_copy_is_seen_once_and_discovery_cannot_downgrade_version() {
        let peer = Peer {
            id: 1234,
            address: "127.0.0.1:54321".parse().unwrap(),
        };
        let now = Instant::now();
        let reliable =
            wire::open_packet(&wire::build_reliable(peer.id, 9, 1, 2, "Ping").unwrap()).unwrap();
        let mut state = Signaling::default();
        let id = MessageId {
            peer,
            nonce: reliable.nonce,
            sequence: reliable.sequence,
        };
        assert!(state.observe(peer, &reliable, now));
        assert!(state.first_copy(id, now));
        assert!(!state.first_copy(id, now));

        let mut legacy = wire::open_packet(&wire::build_request(peer.id).unwrap()).unwrap();
        legacy.version = 0;
        assert!(!state.observe(peer, &legacy, now));
        assert_eq!(state.peers[&peer].0, 1);
        assert!(state.first_copy(MessageId { nonce: 2, ..id }, now));
    }

    #[tokio::test]
    async fn discovers_acknowledges_retransmits_withdraws_and_rebinds() {
        let http = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = http.local_addr().unwrap().to_string().parse().unwrap();
        let upstream_available = Arc::new(AtomicBool::new(true));
        let fail_next_request = Arc::new(AtomicBool::new(false));
        let failed_request = Arc::new(Notify::new());
        let upstream_task = tokio::spawn({
            let available = upstream_available.clone();
            let fail_next_request = fail_next_request.clone();
            let failed_request = failed_request.clone();
            async move {
                while let Ok((mut request, _)) = http.accept().await {
                    if !matches!(request.read_u8().await, Ok(b'G')) {
                        continue;
                    }
                    // Consume request headers before closing the connection.
                    let mut bytes = Vec::new();
                    while !bytes.ends_with(b"\r\n\r\n") {
                        bytes.push(request.read_u8().await.unwrap());
                    }
                    let fail_once = fail_next_request.swap(false, Ordering::Relaxed);
                    let body = if available.load(Ordering::Relaxed) && !fail_once {
                        r#"{"name":"Example","version":"26.70","protocol":2259,"players":1,"maxPlayers":8}"#
                    } else {
                        "{}"
                    };
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = request.write_all(response.as_bytes()).await;
                    if fail_once {
                        failed_request.notify_one();
                    }
                }
            }
        });
        let socket = lan::bind(0, None).unwrap();
        let port = socket.local_addr().unwrap().port();
        let listener = SocketAddr::from(([127, 0, 0, 1], port));
        let (ready, mut read_ready) = watch::channel(Availability::default());
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(serve_until(
            socket,
            target,
            None,
            ready,
            async {
                let _ = stopped.await;
            },
            Duration::from_millis(50),
        ));
        timeout(
            Duration::from_secs(5),
            read_ready.wait_for(|state| state.advertised),
        )
        .await
        .unwrap()
        .unwrap();

        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut buffer = [0; 2048];
        let request = wire::build_request(1234).unwrap();
        client.send_to(&request, listener).await.unwrap();
        let (size, _) = timeout(Duration::from_secs(1), client.recv_from(&mut buffer))
            .await
            .unwrap()
            .unwrap();
        let response = wire::open_packet(&buffer[..size]).unwrap();
        assert_eq!(response.kind, PacketKind::Response);
        let reliable = wire::build_reliable(1234, response.sender, 10, 11, "Ping").unwrap();
        for _ in 0..2 {
            client.send_to(&reliable, listener).await.unwrap();
            let (size, _) = timeout(Duration::from_secs(1), client.recv_from(&mut buffer))
                .await
                .unwrap()
                .unwrap();
            let ack = wire::open_packet(&buffer[..size]).unwrap();
            assert_eq!(
                (ack.kind, ack.recipient, ack.nonce, ack.sequence),
                (PacketKind::Ack, 1234, 10, 11)
            );
        }

        fail_next_request.store(true, Ordering::Relaxed);
        timeout(Duration::from_secs(1), failed_request.notified())
            .await
            .unwrap();
        assert!(
            timeout(Duration::from_millis(200), read_ready.changed())
                .await
                .is_err(),
            "a single failed refresh must not withdraw the listing"
        );
        client.send_to(&request, listener).await.unwrap();
        let (size, _) = timeout(Duration::from_secs(1), client.recv_from(&mut buffer))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            wire::open_packet(&buffer[..size]).unwrap().kind,
            PacketKind::Response
        );

        upstream_available.store(false, Ordering::Relaxed);
        timeout(
            Duration::from_secs(5),
            read_ready.wait_for(|state| !state.advertised),
        )
        .await
        .unwrap()
        .unwrap();
        client.send_to(&request, listener).await.unwrap();
        assert!(
            timeout(Duration::from_millis(150), client.recv_from(&mut buffer))
                .await
                .is_err()
        );
        upstream_available.store(true, Ordering::Relaxed);
        timeout(
            Duration::from_secs(5),
            read_ready.wait_for(|state| state.advertised),
        )
        .await
        .unwrap()
        .unwrap();
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        lan::bind(port, None).unwrap();
        upstream_task.abort();
    }

    async fn recv_discovery(socket: &UdpSocket, wait: Duration) -> (Vec<u8>, DiscoveryPacket) {
        timeout(wait, async {
            let mut buffer = [0; 4096];
            loop {
                let (size, _) = socket.recv_from(&mut buffer).await.unwrap();
                if let Ok(packet) = wire::open_packet(&buffer[..size]) {
                    return (buffer[..size].to_vec(), packet);
                }
            }
        })
        .await
        .expect("timed out waiting for NetherNet UDP packet")
    }

    #[tokio::test]
    async fn answers_offer_with_reliable_signal_retry_until_ack_then_stops() {
        use nethernet::connection::{Connection, IceMode};
        use nethernet::session::Session;

        const CLIENT_ID: u64 = 0x1234;
        const CONNECTION_ID: u64 = 42;

        let http = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = http.local_addr().unwrap().to_string().parse().unwrap();
        let upstream_task = tokio::spawn(async move {
            while let Ok((mut request, _)) = http.accept().await {
                if !matches!(request.read_u8().await, Ok(b'G')) {
                    continue;
                }
                let mut bytes = Vec::new();
                while !bytes.ends_with(b"\r\n\r\n") {
                    bytes.push(request.read_u8().await.unwrap());
                }
                let body = r#"{"name":"Example","version":"26.70","protocol":2259,"players":1,"maxPlayers":8}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = request.write_all(response.as_bytes()).await;
            }
        });

        let socket = lan::bind(0, None).unwrap();
        let port = socket.local_addr().unwrap().port();
        let listener = SocketAddr::from(([127, 0, 0, 1], port));
        let (ready, mut read_ready) = watch::channel(Availability::default());
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(serve_until(
            socket,
            target,
            None,
            ready,
            async {
                let _ = stopped.await;
            },
            Duration::from_secs(30),
        ));
        timeout(
            Duration::from_secs(5),
            read_ready.wait_for(|state| state.advertised),
        )
        .await
        .unwrap()
        .unwrap();

        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client_addr = client.local_addr().unwrap();
        client
            .send_to(&wire::build_request(CLIENT_ID).unwrap(), listener)
            .await
            .unwrap();
        let (raw_response, response) = recv_discovery(&client, Duration::from_secs(1)).await;
        assert_eq!(response.kind, PacketKind::Response);
        assert_ne!(response.sender, CLIENT_ID);
        // The advertisement is an encrypted datagram, not a plaintext server-card blob.
        assert!(!raw_response.windows(7).any(|window| window == b"Example"));
        let world = response.sender;

        let (session, description) =
            Session::new(client_addr, true, std::time::Instant::now()).unwrap();
        let (_connection, mut offers) = Connection::connect(
            session,
            description,
            CONNECTION_ID,
            world.to_string(),
            IceMode::Full,
        );
        let offer = offers.remove(0);
        let offer_nonce = 0x55aa;
        let offer_sequence = 7;
        client
            .send_to(
                &wire::build_reliable(
                    CLIENT_ID,
                    world,
                    offer_nonce,
                    offer_sequence,
                    &offer.to_string(),
                )
                .unwrap(),
                listener,
            )
            .await
            .unwrap();

        // The listener acknowledges the reliable offer from the peer.
        let (_, ack) = recv_discovery(&client, Duration::from_secs(2)).await;
        assert_eq!(ack.kind, PacketKind::Ack);
        assert_eq!(ack.sender, world);
        assert_eq!(ack.recipient, CLIENT_ID);
        assert_eq!((ack.nonce, ack.sequence), (offer_nonce, offer_sequence));

        // PS4 26.70 LAN peers rely on reliable discovery version 1, signaling sequence starting
        // at 1, no public-HTTP identity in the answer SDP, short signaling text, and MTU-safe
        // datagrams (go-nethernet PR #82: https://github.com/df-mc/go-nethernet/pull/82;
        // short/fragmented LAN answer context: PR #79, https://github.com/df-mc/go-nethernet/pull/79).
        // These are PS4-observed LAN constraints assumed shared on this wire, not a PS5/Switch verification.
        assert_eq!(response.version, 1);
        // The media driver's answer travels back as a reliable signal addressed to the peer.
        let (first_answer_bytes, first_answer) =
            recv_discovery(&client, Duration::from_secs(3)).await;
        assert_eq!(first_answer.kind, PacketKind::Message);
        assert!(first_answer.reliable);
        assert_eq!(first_answer.sender, world);
        assert_eq!(first_answer.recipient, CLIENT_ID);
        assert_eq!(first_answer.version, 1);
        assert_eq!(first_answer.sequence, 1);
        let signal = Signal::from_string(&first_answer.data, CLIENT_ID.to_string()).unwrap();
        assert_eq!(signal.signal_type, SignalType::Answer);
        assert_eq!(signal.connection_id, CONNECTION_ID);
        assert_eq!(signal.network_id, CLIENT_ID.to_string());
        assert!(signal.data.contains("v=0"));
        assert!(signal.data.contains("m=application"));
        assert!(
            !signal.data.contains("a=identity"),
            "LAN answer must omit public-HTTP identity for PS4 26.70 compatibility"
        );
        assert!(
            first_answer.data.len() <= 1140,
            "PS4-compatible signaling text is {} bytes",
            first_answer.data.len()
        );
        // IPv4 + UDP header overhead is 28 bytes; keep the datagram within a conservative 1280 MTU.
        assert!(
            first_answer_bytes.len() + 28 <= 1280,
            "NetherNet signaling datagram with UDP/IP overhead exceeds 1280 bytes: {}",
            first_answer_bytes.len() + 28
        );

        // Without an acknowledgement the listener retransmits the identical datagram.
        let (retry_bytes, retry) = recv_discovery(&client, Duration::from_secs(2)).await;
        assert_eq!(retry.kind, PacketKind::Message);
        assert!(retry.reliable);
        assert_eq!(retry.sender, world);
        assert_eq!(retry.recipient, CLIENT_ID);
        assert_eq!(
            (retry.nonce, retry.sequence),
            (first_answer.nonce, first_answer.sequence)
        );
        assert_eq!(retry.data, first_answer.data);
        assert_eq!(retry_bytes, first_answer_bytes);

        client
            .send_to(
                &wire::build_ack(CLIENT_ID, world, retry.nonce, retry.sequence).unwrap(),
                listener,
            )
            .await
            .unwrap();

        // After the acknowledgement no further copy of that signal is retried.
        let unexpected_retry = timeout(Duration::from_millis(450), async {
            let mut buffer = [0; 4096];
            loop {
                let (size, _) = client.recv_from(&mut buffer).await.unwrap();
                let Ok(packet) = wire::open_packet(&buffer[..size]) else {
                    continue;
                };
                if packet.kind == PacketKind::Message
                    && packet.reliable
                    && packet.sequence == retry.sequence
                {
                    return packet;
                }
            }
        })
        .await;
        assert!(
            unexpected_retry.is_err(),
            "listener retried an acknowledged signal: {:?}",
            unexpected_retry.unwrap()
        );

        stop.send(()).unwrap();
        timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        lan::bind(port, None).unwrap();
        upstream_task.abort();
    }

    #[tokio::test]
    async fn signaling_retries_unacknowledged_reliable_packet_until_exhausted() {
        const WORLD: u64 = 0xfeed_face_u64;
        const PEER_ID: u64 = 0x1234;
        const NONCE: u64 = 0x99aa;

        // Pin the observed cadence independently of the implementation's retry table.
        assert_eq!(RETRY_DELAYS_MS, [100, 200, 400, 500, 500, 500, 500]);
        let server_socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let peer_socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let peer = Peer {
            id: PEER_ID,
            address: peer_socket.local_addr().unwrap(),
        };
        let now = Instant::now();
        let request = wire::open_packet(&wire::build_request(PEER_ID).unwrap()).unwrap();
        let mut state = Signaling::default();
        assert!(state.observe(peer, &request, now));

        let signal = Signal::answer(77, "v=0\r\n".to_owned(), PEER_ID.to_string());
        let before_send = Instant::now();
        state
            .send(&server_socket, WORLD, NONCE, peer, &signal)
            .await
            .unwrap();
        let after_send = Instant::now();

        // The first retry is scheduled exactly one configured interval after the initial send.
        let initial = state.pending.values().next().unwrap();
        assert_eq!(initial.attempts, 0);
        assert!(initial.next >= before_send + Duration::from_millis(RETRY_DELAYS_MS[0]));
        assert!(initial.next <= after_send + Duration::from_millis(RETRY_DELAYS_MS[0]));

        let mut buffer = [0; 2048];
        let (size, from) = timeout(Duration::from_secs(1), peer_socket.recv_from(&mut buffer))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(from.port(), server_socket.local_addr().unwrap().port());
        let first_bytes = buffer[..size].to_vec();
        let packet = wire::open_packet(&first_bytes).unwrap();
        assert_eq!(packet.kind, PacketKind::Message);
        assert!(packet.reliable);
        assert_eq!(packet.sender, WORLD);
        assert_eq!(packet.recipient, PEER_ID);
        assert_eq!(packet.nonce, NONCE);
        let parsed = Signal::from_string(&packet.data, PEER_ID.to_string()).unwrap();
        assert_eq!(parsed.signal_type, SignalType::Answer);
        assert_eq!(parsed.connection_id, 77);
        let sequence = packet.sequence;

        // One initial transmission plus every configured retry, each at its exact deadline and
        // byte-identical, with no premature sends when ticking just before the deadline.
        for attempt in 0..RETRY_DELAYS_MS.len() {
            let (deadline, attempts) = {
                let pending = state.pending.values().next().expect("pending retry");
                (pending.next, pending.attempts)
            };
            assert_eq!(attempts, attempt);

            state
                .tick(&server_socket, deadline - Duration::from_nanos(1))
                .await;
            let premature = peer_socket.try_recv_from(&mut buffer);
            assert!(
                matches!(premature, Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock),
                "premature retry before deadline {deadline:?}: {premature:?}"
            );

            state.tick(&server_socket, deadline).await;
            let (size, _) = timeout(Duration::from_secs(1), peer_socket.recv_from(&mut buffer))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(&buffer[..size], first_bytes.as_slice());
            assert_eq!(
                wire::open_packet(&buffer[..size]).unwrap().sequence,
                sequence
            );
            if let Some(next_delay) = RETRY_DELAYS_MS.get(attempt + 1) {
                let next = state.pending.values().next().unwrap();
                assert_eq!(next.attempts, attempt + 1);
                assert_eq!(next.next, deadline + Duration::from_millis(*next_delay));
            }
        }

        // The next tick drops the exhausted packet without transmitting again.
        assert_eq!(state.pending.len(), 1);
        let last_deadline = state.pending.values().next().unwrap().next;
        assert_eq!(
            state.pending.values().next().unwrap().attempts,
            RETRY_DELAYS_MS.len()
        );
        state.tick(&server_socket, last_deadline).await;
        assert!(state.pending.is_empty());
        let after_exhaustion = peer_socket.try_recv_from(&mut buffer);
        assert!(
            matches!(after_exhaustion, Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock),
            "signaling sent after retry exhaustion: {after_exhaustion:?}"
        );
    }
}
