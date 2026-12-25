mod bedrock;
pub mod lan;
pub mod metadata;
pub mod nethernet;
pub mod profile;
pub mod raknet;
pub mod supervisor;

use anyhow::{Context, Result, ensure};
use std::fmt;
use std::str::FromStr;

pub const BEDROCK_PORT: u16 = 19132;
pub const NETHERNET_PORT: u16 = 7551;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    pub online: bool,
    pub server_motd: String,
    pub players: String,
}

pub async fn query_status(probe: &metadata::Probe, target: &Target) -> ServerInfo {
    let modern = async {
        let info = probe.query(target).await?;
        Ok::<_, anyhow::Error>((info.name, info.players, info.max_players))
    };
    let legacy = async {
        let info = raknet::probe(target).await?;
        Ok::<_, anyhow::Error>((info.name, info.players.into(), info.max_players.into()))
    };
    tokio::pin!(modern, legacy);
    let result = tokio::select! {
        first = &mut modern => match first {
            Ok(info) => Ok(info),
            Err(_) => legacy.await,
        },
        first = &mut legacy => match first {
            Ok(info) => Ok(info),
            Err(_) => modern.await,
        },
    };
    match result {
        Ok((name, players, max_players)) => ServerInfo {
            online: true,
            server_motd: name,
            players: format!("{players}/{max_players}"),
        },
        Err(_) => ServerInfo {
            online: false,
            server_motd: String::new(),
            players: String::new(),
        },
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    host: String,
    port: u16,
}

impl Target {
    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl FromStr for Target {
    type Err = anyhow::Error;

    fn from_str(address: &str) -> Result<Self> {
        ensure!(!address.is_empty(), "No server address entered");
        ensure!(
            !address.contains(char::is_whitespace),
            "Spaces are not allowed in the server address"
        );
        let (host, port) = match address.split_once(':') {
            Some((host, port)) => {
                ensure!(
                    !port.contains(':'),
                    "Expected <address> or <address>:<port>"
                );
                ensure!(
                    !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()),
                    "Port must be a number between 1 and 65535"
                );
                let port = port
                    .parse()
                    .context("Port must be a number between 1 and 65535")?;
                ensure!(port != 0, "Port must be a number between 1 and 65535");
                (host, port)
            }
            None => (address, BEDROCK_PORT),
        };
        ensure!(
            host.len() <= 254
                && host
                    .strip_suffix('.')
                    .unwrap_or(host)
                    .split('.')
                    .all(|label| {
                        !label.is_empty()
                            && label.len() <= 63
                            && label.as_bytes()[0].is_ascii_alphanumeric()
                            && label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
                            && label
                                .bytes()
                                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                    }),
            "Invalid server hostname or IPv4 address"
        );
        Ok(Self {
            host: host.to_owned(),
            port,
        })
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.host, self.port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_without_discarding_the_entered_hostname() {
        let target: Target = "Bedrock.example.com.:00042".parse().unwrap();
        assert_eq!(target.host(), "Bedrock.example.com.");
        assert_eq!(target.port(), 42);
        assert_eq!("192.0.2.1".parse::<Target>().unwrap().port(), BEDROCK_PORT);
        for invalid in [
            "", "a:0", "a:65536", "a:+1", "a:", "::1", "a b", "-a", "a..b", "a/b",
        ] {
            assert!(invalid.parse::<Target>().is_err(), "{invalid}");
        }
    }
}
