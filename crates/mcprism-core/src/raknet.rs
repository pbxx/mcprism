use std::borrow::Cow;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::net::UdpSocket;
use tokio::sync::{Mutex, Notify, watch};
use tokio::task::JoinSet;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep_until};
use tracing::{debug, info};

use crate::Target;
use crate::lan::{self, Adapter};
use crate::{BEDROCK_PORT, NETHERNET_PORT};

/// Maximum number of simultaneous client endpoints per local RakNet socket.
pub const MAX_PEERS: usize = 256;
/// A client endpoint with no traffic for this long loses its upstream session.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(10);
/// Overall deadline for one Bedrock RakNet probe.
pub const PROBE_TIMEOUT: Duration = Duration::from_millis(3500);
const PROBE_RETRY_INTERVAL: Duration = Duration::from_secs(1);

/// RakNet magic bytes shared by unconnected ping and pong packets.
pub const RAKNET_MAGIC: [u8; 16] = [
    0x00, 0xff, 0xff, 0x00, 0xfe, 0xfe, 0xfe, 0xfe, 0xfd, 0xfd, 0xfd, 0xfd, 0x12, 0x34, 0x56, 0x78,
];

const PONG_ID: u8 = 0x1c;
const PING_ID: u8 = 0x01;
const PONG_LENGTH_OFFSET: usize = 33;
const PONG_STATUS_OFFSET: usize = PONG_LENGTH_OFFSET + 2;
const MAX_PONG_STATUS: usize = u16::MAX as usize - PONG_STATUS_OFFSET;
const PING_NONCE: [u8; 8] = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];

/// Metadata parsed from a valid Bedrock unconnected pong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RakNetStatus {
    pub name: String,
    pub version: String,
    pub protocol: u32,
    pub players: u32,
    pub max_players: u32,
}

#[derive(Clone, Copy)]
struct RelayOptions {
    idle: Duration,
    max_peers: usize,
}

impl Default for RelayOptions {
    fn default() -> Self {
        Self {
            idle: IDLE_TIMEOUT,
            max_peers: MAX_PEERS,
        }
    }
}

struct SessionEntry {
    socket: Arc<UdpSocket>,
    activity: Arc<StdMutex<Instant>>,
    notify: Arc<Notify>,
}

impl SessionEntry {
    fn touch(&self) {
        *self.activity.lock().unwrap() = Instant::now();
        self.notify.notify_one();
    }
}

type Sessions = Arc<Mutex<HashMap<SocketAddr, SessionEntry>>>;

/// A running legacy RakNet relay with both local sockets bound.
///
/// The relay owns its listener tasks and upstream sessions. Call
/// [`RakNetRelay::shutdown`] to stop and await cleanup before rebinding.
pub struct RakNetRelay {
    primary_port: u16,
    secondary_port: u16,
    shutdown: watch::Sender<bool>,
    tasks: JoinSet<Result<()>>,
}

impl RakNetRelay {
    /// The actual local primary port (normally [`BEDROCK_PORT`]).
    pub fn primary_port(&self) -> u16 {
        self.primary_port
    }

    /// The actual local secondary port, including an OS-assigned port when
    /// the requested secondary port was `0`.
    pub fn secondary_port(&self) -> u16 {
        self.secondary_port
    }

    /// Stop both listeners, abort upstream sessions, and await socket release.
    pub async fn shutdown(mut self) {
        let _ = self.shutdown.send(true);
        while let Some(result) = self.tasks.join_next().await {
            match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => debug!(%error, "RakNet listener stopped during shutdown"),
                Err(error) if error.is_cancelled() => {}
                Err(error) => debug!(%error, "RakNet listener task failed during shutdown"),
            }
        }
    }

    /// Wait for either listener to exit. On failure, stop the other listener
    /// and release both sockets before returning the error.
    pub async fn wait(self) -> Result<()> {
        self.wait_until(std::future::pending()).await
    }

    pub async fn wait_until(mut self, stop: impl std::future::Future<Output = ()>) -> Result<()> {
        let first = tokio::select! {
            result = self.tasks.join_next() => result,
            () = stop => None,
        };
        let _ = self.shutdown.send(true);
        while let Some(result) = self.tasks.join_next().await {
            match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => debug!(%error, "RakNet listener stopped after failure"),
                Err(error) if error.is_cancelled() => {}
                Err(error) => debug!(%error, "RakNet listener task failed after failure"),
            }
        }
        match first {
            Some(Ok(result)) => result,
            Some(Err(error)) => Err(error).context("RakNet listener task failed"),
            None => Ok(()),
        }
    }
}

