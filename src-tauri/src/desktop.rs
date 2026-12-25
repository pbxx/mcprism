use std::net::Ipv4Addr;

use anyhow::{Context, Result, ensure};
use lancube_core::{
    Target,
    lan::{self, Adapter},
    metadata::Probe,
    profile::{DEFAULT_ADAPTER_IPV4, DEFAULT_ADAPTER_KEY, Profile, SavedServer, Store},
    supervisor::{ListenerSnapshot, Settings, Supervisor},
};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

#[derive(Deserialize)]
#[serde(
    tag = "command",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Command {
    RequestStateUpdate,
    AddServer { address: String, name: String },
    DeleteServer { index: usize },
    ActivateProxy { index: usize },
    DeactivateProxy,
    RetryListeners,
    SelectInterface { index: usize },
    SelectPortRange { new_local_port_range: [u16; 2] },
    SetLegacyRakNet { enabled: bool },
    CloseWindow,
    MinimizeWindow,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    revision: u64,
    server_revision: u64,
    interface_revision: u64,
    state: DesktopState,
    diagnostics: Vec<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DesktopState {
    server_list: Vec<ServerRow>,
    active_server_index: isize,
    interface_list: Vec<InterfaceRow>,
    selected_interface: Interface,
    platform: &'static str,
    local_port_range: [u16; 2],
    legacy_rak_net: bool,
    listeners: Listeners,
    listener_errors: ListenerErrors,
}

#[derive(Clone, Serialize)]
struct ServerRow {
    #[serde(flatten)]
    server: SavedServer,
    active: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Interface {
    if_key: String,
    ipv4: Ipv4Addr,
}

#[derive(Clone, Serialize)]
struct InterfaceRow {
    #[serde(flatten)]
    interface: Interface,
    selected: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Listeners {
    nether_net: bool,
    rak_net: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ListenerErrors {
    nether_net: Option<String>,
    rak_net: Option<String>,
}

pub struct Desktop {
    store: Store,
    supervisor: Supervisor,
    probe: Probe,
    adapters: Vec<Adapter>,
    revision: u64,
    server_revision: u64,
    interface_revision: u64,
}

impl Desktop {
    pub async fn restore(store: Store) -> Result<Self> {
        for diagnostic in store.diagnostics() {
            tracing::warn!("{diagnostic}");
        }
        let mut desktop = Self {
            store,
            supervisor: Supervisor::new(),
            probe: Probe::new()?,
            adapters: Vec::new(),
            revision: 0,
            server_revision: 0,
            interface_revision: 0,
        };
        desktop.refresh_adapters()?;
        desktop.commit(desktop.store.profile().clone()).await?;
        Ok(desktop)
    }

    pub fn listener_changes(&self) -> watch::Receiver<ListenerSnapshot> {
        self.supervisor.subscribe()
    }

    pub fn status_query(&self, address: &str) -> Option<(Probe, Target)> {
        let server = self
            .store
            .profile()
            .servers
            .iter()
            .find(|server| server.address == address)?;
        Some((self.probe.clone(), server.address.parse().ok()?))
    }

    pub async fn apply(&mut self, command: Command, list_revision: Option<u64>) -> Result<()> {
        let retry = matches!(command, Command::RetryListeners);
        if matches!(
            command,
            Command::RequestStateUpdate
                | Command::ActivateProxy { .. }
                | Command::RetryListeners
                | Command::SelectInterface { .. }
        ) {
            self.refresh_adapters()?;
        }

        let mut profile = self.store.profile().clone();
        match command {
            Command::RequestStateUpdate | Command::RetryListeners => {}
            Command::AddServer { address, name } => {
                let target = address.parse::<Target>()?;
                profile.servers.push(SavedServer {
                    name,
                    address: target.to_string(),
                });
            }
            Command::DeleteServer { index } => {
                self.check_server_index(index, list_revision)?;
                profile.servers.remove(index);
                profile.active_server_index =
                    profile
                        .active_server_index
                        .and_then(|active| match active.cmp(&index) {
                            std::cmp::Ordering::Less => Some(active),
                            std::cmp::Ordering::Equal => None,
                            std::cmp::Ordering::Greater => Some(active - 1),
                        });
            }
            Command::ActivateProxy { index } => {
                self.check_server_index(index, list_revision)?;
                profile.active_server_index = Some(index);
            }
            Command::DeactivateProxy => profile.active_server_index = None,
            Command::SelectInterface { index } => {
                ensure!(
                    list_revision == Some(self.interface_revision),
                    "The network adapter list changed. Select the adapter again."
                );
                let (key, address) = if index == 0 {
                    (DEFAULT_ADAPTER_KEY, DEFAULT_ADAPTER_IPV4)
                } else {
                    let adapter = self
                        .adapters
                        .get(index - 1)
                        .context("Unknown network adapter")?;
                    (adapter.name.as_str(), adapter.address)
                };
                profile.adapter_key = key.to_owned();
                profile.adapter_ipv4 = address;
            }
            Command::SelectPortRange {
                new_local_port_range,
            } => {
                profile.local_port_range = new_local_port_range;
            }
            Command::SetLegacyRakNet { enabled } => profile.legacy_raknet = enabled,
            Command::CloseWindow | Command::MinimizeWindow => unreachable!(),
        }

        let previous_adapter = self.supervisor.settings().adapter.clone();
        self.commit(profile).await?;
        if retry && previous_adapter == self.supervisor.settings().adapter {
            self.supervisor.retry().await;
        }
        Ok(())
    }

    fn check_server_index(&self, index: usize, list_revision: Option<u64>) -> Result<()> {
        ensure!(
            list_revision == Some(self.server_revision),
            "The server list changed. Select the server again."
        );
        ensure!(index < self.store.profile().servers.len(), "Unknown server");
        Ok(())
    }

    fn refresh_adapters(&mut self) -> Result<()> {
        let mut adapters = lan::adapters().context("Could not list network adapters")?;
        adapters.sort_by(|a, b| (&a.name, a.address).cmp(&(&b.name, b.address)));
        if self.adapters != adapters {
            self.adapters = adapters;
            self.interface_revision += 1;
        }
        Ok(())
    }

    async fn commit(&mut self, mut profile: Profile) -> Result<()> {
        let adapter = self
            .adapters
            .iter()
            .find(|adapter| {
                adapter.name == profile.adapter_key && adapter.address == profile.adapter_ipv4
            })
            .cloned();
        if adapter.is_none() && !profile.adapter_ipv4.is_unspecified() {
            tracing::warn!(address = %profile.adapter_ipv4, "Saved adapter unavailable; using default");
            profile.adapter_key = DEFAULT_ADAPTER_KEY.to_owned();
            profile.adapter_ipv4 = DEFAULT_ADAPTER_IPV4;
        }

        let previous = self.store.profile();
        let servers_changed = previous.servers != profile.servers;
        if previous != &profile {
            self.store.replace(profile)?;
        }
        if servers_changed {
            self.server_revision += 1;
        }

        let saved = self.store.profile();
        let target = saved
            .active_server_index
            .map(|index| saved.servers[index].address.parse())
            .transpose()?;
        self.supervisor
            .apply(Settings {
                target,
                adapter,
                range: saved.local_port_range,
                legacy: saved.legacy_raknet,
            })
            .await;
        Ok(())
    }

    pub fn snapshot(&mut self) -> Snapshot {
        self.revision += 1;
        let profile = self.store.profile();
        let selected_interface = Interface {
            if_key: profile.adapter_key.clone(),
            ipv4: profile.adapter_ipv4,
        };
        let to_row = |if_key: &str, ipv4| InterfaceRow {
            interface: Interface {
                if_key: if_key.to_owned(),
                ipv4,
            },
            selected: if_key == selected_interface.if_key && ipv4 == selected_interface.ipv4,
        };
        let interface_list = std::iter::once(to_row(DEFAULT_ADAPTER_KEY, DEFAULT_ADAPTER_IPV4))
            .chain(
                self.adapters
                    .iter()
                    .map(|adapter| to_row(&adapter.name, adapter.address)),
            )
            .collect();
        let listeners = self.supervisor.snapshot();
        Snapshot {
            revision: self.revision,
            server_revision: self.server_revision,
            interface_revision: self.interface_revision,
            state: DesktopState {
                server_list: profile
                    .servers
                    .iter()
                    .cloned()
                    .enumerate()
                    .map(|(index, server)| ServerRow {
                        server,
                        active: profile.active_server_index == Some(index),
                    })
                    .collect(),
                active_server_index: profile
                    .active_server_index
                    .map_or(-1, |index| index as isize),
                interface_list,
                selected_interface,
                platform: match std::env::consts::OS {
                    "macos" => "darwin",
                    "windows" => "win32",
                    platform => platform,
                },
                local_port_range: profile.local_port_range,
                legacy_rak_net: profile.legacy_raknet,
                listeners: Listeners {
                    nether_net: listeners.nethernet.ready,
                    rak_net: listeners.raknet.ready,
                },
                listener_errors: ListenerErrors {
                    nether_net: listeners.nethernet.error,
                    rak_net: listeners.raknet.error,
                },
            },
            diagnostics: self.store.diagnostics().to_vec(),
        }
    }

    pub async fn shutdown(self) {
        self.supervisor.shutdown().await;
    }
}
