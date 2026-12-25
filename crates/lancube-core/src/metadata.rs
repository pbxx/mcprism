use crate::Target;
use anyhow::{Context, Result, bail, ensure};
use reqwest::{Client, StatusCode, redirect::Policy};
use serde::Deserialize;
use std::time::Duration;

const MAX_RESPONSE_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    pub name: String,
    pub version: String,
    pub protocol: u32,
    pub players: u64,
    pub max_players: u64,
    #[serde(default)]
    pub game_type: serde_json::Value,
}

#[derive(Clone)]
pub struct Probe(Client);

impl Probe {
    pub fn new() -> Result<Self> {
        Ok(Self(
            Client::builder()
                .redirect(Policy::none())
                .timeout(Duration::from_millis(3500))
                .no_proxy()
                .build()?,
        ))
    }

    pub async fn query(&self, target: &Target) -> Result<Metadata> {
        match self.query_scheme("https", target).await {
            Ok(info) => Ok(info),
            Err(https) => self.query_scheme("http", target).await.with_context(|| {
                format!("No NetherNet metadata from {target} (HTTPS: {https:#}; HTTP failed)")
            }),
        }
    }

    async fn query_scheme(&self, scheme: &str, target: &Target) -> Result<Metadata> {
        let mut response = self
            .0
            .get(format!("{scheme}://{target}/v1/join"))
            .send()
            .await?;
        ensure!(
            response.status() == StatusCode::OK,
            "HTTP {}",
            response.status()
        );
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if chunk.len() > MAX_RESPONSE_BYTES - body.len() {
                bail!("Metadata response is too large");
            }
            body.extend_from_slice(&chunk);
        }
        let info: Metadata = serde_json::from_slice(&body).context("Invalid server metadata")?;
        ensure!(
            !info.name.is_empty() && !info.version.is_empty() && info.protocol != 0,
            "Invalid server metadata"
        );
        Ok(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    const VALID: &str =
        r#"{"name":"Example","version":"26.70","protocol":2259,"players":1,"maxPlayers":8}"#;

    async fn serve_once(response: String) -> (Target, tokio::task::JoinHandle<()>) {
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = server.local_addr().unwrap().to_string().parse().unwrap();
        let task = tokio::spawn(async move {
            let (mut tls, _) = server.accept().await.unwrap();
            assert_eq!(tls.read_u8().await.unwrap(), 22, "expected TLS first");
            drop(tls);
            let (mut http, _) = server.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(http.read_u8().await.unwrap());
                assert!(request.len() < 4096);
            }
            assert!(request.starts_with(b"GET /v1/join HTTP/1.1\r\n"));
            http.write_all(response.as_bytes()).await.unwrap();
        });
        (target, task)
    }

    fn http_ok(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    #[tokio::test]
    async fn tries_tls_first_and_falls_back_to_bounded_http() {
        let (target, task) = serve_once(http_ok(VALID)).await;
        let info = Probe::new().unwrap().query(&target).await.unwrap();
        assert_eq!(
            (info.protocol, info.players, info.max_players),
            (2259, 1, 8)
        );
        task.await.unwrap();
    }

    #[tokio::test]
    async fn refuses_redirect_oversize_and_invalid_metadata() {
        let responses = [
            "HTTP/1.1 302 Found\r\nLocation: /other\r\nContent-Length: 0\r\n\r\n".to_owned(),
            http_ok(&format!("{}{VALID}", " ".repeat(MAX_RESPONSE_BYTES))),
            http_ok(&VALID.replace("2259", "0")),
        ];
        for (response, expected) in
            responses
                .into_iter()
                .zip(["302", "too large", "Invalid server metadata"])
        {
            let (target, task) = serve_once(response).await;
            let error = Probe::new().unwrap().query(&target).await.unwrap_err();
            assert!(format!("{error:#}").contains(expected), "{error:#}");
            task.await.unwrap();
        }
    }
}