/// Validate a requested secondary RakNet port.
///
/// `0` means OS-assigned and is valid. The primary Bedrock port and the
/// NetherNet discovery port are reserved.
pub fn validate_secondary_port(port: u16) -> Result<()> {
    if port == BEDROCK_PORT || port == NETHERNET_PORT {
        bail!("invalid secondary RakNet port: {port}");
    }
    Ok(())
}

/// Probe an upstream for a valid Bedrock unconnected pong.
pub async fn probe(target: &Target) -> Result<RakNetStatus> {
    let host = target.host().to_owned();
    let port = target.port();
    tokio::time::timeout(PROBE_TIMEOUT, probe_addr(&host, port))
        .await
        .map_err(|_| anyhow::anyhow!("upstream did not answer a RakNet query"))?
}

/// Probe the upstream, then bind both sockets using the inclusive secondary range.
pub async fn start_in_range(
    target: &Target,
    [low, high]: [u16; 2],
    adapter: Option<&Adapter>,
) -> Result<RakNetRelay> {
    anyhow::ensure!(low <= high, "Invalid secondary RakNet port range");
    if low == high {
        validate_secondary_port(low)?;
    }
    let upstream = tokio::time::timeout(PROBE_TIMEOUT, async {
        let upstream = resolve_ipv4(target.host(), target.port()).await?;
        probe_socket(upstream).await?;
        Ok::<_, anyhow::Error>(upstream)
    })
    .await
    .context("Upstream did not answer a RakNet query")??;
    bind_relay(upstream, [low, high], adapter, RelayOptions::default())
}

/// Rewrite the advertised IPv4 port in a Bedrock pong to the local port that
/// answered the client. Malformed, non-Bedrock, or oversized pongs are
/// returned unchanged.
pub fn rewrite_pong(packet: &[u8], port: u16) -> Cow<'_, [u8]> {
    if packet.len() < PONG_STATUS_OFFSET || packet[0] != PONG_ID || packet[17..33] != RAKNET_MAGIC {
        return Cow::Borrowed(packet);
    }
    let declared =
        u16::from_be_bytes([packet[PONG_LENGTH_OFFSET], packet[PONG_LENGTH_OFFSET + 1]]) as usize;
    if declared != packet.len() - PONG_STATUS_OFFSET {
        return Cow::Borrowed(packet);
    }

    let status = &packet[PONG_STATUS_OFFSET..];
    let fields: Vec<&[u8]> = status.split(|&byte| byte == b';').collect();
    if fields.len() <= 10 || fields[0] != b"MCPE" {
        return Cow::Borrowed(packet);
    }

    let port = port.to_string();
    let status_len = status.len() - fields[10].len() + port.len();
    if status_len > MAX_PONG_STATUS {
        return Cow::Borrowed(packet);
    }

    let mut reply = Vec::with_capacity(PONG_STATUS_OFFSET + status_len);
    reply.extend_from_slice(&packet[..PONG_LENGTH_OFFSET]);
    reply.extend_from_slice(&(status_len as u16).to_be_bytes());
    for (index, field) in fields.iter().enumerate() {
        if index > 0 {
            reply.push(b';');
        }
        if index == 10 {
            reply.extend_from_slice(port.as_bytes());
        } else {
            reply.extend_from_slice(field);
        }
    }
    debug_assert_eq!(reply.len(), PONG_STATUS_OFFSET + status_len);
    Cow::Owned(reply)
}

