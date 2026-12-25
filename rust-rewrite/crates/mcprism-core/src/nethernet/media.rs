// Sans-io NetherNet media driver: one local WebRTC session per accepted LAN offer.
// Discovery/signaling framing and socket ownership belong to the discovery orchestrator;
// this module only consumes the offer/candidate signals, owns the per-session media UDP
// socket, runs the Bedrock join-to-Transfer sequence, and drains the session after Transfer.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, anyhow, bail, ensure};
use bytes::Bytes;
use nethernet::admission::OfferPolicy;
use nethernet::connection::{ConnectionInput, IceMode};
use nethernet::protocol::constants::MAX_DATAGRAM_SIZE;
use nethernet::protocol::{Signal, SignalType};
use nethernet::sans::Sans;
use nethernet::session::{Channel, SessionEvent, SessionOutput};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

use crate::Target;
use crate::bedrock::{self, MAX_BATCH_SIZE, POST_TRANSFER_GRACE, PacketTransport, SESSION_TIMEOUT};
use crate::lan::Adapter;

const ESTABLISH_TIMEOUT: Duration = Duration::from_secs(15);
const SESSION_ESTABLISH_TIMEOUT: Duration = Duration::from_secs(14);
const SIGNAL_SEND_TIMEOUT: Duration = Duration::from_secs(2);
const UDP_SEND_TIMEOUT: Duration = Duration::from_secs(2);
const TRANSFER_QUEUE_CAPACITY: usize = 8;
const MAX_SCHEDULE_WAIT: Duration = Duration::from_secs(1);
const TRANSFER_DEADLINE_MARGIN: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Establishing,
    Transfer,
    Draining,
}

/// Complete Bedrock batches exchanged over the reliable NetherNet data channel.
struct BatchStream {
    incoming: mpsc::Receiver<Vec<u8>>,
    outgoing: mpsc::Sender<Vec<u8>>,
}

impl PacketTransport for BatchStream {
    async fn read_packet(&mut self) -> Result<Vec<u8>> {
        self.incoming
            .recv()
            .await
            .context("NetherNet reliable channel closed")
    }

    async fn write_packet(&mut self, packet: &[u8]) -> Result<()> {
        ensure!(
            packet.len() <= MAX_BATCH_SIZE,
            "Bedrock batch exceeds size limit"
        );
        self.outgoing
            .send(packet.to_vec())
            .await
            .map_err(|_| anyhow!("NetherNet reliable send queue closed"))
    }
}

enum Next {
    Media(std::io::Result<(usize, SocketAddr)>),
    Candidate(Option<Signal>),
    Outbound(Option<Vec<u8>>),
    Transfer(Result<()>),
    Wake,
}

