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
}