async fn probe_addr(host: &str, port: u16) -> Result<RakNetStatus> {
    let upstream = resolve_ipv4(host, port).await?;
    probe_socket(upstream).await
}

async fn probe_socket(upstream: SocketAddr) -> Result<RakNetStatus> {
    let socket = lan::bind(0, None).context("could not bind RakNet probe socket")?;
    socket
        .connect(upstream)
        .await
        .with_context(|| format!("could not connect RakNet probe socket to {upstream}"))?;

    let mut ping = [0u8; 33];
    ping[0] = PING_ID;
    ping[1..9].copy_from_slice(&PING_NONCE);
    ping[9..25].copy_from_slice(&RAKNET_MAGIC);
    let mut attempts = interval(PROBE_RETRY_INTERVAL);
    attempts.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut buf = vec![0u8; 65535];
    loop {
        tokio::select! {
            _ = attempts.tick() => {
                socket.send(&ping).await.context("could not send RakNet query")?;
            }
            received = socket.recv(&mut buf) => {
                let received = received.context("RakNet query socket failed")?;
                if let Some(status) = parse_pong(&buf[..received]) {
                    return Ok(status);
                }
            }
        }
    }
}

fn parse_pong(packet: &[u8]) -> Option<RakNetStatus> {
    if packet.len() < PONG_STATUS_OFFSET || packet[0] != PONG_ID {
        return None;
    }
    if packet[1..9] != PING_NONCE {
        return None;
    }
    if packet[17..33] != RAKNET_MAGIC {
        return None;
    }
    let declared =
        u16::from_be_bytes([packet[PONG_LENGTH_OFFSET], packet[PONG_LENGTH_OFFSET + 1]]) as usize;
    if declared != packet.len() - PONG_STATUS_OFFSET {
        return None;
    }

    let status = std::str::from_utf8(&packet[PONG_STATUS_OFFSET..]).ok()?;
    let mut fields = status.split(';');
    if fields.next()? != "MCPE" {
        return None;
    }
    let name = fields.next()?.to_owned();
    let protocol = fields.next()?.parse().ok()?;
    let version = fields.next()?.to_owned();
    let players = fields.next()?.parse().ok()?;
    let max_players = fields.next()?.parse().ok()?;
    Some(RakNetStatus {
        name,
        version,
        protocol,
        players,
        max_players,
    })
}

async fn resolve_ipv4(host: &str, port: u16) -> Result<SocketAddr> {
    let mut addrs = tokio::net::lookup_host((host, port))
        .await
        .with_context(|| format!("could not resolve upstream {host}:{port}"))?;
    addrs
        .find(SocketAddr::is_ipv4)
        .with_context(|| format!("upstream {host}:{port} has no IPv4 address"))
}

#[cfg(test)]
async fn start_with_options(
    host: &str,
    port: u16,
    secondary_port: u16,
    adapter: Option<&Adapter>,
    options: RelayOptions,
) -> Result<RakNetRelay> {
    validate_secondary_port(secondary_port)?;
    let upstream = resolve_ipv4(host, port).await?;
    bind_relay(upstream, [secondary_port, secondary_port], adapter, options)
}