pub(super) async fn run(
    offer: nethernet::protocol::Signal,
    peer: SocketAddr,
    adapter: Option<Adapter>,
    target: Target,
    protocol: u32,
    mut candidates: mpsc::Receiver<Signal>,
    signals: mpsc::Sender<Signal>,
) -> Result<()> {
    let connection_id = offer.connection_id;
    let network_id = offer.network_id.clone();

    let local_ip = select_local_ipv4(peer, adapter.as_ref())?;
    let socket = UdpSocket::bind(SocketAddrV4::new(local_ip, 0))
        .await
        .with_context(|| format!("Bind NetherNet media socket on {local_ip}"))?;
    let local_addr = socket
        .local_addr()
        .context("Read NetherNet media socket address")?;
    ensure!(
        local_addr.is_ipv4() && !local_addr.ip().is_unspecified(),
        "NetherNet media socket did not bind a concrete IPv4 address"
    );
    tracing::debug!(local = %local_addr, "NetherNet media phase: socket bound");

    let policy = OfferPolicy::new(IceMode::Full)
        .with_inferred_peer_candidates(true)
        .with_establish_deadline(SESSION_ESTABLISH_TIMEOUT);
    let admitted = policy
        .admit(&offer, Some(peer), SystemTime::now())
        .context("Admit NetherNet offer")?;
    let answer = admitted
        .answer(local_addr, Instant::now())
        .context("Create NetherNet answer")?;
    let mut connection = answer.connection;
    for signal in answer.signals {
        tokio::time::timeout(SIGNAL_SEND_TIMEOUT, signals.send(signal))
            .await
            .map_err(|_| anyhow!("Timed out sending NetherNet signaling"))?
            .map_err(|_| anyhow!("NetherNet signaling channel closed"))?;
    }
    tracing::debug!("NetherNet media phase: answer signaled");

    let mut phase = Phase::Establishing;
    let mut phase_deadline = Some(Instant::now() + ESTABLISH_TIMEOUT);
    let mut session_wake = Some(Instant::now());

    let (incoming_tx, incoming_rx) = mpsc::channel::<Vec<u8>>(TRANSFER_QUEUE_CAPACITY);
    let (outgoing_tx, mut outgoing_rx) = mpsc::channel::<Vec<u8>>(TRANSFER_QUEUE_CAPACITY);
    let mut outgoing_open = true;
    let mut candidates_open = true;
    let mut transfer_done = false;
    let transfer = async move {
        let mut stream = BatchStream {
            incoming: incoming_rx,
            outgoing: outgoing_tx,
        };
        bedrock::transfer(&mut stream, target.host(), target.port(), protocol).await
    };
    tokio::pin!(transfer);

    let mut buffer = vec![0u8; MAX_DATAGRAM_SIZE];

    loop {
        let now = Instant::now();
        if phase_deadline.is_some_and(|deadline| now >= deadline) {
            match phase {
                Phase::Establishing => bail!("NetherNet negotiation timed out"),
                Phase::Transfer => bail!("NetherNet transfer timed out"),
                Phase::Draining => {
                    tracing::debug!("NetherNet media phase: post-transfer drain complete");
                    return Ok(());
                }
            }
        }

        let next_wake = match (session_wake, phase_deadline) {
            (Some(session), Some(phase)) => Some(session.min(phase)),
            (session, phase) => session.or(phase),
        };

        let next = tokio::select! {
            result = &mut transfer, if phase == Phase::Transfer && !transfer_done => Next::Transfer(result),
            received = outgoing_rx.recv(), if outgoing_open => Next::Outbound(received),
            received = candidates.recv(), if candidates_open => Next::Candidate(received),
            received = socket.recv_from(&mut buffer) => Next::Media(received),
            _ = tokio::time::sleep_until(tokio::time::Instant::from_std(
                next_wake.unwrap_or_else(Instant::now),
            )), if next_wake.is_some() => Next::Wake,
        };

        match next {
            Next::Media(Ok((size, address))) => {
                ensure!(
                    size <= MAX_DATAGRAM_SIZE,
                    "NetherNet media datagram exceeds size limit"
                );
                let packet = buffer[..size].to_vec().into_boxed_slice();
                if connection
                    .handle(ConnectionInput::Packet(packet, address, Instant::now()))
                    .is_err()
                {
                    tracing::debug!("NetherNet media phase: ignored media packet error");
                }
            }
            Next::Media(Err(error)) => {
                if error.kind() == std::io::ErrorKind::ConnectionReset {
                    // Windows can report ICMP unreachable for a closed peer UDP socket.
                } else if phase == Phase::Draining {
                    tracing::debug!("NetherNet media phase: media receive stopped during drain");
                } else {
                    return Err(error).context("Receive NetherNet media packet");
                }
            }
            Next::Candidate(Some(signal)) => {
                if signal.connection_id == connection_id && signal.network_id == network_id {
                    match signal.signal_type {
                        SignalType::Candidate => {
                            if connection
                                .handle(ConnectionInput::Signal(signal, Instant::now()))
                                .is_err()
                            {
                                tracing::debug!(
                                    "NetherNet media phase: ignored candidate signal error"
                                );
                            }
                        }
                        SignalType::Error => {
                            bail!("NetherNet peer signaled a connection error");
                        }
                        SignalType::Offer | SignalType::Answer => {}
                    }
                }
            }
            Next::Candidate(None) => {
                candidates_open = false;
            }
            Next::Outbound(Some(batch)) => {
                if phase == Phase::Transfer {
                    ensure!(
                        batch.len() <= MAX_BATCH_SIZE,
                        "NetherNet reliable batch exceeds size limit"
                    );
                    connection
                        .handle(ConnectionInput::Send(
                            Channel::Reliable,
                            Bytes::from(batch),
                            Instant::now(),
                        ))
                        .context("Queue NetherNet reliable batch")?;
                }
            }
            Next::Outbound(None) => {
                outgoing_open = false;
            }
            Next::Transfer(result) => {
                result.context("NetherNet Bedrock transfer")?;
                transfer_done = true;
            }
            Next::Wake => {
                let now = Instant::now();
                if session_wake.is_some_and(|deadline| now >= deadline) {
                    session_wake = None;
                    if connection.handle(ConnectionInput::Timeout(now)).is_err() {
                        if phase == Phase::Draining {
                            tracing::debug!(
                                "NetherNet media phase: session timer stopped during drain"
                            );
                        } else {
                            return Err(anyhow!("NetherNet session timer failed"));
                        }
                    }
                }
            }
        }

        if transfer_done && !outgoing_open && phase == Phase::Transfer {
            phase = Phase::Draining;
            phase_deadline = Some(Instant::now() + POST_TRANSFER_GRACE);
            tracing::debug!("NetherNet media phase: Transfer sent, draining");
        }

        let mut became_ready = false;
        let mut failed = false;
        while let Some(output) = connection.poll() {
            match output {
                SessionOutput::Send(data, to) => {
                    ensure!(
                        data.len() <= MAX_DATAGRAM_SIZE,
                        "NetherNet media send exceeds size limit"
                    );
                    match tokio::time::timeout(UDP_SEND_TIMEOUT, socket.send_to(&data, to)).await {
                        Ok(Ok(_)) => {}
                        Ok(Err(_error)) if phase == Phase::Draining => {
                            tracing::debug!(
                                "NetherNet media phase: media send stopped during drain"
                            );
                        }
                        Ok(Err(error)) => {
                            return Err(error).context("Send NetherNet media datagram");
                        }
                        Err(_) if phase == Phase::Draining => {
                            tracing::debug!("NetherNet media phase: media send timed out in drain");
                        }
                        Err(_) => bail!("NetherNet media send timed out"),
                    }
                }
                SessionOutput::Event(SessionEvent::Ready) => {
                    if phase == Phase::Establishing {
                        became_ready = true;
                    }
                }
                SessionOutput::Event(SessionEvent::Failed) => {
                    failed = true;
                }
                SessionOutput::Message(Channel::Reliable, data) => {
                    if transfer_done {
                        continue;
                    }
                    ensure!(
                        data.len() <= MAX_BATCH_SIZE,
                        "NetherNet reliable message exceeds size limit"
                    );
                    incoming_tx
                        .try_send(data)
                        .map_err(|_| anyhow!("NetherNet reliable input queue exceeded"))?;
                }
                SessionOutput::Message(Channel::Unreliable, _data) => {}
                SessionOutput::Wait(wait) => {
                    session_wake = Some(Instant::now() + wait.min(MAX_SCHEDULE_WAIT));
                }
            }
        }

        if became_ready && phase == Phase::Establishing {
            phase = Phase::Transfer;
            phase_deadline = Some(Instant::now() + SESSION_TIMEOUT + TRANSFER_DEADLINE_MARGIN);
            tracing::debug!("NetherNet media phase: transport ready");
        }

        if failed {
            if phase == Phase::Draining {
                tracing::debug!("NetherNet media phase: session closed during drain");
            } else {
                bail!("NetherNet session transport failed");
            }
        }
    }
}

