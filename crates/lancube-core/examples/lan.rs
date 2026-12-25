use anyhow::{Context, Result, bail};
use lancube_core::{
    Target, lan,
    metadata::Probe,
    nethernet, profile, query_status, raknet,
    supervisor::{Settings, Supervisor},
};
use std::net::Ipv4Addr;
use std::path::Path;
use tokio::sync::watch;
use tracing_subscriber::prelude::*;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_target(false)
                .with_ansi(false),
        )
        .with(
            tracing_subscriber::filter::Targets::new()
                .with_target("lancube_core", tracing::Level::DEBUG)
                .with_target("lan", tracing::Level::INFO),
        )
        .init();

    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    match args.as_slice() {
        ["adapters"] => {
            for adapter in lan::adapters()? {
                println!("{}\t{}", adapter.address, adapter.name);
            }
        }
        ["status", target] => {
            let info = query_status(&Probe::new()?, &target.parse()?).await;
            println!("{}", serde_json::to_string(&info)?);
        }
        ["nethernet", target, adapter @ ..] if adapter.len() <= 1 => {
            let (status, _) = watch::channel(nethernet::Availability::default());
            nethernet::serve(target.parse()?, select_adapter(adapter)?, status, stop()).await?;
        }
        ["raknet", target, low, high, adapter @ ..] if adapter.len() <= 1 => {
            let target: Target = target.parse()?;
            let adapter = select_adapter(adapter)?;
            let range = [
                low.parse().context("Invalid lower port")?,
                high.parse().context("Invalid upper port")?,
            ];
            raknet::start_in_range(&target, range, adapter.as_ref())
                .await?
                .wait_until(stop())
                .await?;
        }
        ["restore", path, source @ ..] if source.len() <= 1 => {
            restore(Path::new(path), source.first().map(Path::new)).await?;
        }
        _ => bail!(
            "Usage: lan adapters | status <host[:port]> | \
             nethernet <host[:port]> [adapter-ipv4] | \
             raknet <host[:port]> <low-port> <high-port> [adapter-ipv4] | \
             restore <candidate-profile> [electron-profile-copy]"
        ),
    }
    Ok(())
}

fn select_adapter(args: &[&str]) -> Result<Option<lan::Adapter>> {
    let Some(address) = args.first() else {
        return Ok(None);
    };
    let address: Ipv4Addr = address.parse().context("Invalid adapter IPv4 address")?;
    if address.is_unspecified() {
        return Ok(None);
    }
    lan::adapters()?
        .into_iter()
        .find(|adapter| adapter.address == address)
        .map(Some)
        .with_context(|| format!("No LAN adapter has address {address}"))
}

async fn restore(path: &Path, source: Option<&Path>) -> Result<()> {
    let mut store = profile::Store::open(path, source)?;
    for diagnostic in store.diagnostics() {
        tracing::warn!("{diagnostic}");
    }
    let saved = store.profile();
    let adapter = lan::find_adapter(&saved.adapter_key, saved.adapter_ipv4)?;
    if adapter.is_none() && !saved.adapter_ipv4.is_unspecified() {
        tracing::warn!(address = %saved.adapter_ipv4, "Saved adapter unavailable; using default");
        let mut updated = saved.clone();
        updated.adapter_key = profile::DEFAULT_ADAPTER_KEY.to_owned();
        updated.adapter_ipv4 = profile::DEFAULT_ADAPTER_IPV4;
        store.replace(updated)?;
    }
    let saved = store.profile();
    let target = saved
        .active_server_index
        .map(|index| saved.servers[index].address.parse())
        .transpose()?;
    let mut supervisor = Supervisor::new();
    supervisor
        .apply(Settings {
            target,
            adapter,
            range: saved.local_port_range,
            legacy: saved.legacy_raknet,
        })
        .await;

    let mut status = supervisor.subscribe();
    let mut previous = None;
    let stop = stop();
    tokio::pin!(stop);
    loop {
        let current = status.borrow_and_update().clone();
        if previous.as_ref() != Some(&current) {
            tracing::info!(?current, "LAN listeners");
            previous = Some(current);
        }
        tokio::select! {
            () = &mut stop => break,
            changed = status.changed() => if changed.is_err() { break },
        }
    }
    supervisor.shutdown().await;
    Ok(())
}

async fn stop() {
    if let Err(error) = tokio::signal::ctrl_c().await {
        tracing::error!(%error, "Could not listen for Ctrl+C");
    }
}