fn bind_relay(
    upstream: SocketAddr,
    [low, high]: [u16; 2],
    adapter: Option<&Adapter>,
    options: RelayOptions,
) -> Result<RakNetRelay> {
    let primary = lan::bind(BEDROCK_PORT, adapter)
        .with_context(|| format!("could not bind RakNet port {BEDROCK_PORT}"))?;
    let primary_addr = primary
        .local_addr()
        .context("could not inspect RakNet primary socket")?;

    let secondary = bind_in_range(low, high, adapter)?;
    let secondary_addr = match secondary.local_addr() {
        Ok(addr) => addr,
        Err(error) => {
            drop(primary);
            drop(secondary);
            return Err(anyhow::Error::new(error))
                .context("could not inspect secondary RakNet socket");
        }
    };

    let primary_port = primary_addr.port();
    let actual_secondary = secondary_addr.port();
    let (shutdown, shutdown_rx) = watch::channel(false);
    let mut tasks = JoinSet::new();
    tasks.spawn(forward_listener(
        primary,
        upstream,
        primary_port,
        options,
        shutdown_rx.clone(),
    ));
    tasks.spawn(forward_listener(
        secondary,
        upstream,
        actual_secondary,
        options,
        shutdown_rx,
    ));
    info!(
        primary = primary_port,
        secondary = %secondary_addr,
        "RakNet listening"
    );
    Ok(RakNetRelay {
        primary_port,
        secondary_port: actual_secondary,
        shutdown,
        tasks,
    })
}

fn bind_in_range(low: u16, high: u16, adapter: Option<&Adapter>) -> Result<UdpSocket> {
    let count = u32::from(high) - u32::from(low) + 1;
    let start = rand::random_range(0..count);
    let mut last_error = None;
    for step in 0..count {
        let port = (u32::from(low) + (start + step) % count) as u16;
        if validate_secondary_port(port).is_err() {
            continue;
        }
        match bind_secondary(port, adapter) {
            Ok(socket) => return Ok(socket),
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error
        .map(anyhow::Error::from)
        .unwrap_or_else(|| anyhow::anyhow!("range contains only reserved ports")))
    .with_context(|| format!("could not bind secondary RakNet port in {low}–{high}"))
}

fn bind_secondary(port: u16, adapter: Option<&Adapter>) -> std::io::Result<UdpSocket> {
    for _ in 0..16 {
        let socket = lan::bind(port, adapter)?;
        let actual = socket.local_addr()?.port();
        if actual != BEDROCK_PORT && actual != NETHERNET_PORT {
            return Ok(socket);
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AddrInUse,
        "OS assigned a reserved MCPrism port",
    ))
}

async fn connect_peer(upstream: SocketAddr) -> std::io::Result<UdpSocket> {
    let socket = lan::bind(0, None)?;
    socket.connect(upstream).await?;
    Ok(socket)
}

async fn forward_listener(
    socket: UdpSocket,
    upstream: SocketAddr,
    local_port: u16,
    options: RelayOptions,
    mut shutdown: watch::Receiver<bool>,
) -> Result<()> {
    let socket = Arc::new(socket);
    let sessions: Sessions = Arc::new(Mutex::new(HashMap::new()));
    let mut tasks = JoinSet::new();
    let mut buf = vec![0u8; 65535];

    let outcome = loop {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break Ok(());
                }
            }
            received = socket.recv_from(&mut buf) => {
                let (length, client) = match received {
                    Ok(received) => received,
                    Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => continue,
                    Err(error) => {
                        break Err(error).context("RakNet receive failed");
                    }
                };

                let peer = {
                    let mut entries = sessions.lock().await;
                    if let Some(entry) = entries.get(&client) {
                        entry.touch();
                        Some(entry.socket.clone())
                    } else if entries.len() < options.max_peers {
                        match connect_peer(upstream).await {
                            Ok(peer) => {
                                let peer = Arc::new(peer);
                                let activity = Arc::new(StdMutex::new(Instant::now()));
                                let notify = Arc::new(Notify::new());
                                entries.insert(client, SessionEntry {
                                    socket: peer.clone(),
                                    activity: activity.clone(),
                                    notify: notify.clone(),
                                });
                                tasks.spawn(run_session(
                                    peer.clone(),
                                    socket.clone(),
                                    client,
                                    local_port,
                                    options,
                                    sessions.clone(),
                                    activity,
                                    notify,
                                ));
                                Some(peer)
                            }
                            Err(error) => {
                                debug!(%error, "RakNet forwarding failed");
                                None
                            }
                        }
                    } else {
                        None
                    }
                };

                if let Some(peer) = peer {
                    match peer.send(&buf[..length]).await {
                        Ok(_) => {}
                        Err(error) => debug!(%error, "RakNet forwarding failed"),
                    }
                }
            }
        }
    };

    tasks.abort_all();
    while let Some(result) = tasks.join_next().await {
        match result {
            Err(error) if !error.is_cancelled() => debug!(%error, "RakNet session task failed"),
            _ => {}
        }
    }
    sessions.lock().await.clear();
    outcome
}