fn select_local_ipv4(peer: SocketAddr, adapter: Option<&Adapter>) -> Result<Ipv4Addr> {
    if let Some(adapter) = adapter {
        ensure!(
            !adapter.address.is_unspecified(),
            "NetherNet adapter address is unspecified"
        );
        return Ok(adapter.address);
    }

    ensure!(peer.is_ipv4(), "NetherNet peer is not IPv4");
    let probe = std::net::UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0))
        .context("Open NetherNet route probe socket")?;
    probe
        .connect(peer)
        .context("Select NetherNet local IPv4 route")?;
    let local = probe
        .local_addr()
        .context("Read NetherNet route probe address")?;
    match local.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() => Ok(ip),
        _ => bail!("NetherNet route probe did not select an IPv4 address"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nethernet::{connection::Connection, session::Session};

    #[tokio::test]
    async fn negotiated_data_channel_carries_bedrock_transfer() -> Result<()> {
        let client = UdpSocket::bind("127.0.0.1:0").await?;
        let client_addr = client.local_addr()?;
        let (session, description) = Session::new(client_addr, true, Instant::now())?;
        let (mut connection, mut offers) =
            Connection::connect(session, description, 42, "server".to_owned(), IceMode::Full);
        let mut offer = offers.remove(0);
        offer.network_id = "client".to_owned();
        let (_input, candidates) = mpsc::channel(1);
        let (signals, mut result) = mpsc::channel(1);
        let host = tokio::spawn(run(
            offer,
            client_addr,
            None,
            "bedrock.example.com".parse()?,
            2259,
            candidates,
            signals,
        ));
        let test = tokio::time::timeout(Duration::from_secs(12), async {
            let mut answer = result.recv().await.context("Missing WebRTC answer")?;
            assert_eq!(answer.signal_type, SignalType::Answer);
            answer.network_id = "server".to_owned();
            connection.handle(ConnectionInput::Signal(answer, Instant::now()))?;
            let mut buffer = vec![0; MAX_DATAGRAM_SIZE];
            let mut wake = Duration::ZERO;
            let mut stage = 0;
            loop {
                while let Some(output) = connection.poll() {
                    match output {
                        SessionOutput::Send(packet, addr) => { client.send_to(&packet, addr).await?; }
                        SessionOutput::Wait(duration) => wake = duration,
                        SessionOutput::Event(SessionEvent::Ready) => connection.handle(ConnectionInput::Send(
                            Channel::Reliable, Bytes::from_static(&[6, 0xc1, 1, 0, 0, 8, 0xd3]), Instant::now(),
                        ))?,
                        SessionOutput::Event(SessionEvent::Failed) => bail!("Synthetic WebRTC client failed"),
                        SessionOutput::Message(Channel::Reliable, batch) => {
                            let response: &[u8] = match stage {
                                0 => {
                                    assert_eq!(batch, [13, 0x8f, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
                                    &[0xff, 1, 1] // Login
                                }
                                1 => {
                                    assert_eq!(batch, [0xff, 5, 2, 0, 0, 0, 0]); // LoginSuccess
                                    &[]
                                }
                                2 => &[0xff, 2, 8, 2], // ResourcePackClientResponse: have all
                                3 => &[0xff, 2, 8, 3], // ResourcePackClientResponse: completed
                                4 => &[0xff, 1, 69], // RequestChunkRadius
                                5 => {
                                    assert!(batch.windows(6).any(|bytes| bytes == [5, 2, 0, 0, 0, 3])); // PlayerSpawn
                                    &[0xff, 1, 113] // SetLocalPlayerAsInitialised
                                }
                                6 => {
                                    let mut expected = vec![0xff, 26, 85, 19];
                                    expected.extend_from_slice(b"bedrock.example.com");
                                    expected.extend_from_slice(&[0xbc, 0x4a, 0, 0, 0]);
                                    assert_eq!(batch, expected);
                                    return Ok::<_, anyhow::Error>(());
                                }
                                _ => unreachable!(),
                            };
                            stage += 1;
                            if !response.is_empty() {
                                connection.handle(ConnectionInput::Send(
                                    Channel::Reliable, Bytes::from_static(response), Instant::now(),
                                ))?;
                            }
                        }
                        SessionOutput::Message(Channel::Unreliable, _) => {}
                    }
                }
                tokio::select! {
                    received = client.recv_from(&mut buffer) => {
                        let (size, addr) = received?;
                        connection.handle(ConnectionInput::Packet(buffer[..size].into(), addr, Instant::now()))?;
                    }
                    _ = tokio::time::sleep(wake) => connection.handle(ConnectionInput::Timeout(Instant::now()))?,
                }
            }
        }).await;
        host.abort();
        let _ = host.await;
        test.context("Synthetic WebRTC exchange timed out")?
    }
}
