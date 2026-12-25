use std::time::Duration;

use anyhow::Result;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;

use crate::lan::Adapter;
use crate::nethernet::{self, Availability};
use crate::profile::DEFAULT_PORT_RANGE;
use crate::raknet;
use crate::{NETHERNET_PORT, Target};

const RESTART_DELAY: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub target: Option<Target>,
    pub adapter: Option<Adapter>,
    pub range: [u16; 2],
    pub legacy: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            target: None,
            adapter: None,
            range: DEFAULT_PORT_RANGE,
            legacy: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransportState {
    /// Non-zero while an instance exists; zero means no listener is configured.
    pub instance: u64,
    pub ready: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListenerSnapshot {
    pub nethernet: TransportState,
    pub raknet: TransportState,
}

#[derive(Clone, Copy)]
enum Transport {
    Nethernet,
    Raknet,
}

struct TaskHandle {
    shutdown: oneshot::Sender<()>,
    join: JoinHandle<()>,
}

/// Serialized owner of both LAN listener tasks.
///
/// Methods take `&mut self`; the future desktop actor owns one supervisor and
/// calls them in order. Readiness and errors are published through a watch
/// snapshot updated only by tasks whose instance id still matches.
pub struct Supervisor {
    settings: Settings,
    nethernet_port: u16,
    next_instance: u64,
    snapshot_tx: watch::Sender<ListenerSnapshot>,
    nethernet: Option<TaskHandle>,
    raknet: Option<TaskHandle>,
}

impl Default for Supervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl Supervisor {
    pub fn new() -> Self {
        let (snapshot_tx, _snapshot_rx) = watch::channel(ListenerSnapshot::default());
        Self {
            settings: Settings::default(),
            nethernet_port: NETHERNET_PORT,
            next_instance: 1,
            snapshot_tx,
            nethernet: None,
            raknet: None,
        }
    }

    pub fn snapshot(&self) -> ListenerSnapshot {
        self.snapshot_tx.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<ListenerSnapshot> {
        self.snapshot_tx.subscribe()
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Apply a full settings snapshot.
    ///
    /// Target/adapter changes stop and await both listeners before spawning
    /// replacements. Legacy/range-only changes replace RakNet without touching
    /// NetherNet. No new listener is spawned for a disabled target.
    pub async fn apply(&mut self, settings: Settings) {
        let old = self.settings.clone();
        let endpoint_changed = old.target != settings.target || old.adapter != settings.adapter;
        let raknet_changed =
            endpoint_changed || old.range != settings.range || old.legacy != settings.legacy;

        if endpoint_changed {
            self.stop_nethernet().await;
            self.stop_raknet().await;
        } else if raknet_changed {
            self.stop_raknet().await;
        }

        self.settings = settings;

        let Some(target) = self.settings.target.clone() else {
            return;
        };
        if endpoint_changed {
            self.spawn(Transport::Nethernet, target.clone());
        }
        if raknet_changed && self.settings.legacy {
            self.spawn(Transport::Raknet, target);
        }
    }

    /// Restart enabled listeners that are not ready; ready listeners are untouched.
    pub async fn retry(&mut self) {
        let snapshot = self.snapshot();
        let retry_nethernet = self.settings.target.is_some() && !snapshot.nethernet.ready;
        let retry_raknet =
            self.settings.target.is_some() && self.settings.legacy && !snapshot.raknet.ready;

        if retry_nethernet {
            self.stop_nethernet().await;
        }
        if retry_raknet {
            self.stop_raknet().await;
        }

        let Some(target) = self.settings.target.clone() else {
            return;
        };
        if retry_nethernet {
            self.spawn(Transport::Nethernet, target.clone());
        }
        if retry_raknet {
            self.spawn(Transport::Raknet, target);
        }
    }

    /// Stop both listeners, cancelling probes and awaiting socket release.
    pub async fn shutdown(mut self) {
        self.stop_nethernet().await;
        self.stop_raknet().await;
        let _ = self.snapshot_tx.send_replace(ListenerSnapshot::default());
    }

    fn allocate_instance(&mut self) -> u64 {
        let instance = self.next_instance;
        self.next_instance = self.next_instance.wrapping_add(1);
        if self.next_instance == 0 {
            self.next_instance = 1;
        }
        instance
    }

    fn spawn(&mut self, transport: Transport, target: Target) {
        let instance = self.allocate_instance();
        set_instance(&self.snapshot_tx, transport, instance);
        let (shutdown, mut shutdown_rx) = oneshot::channel();
        let snapshot_tx = self.snapshot_tx.clone();
        let adapter = self.settings.adapter.clone();
        let range = self.settings.range;
        let nethernet_port = self.nethernet_port;
        let join = tokio::spawn(async move {
            loop {
                let result = match transport {
                    Transport::Nethernet => {
                        run_nethernet(
                            nethernet_port,
                            target.clone(),
                            adapter.clone(),
                            &snapshot_tx,
                            instance,
                            &mut shutdown_rx,
                        )
                        .await
                    }
                    Transport::Raknet => {
                        run_raknet(
                            &target,
                            adapter.as_ref(),
                            range,
                            &snapshot_tx,
                            instance,
                            &mut shutdown_rx,
                        )
                        .await
                    }
                };
                let Err(error) = result else { break };
                let message = format!("{error:#}");
                if update_transport(
                    &snapshot_tx,
                    transport,
                    instance,
                    false,
                    Some(message.clone()),
                ) {
                    let name = match transport {
                        Transport::Nethernet => "NetherNet",
                        Transport::Raknet => "RakNet",
                    };
                    tracing::warn!(transport = name, error = %message, "LAN listener unavailable; will retry");
                }
                tokio::select! {
                    biased;
                    _ = &mut shutdown_rx => break,
                    () = tokio::time::sleep(RESTART_DELAY) => {}
                }
            }
        });
        let task = match transport {
            Transport::Nethernet => &mut self.nethernet,
            Transport::Raknet => &mut self.raknet,
        };
        *task = Some(TaskHandle { shutdown, join });
    }

    async fn stop_nethernet(&mut self) {
        if let Some(task) = self.nethernet.take() {
            let _ = task.shutdown.send(());
            let _ = task.join.await;
        }
        clear_transport(&self.snapshot_tx, Transport::Nethernet);
    }

    async fn stop_raknet(&mut self) {
        if let Some(task) = self.raknet.take() {
            let _ = task.shutdown.send(());
            let _ = task.join.await;
        }
        clear_transport(&self.snapshot_tx, Transport::Raknet);
    }
}

async fn run_nethernet(
    port: u16,
    target: Target,
    adapter: Option<Adapter>,
    snapshot_tx: &watch::Sender<ListenerSnapshot>,
    instance: u64,
    shutdown: &mut oneshot::Receiver<()>,
) -> Result<()> {
    let (availability_tx, mut availability_rx) = watch::channel(Availability::default());
    let serve = nethernet::serve_on_port(port, target, adapter, availability_tx, async {
        let _ = shutdown.await;
    });
    tokio::pin!(serve);

    loop {
        tokio::select! {
            biased;
            result = &mut serve => return result,
            Ok(()) = availability_rx.changed() => {
                let availability = availability_rx.borrow_and_update().clone();
                update_nethernet(snapshot_tx, instance, &availability);
            }
        }
    }
}

async fn run_raknet(
    target: &Target,
    adapter: Option<&Adapter>,
    range: [u16; 2],
    snapshot_tx: &watch::Sender<ListenerSnapshot>,
    instance: u64,
    shutdown: &mut oneshot::Receiver<()>,
) -> Result<()> {
    let relay = tokio::select! {
        biased;
        _ = &mut *shutdown => return Ok(()),
        result = raknet::start_in_range(target, range, adapter) => result?,
    };
    update_transport(snapshot_tx, Transport::Raknet, instance, true, None);
    relay
        .wait_until(async {
            let _ = shutdown.await;
        })
        .await
}

fn set_instance(
    snapshot_tx: &watch::Sender<ListenerSnapshot>,
    transport: Transport,
    instance: u64,
) {
    let _ = snapshot_tx.send_if_modified(|snapshot| {
        let state = match transport {
            Transport::Nethernet => &mut snapshot.nethernet,
            Transport::Raknet => &mut snapshot.raknet,
        };
        *state = TransportState {
            instance,
            ready: false,
            error: None,
        };
        true
    });
}

fn clear_transport(snapshot_tx: &watch::Sender<ListenerSnapshot>, transport: Transport) {
    let _ = snapshot_tx.send_if_modified(|snapshot| {
        let state = match transport {
            Transport::Nethernet => &mut snapshot.nethernet,
            Transport::Raknet => &mut snapshot.raknet,
        };
        if *state == TransportState::default() {
            return false;
        }
        *state = TransportState::default();
        true
    });
}

fn update_nethernet(
    snapshot_tx: &watch::Sender<ListenerSnapshot>,
    instance: u64,
    availability: &Availability,
) {
    let ready = availability.advertised;
    let error = if ready {
        None
    } else {
        availability.error.clone()
    };
    update_transport(snapshot_tx, Transport::Nethernet, instance, ready, error);
}

fn update_transport(
    snapshot_tx: &watch::Sender<ListenerSnapshot>,
    transport: Transport,
    instance: u64,
    ready: bool,
    error: Option<String>,
) -> bool {
    snapshot_tx.send_if_modified(|snapshot| {
        let state = match transport {
            Transport::Nethernet => &mut snapshot.nethernet,
            Transport::Raknet => &mut snapshot.raknet,
        };
        if state.instance != instance {
            return false;
        }
        let ready = ready && error.is_none();
        if state.ready == ready && state.error == error {
            return false;
        }
        state.ready = ready;
        state.error = error;
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, UdpSocket},
        time::timeout,
    };

    #[test]
    fn snapshot_updates_ignore_stale_instances() {
        let (tx, rx) = watch::channel(ListenerSnapshot::default());
        set_instance(&tx, Transport::Nethernet, 7);
        update_transport(&tx, Transport::Nethernet, 6, true, None);
        assert!(!rx.borrow().nethernet.ready);
        update_transport(&tx, Transport::Nethernet, 7, true, None);
        assert!(rx.borrow().nethernet.ready);

        set_instance(&tx, Transport::Nethernet, 8);
        update_transport(&tx, Transport::Nethernet, 7, false, Some("late".into()));
        assert_eq!(rx.borrow().nethernet.instance, 8);
        assert!(!rx.borrow().nethernet.ready);
        assert!(rx.borrow().nethernet.error.is_none());
    }

    #[tokio::test]
    async fn empty_apply_retry_and_shutdown_are_inert() {
        let mut supervisor = Supervisor::new();
        assert_eq!(supervisor.settings().range, DEFAULT_PORT_RANGE);
        assert!(supervisor.settings().legacy);
        supervisor.apply(Settings::default()).await;
        supervisor.retry().await;
        assert_eq!(supervisor.snapshot(), ListenerSnapshot::default());
        supervisor.shutdown().await;
    }

    #[tokio::test]
    async fn raknet_recovers_after_a_busy_port_without_manual_retry() -> Result<()> {
        let _guard = raknet::tests::PRIMARY_LOCK.lock().await;
        let busy = crate::lan::bind(crate::BEDROCK_PORT, None)?;
        let upstream = UdpSocket::bind("127.0.0.1:0").await?;
        let target = upstream.local_addr()?.to_string().parse()?;
        let fixture = tokio::spawn(async move {
            let mut buf = [0; 128];
            while let Ok((size, peer)) = upstream.recv_from(&mut buf).await {
                if size == 33 {
                    let pong = raknet::tests::pong_with_nonce(
                        &buf[1..9],
                        "MCPE;Example;800;1.21.0;1;8;1;world;Survival;1;19132;19133",
                    );
                    upstream.send_to(&pong, peer).await?;
                }
            }
            Ok::<_, std::io::Error>(())
        });
        let mut supervisor = Supervisor::new();
        supervisor.settings.range = [0, 0];
        let mut watch = supervisor.subscribe();
        supervisor.spawn(Transport::Raknet, target);
        let instance = timeout(
            Duration::from_secs(5),
            watch.wait_for(|state| state.raknet.error.is_some()),
        )
        .await??
        .raknet
        .instance;
        assert!(supervisor.snapshot().raknet.error.unwrap().contains("bind"));
        drop(busy);

        let recovered = timeout(
            RESTART_DELAY + Duration::from_secs(5),
            watch.wait_for(|state| state.raknet.ready),
        )
        .await??
        .raknet
        .clone();
        assert_eq!(recovered.instance, instance);
        assert!(recovered.error.is_none());
        supervisor.shutdown().await;
        crate::lan::bind(crate::BEDROCK_PORT, None)?;
        fixture.abort();
        Ok(())
    }

    #[tokio::test]
    async fn changing_legacy_settings_and_retry_keep_the_modern_listener() -> Result<()> {
        let http = TcpListener::bind("127.0.0.1:0").await?;
        let addr = http.local_addr()?;
        // Absorb RakNet datagrams so shutdown during a probe can be tested
        // independently of platform-specific ICMP behavior.
        let _unresponsive_legacy = UdpSocket::bind(addr).await?;
        let fixture = tokio::spawn(async move {
            let (mut tls, _) = http.accept().await?;
            tls.read_u8().await?;
            drop(tls);
            let (mut http, _) = http.accept().await?;
            let mut headers = Vec::new();
            while !headers.ends_with(b"\r\n\r\n") {
                headers.push(http.read_u8().await?);
            }
            let body = r#"{"name":"Example","version":"26.70","protocol":2259,"players":1,"maxPlayers":8}"#;
            http.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await?;
            Ok::<_, std::io::Error>(())
        });

        let mut supervisor = Supervisor {
            nethernet_port: 0,
            ..Supervisor::new()
        };
        let mut watch = supervisor.subscribe();
        let mut settings = Settings {
            target: Some(addr.to_string().parse()?),
            legacy: false,
            ..Settings::default()
        };
        supervisor.apply(settings.clone()).await;
        let modern = timeout(
            Duration::from_secs(5),
            watch.wait_for(|state| state.nethernet.ready),
        )
        .await??
        .nethernet
        .clone();

        settings.legacy = true;
        supervisor.apply(settings.clone()).await;
        let legacy = supervisor.snapshot().raknet.instance;
        assert_ne!(legacy, 0);
        settings.range = [0, 0];
        supervisor.apply(settings).await;
        let changed = supervisor.snapshot().raknet.instance;
        assert_ne!(changed, legacy);
        supervisor.retry().await;
        assert_ne!(supervisor.snapshot().raknet.instance, changed);
        assert_eq!(supervisor.snapshot().nethernet, modern);

        timeout(Duration::from_secs(2), supervisor.shutdown()).await?;
        assert_eq!(*watch.borrow(), ListenerSnapshot::default());
        fixture.await??;
        Ok(())
    }
}