#[allow(clippy::too_many_arguments)]
async fn run_session(
    peer: Arc<UdpSocket>,
    listener: Arc<UdpSocket>,
    client: SocketAddr,
    local_port: u16,
    options: RelayOptions,
    sessions: Sessions,
    activity: Arc<StdMutex<Instant>>,
    notify: Arc<Notify>,
) {
    enum SessionEnd {
        UpstreamError,
        Idle,
    }

    let mut buf = vec![0u8; 65535];
    loop {
        let deadline = *activity.lock().unwrap() + options.idle;
        let end = tokio::select! {
            received = peer.recv(&mut buf) => {
                match received {
                    Ok(length) => {
                        let reply = rewrite_pong(&buf[..length], local_port);
                        if let Err(error) = listener.send_to(&reply, client).await {
                            debug!(%error, "RakNet forwarding failed");
                        }
                        None
                    }
                    Err(_) => Some(SessionEnd::UpstreamError),
                }
            }
            _ = notify.notified() => None,
            _ = sleep_until(deadline) => {
                if activity.lock().unwrap().elapsed() >= options.idle {
                    Some(SessionEnd::Idle)
                } else {
                    None
                }
            }
        };

        let Some(end) = end else {
            continue;
        };

        let mut sessions = sessions.lock().await;
        match sessions.get(&client) {
            Some(entry) if Arc::ptr_eq(&entry.activity, &activity) => {
                if matches!(end, SessionEnd::Idle)
                    && entry.activity.lock().unwrap().elapsed() < options.idle
                {
                    // Client traffic refreshed the session while we waited to remove it.
                    continue;
                }
                sessions.remove(&client);
            }
            _ => {}
        }
        break;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use tokio::time::{sleep, timeout};

    pub(crate) static PRIMARY_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn pong(status: &str) -> Vec<u8> {
        let mut packet = Vec::new();
        packet.push(PONG_ID);
        packet.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        packet.extend_from_slice(&[9, 10, 11, 12, 13, 14, 15, 16]);
        packet.extend_from_slice(&RAKNET_MAGIC);
        packet.extend_from_slice(&(status.len() as u16).to_be_bytes());
        packet.extend_from_slice(status.as_bytes());
        packet
    }

    pub(crate) fn pong_with_nonce(nonce: &[u8], status: &str) -> Vec<u8> {
        let mut packet = Vec::new();
        packet.push(PONG_ID);
        packet.extend_from_slice(nonce);
        packet.extend_from_slice(&[9, 10, 11, 12, 13, 14, 15, 16]);
        packet.extend_from_slice(&RAKNET_MAGIC);
        packet.extend_from_slice(&(status.len() as u16).to_be_bytes());
        packet.extend_from_slice(status.as_bytes());
        packet
    }

    fn fields(packet: &[u8]) -> Vec<String> {
        let length =
            u16::from_be_bytes([packet[PONG_LENGTH_OFFSET], packet[PONG_LENGTH_OFFSET + 1]])
                as usize;
        assert_eq!(length, packet.len() - PONG_STATUS_OFFSET);
        std::str::from_utf8(&packet[PONG_STATUS_OFFSET..])
            .unwrap()
            .split(';')
            .map(ToOwned::to_owned)
            .collect()
    }

    async fn recv_from(socket: &UdpSocket, duration: Duration) -> (Vec<u8>, SocketAddr) {
        let mut buf = vec![0u8; 65535];
        let (length, from) = timeout(duration, socket.recv_from(&mut buf))
            .await
            .expect("timed out waiting for UDP packet")
            .expect("UDP receive failed");
        (buf[..length].to_vec(), from)
    }

    #[test]
    fn rewrites_only_valid_bedrock_pongs() {
        let packet = pong("MCPE;Example;800;1.21.0;2;10;123;world;Survival;1;19132;19133");
        let rewritten = rewrite_pong(&packet, 49001);
        assert!(matches!(rewritten, Cow::Owned(_)));
        let original = fields(&packet);
        let updated = fields(&rewritten);
        assert_eq!(updated[10], "49001");
        for index in 0..original.len() {
            if index != 10 {
                assert_eq!(updated[index], original[index], "field {index}");
            }
        }

        let malformed: Vec<Vec<u8>> = vec![
            vec![PONG_ID; 34],
            {
                let mut packet = pong("MCPE;Example;800;1.21.0;2;10;123;world;Survival;1;19132;1");
                packet[0] = 0x1d;
                packet
            },
            {
                let mut packet = pong("MCPE;Example;800;1.21.0;2;10;123;world;Survival;1;19132;1");
                packet.push(0);
                packet
            },
            pong("MCPE;Example;800;1.21.0;2;10;123;world;Survival;1"),
            pong("MCEE;Example;800;1.21.0;2;10;123;world;Survival;1;19132;1"),
        ];
        for packet in malformed {
            let rewritten = rewrite_pong(&packet, 49001);
            assert_eq!(rewritten.as_ref(), packet.as_slice());
        }

        let mut parts: Vec<String> = vec![
            "MCPE".into(),
            String::new(),
            "800".into(),
            "1.21.0".into(),
            "0".into(),
            "0".into(),
            "1".into(),
            "world".into(),
            "Survival".into(),
            "1".into(),
            "1".into(),
            "19133".into(),
        ];
        let base_len = parts.join(";").len();
        parts[1] = "a".repeat(MAX_PONG_STATUS - base_len);
        let status = parts.join(";");
        assert_eq!(status.len(), MAX_PONG_STATUS);
        let packet = pong(&status);
        let rewritten = rewrite_pong(&packet, 65535);
        assert!(matches!(rewritten, Cow::Borrowed(_)));
        assert_eq!(rewritten.as_ref(), packet.as_slice());
    }

    #[tokio::test]
    async fn probes_valid_bedrock_pong_and_rejects_other_udp_replies() {
        let upstream = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let addr = upstream.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut buf = [0u8; 128];
            let _dropped = upstream.recv_from(&mut buf).await.unwrap();
            let (length, from) = upstream.recv_from(&mut buf).await.unwrap();
            assert_eq!(length, 33);
            assert_eq!(buf[0], PING_ID);
            assert_eq!(buf[1..9], PING_NONCE);
            assert_eq!(buf[9..25], RAKNET_MAGIC);

            let malformed = vec![PONG_ID; 12];
            upstream.send_to(&malformed, from).await.unwrap();
            let response = pong_with_nonce(
                &buf[1..9],
                "MCPE;Example;800;1.21.0;3;20;123;world;Survival;1;19132;19133",
            );
            upstream.send_to(&response, from).await.unwrap();
        });

        let status = timeout(Duration::from_secs(3), probe_addr("127.0.0.1", addr.port()))
            .await
            .unwrap()
            .unwrap();
        server.await.unwrap();
        assert_eq!(
            status,
            RakNetStatus {
                name: "Example".into(),
                version: "1.21.0".into(),
                protocol: 800,
                players: 3,
                max_players: 20,
            }
        );

        let java_upstream = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let java_addr = java_upstream.local_addr().unwrap();
        let java_server = tokio::spawn(async move {
            let mut buf = [0u8; 128];
            let (_, from) = java_upstream.recv_from(&mut buf).await.unwrap();
            java_upstream
                .send_to(b"\xff\x00\x01\x02", from)
                .await
                .unwrap();
        });
        let result = timeout(
            Duration::from_millis(150),
            probe_addr("127.0.0.1", java_addr.port()),
        )
        .await;
        assert!(
            result.is_err(),
            "invalid UDP replies must not satisfy a probe"
        );
        java_server.abort();
    }

    #[tokio::test]
    async fn busy_secondary_releases_primary() {
        let _guard = PRIMARY_LOCK.lock().await;
        let dummy = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.unwrap();
        let busy = dummy.local_addr().unwrap().port();
        assert_ne!(busy, BEDROCK_PORT);
        assert_ne!(busy, NETHERNET_PORT);

        let result = start_with_options("127.0.0.1", 9, busy, None, RelayOptions::default()).await;
        let error = match result {
            Ok(_) => panic!("secondary bind should fail while the port is busy"),
            Err(error) => error,
        };
        assert!(
            format!("{error:#}").contains("secondary RakNet port"),
            "unexpected error: {error:#}"
        );

        let primary = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, BEDROCK_PORT))
            .await
            .expect("primary port must be released after secondary failure");
        drop(primary);
        drop(dummy);
    }

    #[tokio::test]
    async fn validates_reserved_ports_and_accepts_os_assigned_secondary() {
        let _guard = PRIMARY_LOCK.lock().await;
        assert!(validate_secondary_port(BEDROCK_PORT).is_err());
        assert!(validate_secondary_port(NETHERNET_PORT).is_err());
        assert!(validate_secondary_port(0).is_ok());
        assert!(validate_secondary_port(49000).is_ok());

        for reserved in [BEDROCK_PORT, NETHERNET_PORT] {
            let result =
                start_with_options("127.0.0.1", 9, reserved, None, RelayOptions::default()).await;
            assert!(result.is_err(), "port {reserved} must be rejected");
        }

        let relay = start_with_options("127.0.0.1", 9, 0, None, RelayOptions::default())
            .await
            .unwrap();
        assert_eq!(relay.primary_port(), BEDROCK_PORT);
        let secondary = relay.secondary_port();
        assert_ne!(secondary, 0);
        assert_ne!(secondary, BEDROCK_PORT);
        assert_ne!(secondary, NETHERNET_PORT);
        relay.shutdown().await;

        let primary = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, BEDROCK_PORT))
            .await
            .expect("primary port must be released after shutdown");
        let secondary = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, secondary))
            .await
            .expect("secondary port must be released after shutdown");
        drop(primary);
        drop(secondary);
    }

    #[tokio::test]
    async fn concurrent_clients_keep_independent_sessions_per_local_socket() {
        let _guard = PRIMARY_LOCK.lock().await;
        let upstream = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let upstream_addr = upstream.local_addr().unwrap();
        let relay = start_with_options(
            "127.0.0.1",
            upstream_addr.port(),
            0,
            None,
            RelayOptions::default(),
        )
        .await
        .unwrap();
        let primary = SocketAddr::from((Ipv4Addr::LOCALHOST, relay.primary_port()));
        let secondary = SocketAddr::from((Ipv4Addr::LOCALHOST, relay.secondary_port()));

        let client_a = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let client_b = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let (a1, b1, a2) = tokio::join!(
            client_a.send_to(b"primary-a", primary),
            client_b.send_to(b"primary-b", primary),
            client_a.send_to(b"secondary-a", secondary),
        );
        a1.unwrap();
        b1.unwrap();
        a2.unwrap();

        let mut seen: HashMap<Vec<u8>, SocketAddr> = HashMap::new();
        for _ in 0..3 {
            let (payload, source) = recv_from(&upstream, Duration::from_secs(1)).await;
            assert!(seen.insert(payload, source).is_none());
        }
        let mut sources: Vec<SocketAddr> = seen.values().copied().collect();
        sources.sort();
        sources.dedup();
        assert_eq!(
            sources.len(),
            3,
            "each client/local socket needs its own upstream session"
        );

        for (payload, role) in [
            (b"primary-a".as_slice(), "primary-a"),
            (b"primary-b".as_slice(), "primary-b"),
            (b"secondary-a".as_slice(), "secondary-a"),
        ] {
            let source = *seen.get(payload).unwrap();
            let status = format!("MCPE;{role};800;1.21.0;1;10;1;world;Survival;1;19132;19133");
            upstream.send_to(&pong(&status), source).await.unwrap();
        }

        let expected_a = HashMap::from([
            ("primary-a", relay.primary_port()),
            ("secondary-a", relay.secondary_port()),
        ]);
        for _ in 0..2 {
            let (packet, from) = recv_from(&client_a, Duration::from_secs(1)).await;
            let status = fields(&packet);
            let local_port = *expected_a.get(status[1].as_str()).unwrap();
            assert_eq!(status[10], local_port.to_string());
            assert_eq!(from.port(), local_port);
        }
        let (packet, from) = recv_from(&client_b, Duration::from_secs(1)).await;
        let status = fields(&packet);
        assert_eq!(status[1], "primary-b");
        assert_eq!(status[10], relay.primary_port().to_string());
        assert_eq!(from.port(), relay.primary_port());

        relay.shutdown().await;
    }

    #[tokio::test]
    async fn idle_sessions_expire_and_are_refreshed_by_client_traffic() {
        let _guard = PRIMARY_LOCK.lock().await;
        let upstream = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let upstream_addr = upstream.local_addr().unwrap();
        let options = RelayOptions {
            idle: Duration::from_millis(500),
            max_peers: MAX_PEERS,
        };
        let relay = start_with_options("127.0.0.1", upstream_addr.port(), 0, None, options)
            .await
            .unwrap();
        let primary = SocketAddr::from((Ipv4Addr::LOCALHOST, relay.primary_port()));
        let client = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();

        client.send_to(b"one", primary).await.unwrap();
        let (_, first) = recv_from(&upstream, Duration::from_secs(1)).await;

        sleep(Duration::from_millis(250)).await;
        client.send_to(b"two", primary).await.unwrap();
        let (_, second) = recv_from(&upstream, Duration::from_secs(1)).await;
        assert_eq!(
            second, first,
            "client traffic should refresh the session deadline"
        );

        sleep(Duration::from_millis(750)).await;
        client.send_to(b"three", primary).await.unwrap();
        let (_, third) = recv_from(&upstream, Duration::from_secs(1)).await;
        assert_ne!(
            third, first,
            "idle session should have been closed and replaced"
        );

        relay.shutdown().await;
    }

    #[tokio::test]
    async fn enforces_per_listener_peer_cap() {
        let _guard = PRIMARY_LOCK.lock().await;
        let upstream = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let upstream_addr = upstream.local_addr().unwrap();
        let options = RelayOptions {
            idle: IDLE_TIMEOUT,
            max_peers: 2,
        };
        let relay = start_with_options("127.0.0.1", upstream_addr.port(), 0, None, options)
            .await
            .unwrap();
        let primary = SocketAddr::from((Ipv4Addr::LOCALHOST, relay.primary_port()));

        let clients: Vec<UdpSocket> = {
            let mut clients = Vec::new();
            for _ in 0..3 {
                clients.push(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap());
            }
            clients
        };
        clients[0].send_to(b"a", primary).await.unwrap();
        clients[1].send_to(b"b", primary).await.unwrap();
        let (first, _) = recv_from(&upstream, Duration::from_secs(1)).await;
        let (second, _) = recv_from(&upstream, Duration::from_secs(1)).await;
        assert_ne!(first, second);

        clients[2].send_to(b"c", primary).await.unwrap();
        let mut buf = [0u8; 16];
        assert!(
            timeout(Duration::from_millis(150), upstream.recv_from(&mut buf))
                .await
                .is_err(),
            "packet beyond the peer cap must not create an upstream session"
        );

        relay.shutdown().await;
    }
}
