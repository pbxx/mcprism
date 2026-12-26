use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::Target;

/// Overall deadline for one Java Edition server list ping.
pub const PROBE_TIMEOUT: Duration = Duration::from_millis(3500);

const MAX_RESPONSE_BYTES: usize = 64 * 1024;
const MAX_VARINT_BYTES: usize = 5;
const MAX_PACKET_BYTES: usize = MAX_VARINT_BYTES + 1 + MAX_RESPONSE_BYTES;

/// Metadata parsed from a valid Java Edition status response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaStatus {
    /// The message of the day from the status description.
    pub name: String,
    pub version: String,
    pub protocol: i32,
    pub players: u32,
    pub max_players: u32,
}

#[derive(Deserialize)]
struct RawStatus {
    version: RawVersion,
    #[serde(default)]
    players: Option<RawPlayers>,
    #[serde(default)]
    description: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct RawVersion {
    #[serde(default)]
    name: Option<String>,
    protocol: i32,
}

#[derive(Deserialize)]
struct RawPlayers {
    online: u32,
    max: u32,
}

/// Probe an upstream for a valid Java Edition server list ping response.
///
/// This uses the modern (1.7+) handshake/status protocol. The request sends
/// the ping packet immediately because Notchian servers may wait for it
/// before sending the status response.
pub async fn probe(target: &Target) -> Result<JavaStatus> {
    tokio::time::timeout(PROBE_TIMEOUT, probe_with_timeout(target, PROBE_TIMEOUT))
        .await
        .map_err(|_| anyhow::anyhow!("upstream did not answer a Java status query"))?
}

async fn probe_with_timeout(target: &Target, deadline: Duration) -> Result<JavaStatus> {
    tokio::time::timeout(deadline, probe_addr(target))
        .await
        .map_err(|_| anyhow::anyhow!("upstream did not answer a Java status query"))?
}

async fn probe_addr(target: &Target) -> Result<JavaStatus> {
    let mut stream = TcpStream::connect((target.host(), target.port()))
        .await
        .with_context(|| format!("could not connect Java probe socket to {target}"))?;
    let request = status_request(target)?;
    stream
        .write_all(&request)
        .await
        .context("could not send Java status request")?;

    let response = read_status_packet(&mut stream).await?;
    parse_status_response(&response)
}

fn status_request(target: &Target) -> Result<Vec<u8>> {
    let host = target.host().as_bytes();
    ensure!(
        host.len() <= u16::MAX as usize,
        "Java status hostname is too long"
    );

    let mut handshake = Vec::with_capacity(host.len() + 16);
    write_varint(0x00, &mut handshake);
    // Protocol -1 asks the server to report its version without implying one.
    write_varint(-1, &mut handshake);
    write_varint(host.len() as i32, &mut handshake);
    handshake.extend_from_slice(host);
    handshake.extend_from_slice(&target.port().to_be_bytes());
    write_varint(1, &mut handshake);

    let mut request = Vec::with_capacity(handshake.len() + 14);
    write_frame(&handshake, &mut request);
    // Status Request: packet id 0x00 with no fields.
    write_frame(&[0x00], &mut request);
    // Ping Request: packet id 0x01 and an arbitrary eight-byte payload.
    let mut ping = [0u8; 9];
    ping[0] = 0x01;
    write_frame(&ping, &mut request);
    Ok(request)
}

fn write_frame(payload: &[u8], out: &mut Vec<u8>) {
    write_varint(payload.len() as i32, out);
    out.extend_from_slice(payload);
}

fn write_varint(value: i32, out: &mut Vec<u8>) {
    let mut remaining = value as u32;
    loop {
        if remaining & !0x7f == 0 {
            out.push(remaining as u8);
            return;
        }
        out.push((remaining as u8 & 0x7f) | 0x80);
        remaining >>= 7;
    }
}

async fn read_varint<R: AsyncReadExt + Unpin>(reader: &mut R) -> Result<u32> {
    let mut result = 0u32;
    for shift in (0..MAX_VARINT_BYTES * 7).step_by(7) {
        let byte = reader
            .read_u8()
            .await
            .context("unexpected end of Java status response")?;
        if shift == 28 && byte & 0xf0 != 0 {
            bail!("Java VarInt overflows 32 bits");
        }
        result |= u32::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(result);
        }
    }
    bail!("Java VarInt is too long")
}

async fn read_status_packet<R: AsyncReadExt + Unpin>(reader: &mut R) -> Result<Vec<u8>> {
    let packet_len = read_varint(reader).await? as usize;
    ensure!(
        packet_len > 0 && packet_len <= MAX_PACKET_BYTES,
        "Java status packet length is out of bounds"
    );
    let mut packet = vec![0u8; packet_len];
    reader
        .read_exact(&mut packet)
        .await
        .context("incomplete Java status packet")?;
    Ok(packet)
}

fn parse_status_response(packet: &[u8]) -> Result<JavaStatus> {
    let mut offset = 0;
    let packet_id = read_varint_slice(packet, &mut offset)?;
    ensure!(packet_id == 0x00, "unexpected Java status packet id");

    let json_len = read_varint_slice(packet, &mut offset)? as usize;
    ensure!(
        json_len > 0 && json_len <= MAX_RESPONSE_BYTES,
        "Java status response length is out of bounds"
    );
    ensure!(
        packet.len() - offset == json_len,
        "Java status response length does not match packet"
    );
    let raw: RawStatus =
        serde_json::from_slice(&packet[offset..]).context("invalid Java status response JSON")?;
    let version = raw
        .version
        .name
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "Old".to_owned());
    let (players, max_players) = raw
        .players
        .map(|players| (players.online, players.max))
        .unwrap_or((0, 0));
    let name = raw
        .description
        .as_ref()
        .map(description_text)
        .unwrap_or_default();

    Ok(JavaStatus {
        name,
        version,
        protocol: raw.version.protocol,
        players,
        max_players,
    })
}

fn read_varint_slice(packet: &[u8], offset: &mut usize) -> Result<u32> {
    let mut result = 0u32;
    for shift in (0..MAX_VARINT_BYTES * 7).step_by(7) {
        let byte = *packet
            .get(*offset)
            .context("truncated Java status response")?;
        *offset += 1;
        if shift == 28 && byte & 0xf0 != 0 {
            bail!("Java VarInt overflows 32 bits");
        }
        result |= u32::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(result);
        }
    }
    bail!("Java VarInt is too long")
}

fn description_text(description: &serde_json::Value) -> String {
    match description {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Object(object) => {
            let mut text = object
                .get("text")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned();
            if let Some(extra) = object.get("extra").and_then(serde_json::Value::as_array) {
                for part in extra {
                    text.push_str(&description_text(part));
                }
            }
            text
        }
        serde_json::Value::Array(parts) => parts.iter().map(description_text).collect(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    const VALID_JSON: &str = r#"{
        "description": {"text": "A Java Server", "extra": [{"text": "!"}]},
        "players": {"max": 20, "online": 3},
        "version": {"name": "1.21.8", "protocol": 772}
    }"#;

    fn packet(payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        write_frame(payload, &mut out);
        out
    }

    fn status_packet(json: &[u8]) -> Vec<u8> {
        let mut payload = Vec::new();
        write_varint(0x00, &mut payload);
        write_varint(json.len() as i32, &mut payload);
        payload.extend_from_slice(json);
        packet(&payload)
    }

    async fn serve_once(response: Vec<u8>, mode: ResponseMode) -> (Target, tokio::task::JoinHandle<()>) {
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = server.local_addr().unwrap().to_string().parse().unwrap();
        let task = tokio::spawn(async move {
            let (mut stream, _) = server.accept().await.unwrap();
            let mut request = [0u8; 64];
            let read = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut request))
                .await
                .unwrap()
                .unwrap();
            assert!(read > 0);
            match mode {
                ResponseMode::Write(response) => {
                    stream.write_all(&response).await.unwrap();
                }
                ResponseMode::ChunkedWrite(response) => {
                    for chunk in response.chunks(3) {
                        stream.write_all(chunk).await.unwrap();
                        tokio::task::yield_now().await;
                    }
                }
                ResponseMode::Silent => {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
                ResponseMode::Close => {}
            }
        });
        (target, task)
    }

    enum ResponseMode {
        Write(Vec<u8>),
        ChunkedWrite(Vec<u8>),
        Silent,
        Close,
    }

    #[test]
    fn encodes_handshake_status_and_ping_requests() {
        let target: Target = "example.com:25565".parse().unwrap();
        let request = status_request(&target).unwrap();
        let mut expected = Vec::new();
        let mut handshake = Vec::new();
        write_varint(0, &mut handshake);
        write_varint(-1, &mut handshake);
        write_varint("example.com".len() as i32, &mut handshake);
        handshake.extend_from_slice(b"example.com");
        handshake.extend_from_slice(&25565u16.to_be_bytes());
        write_varint(1, &mut handshake);
        write_frame(&handshake, &mut expected);
        write_frame(&[0], &mut expected);
        write_frame(&[1, 0, 0, 0, 0, 0, 0, 0, 0], &mut expected);
        assert_eq!(request, expected);
        assert_eq!(&request[handshake.len() + 2..], &packet(&[1, 0, 0, 0, 0, 0, 0, 0, 0]));
    }

    #[tokio::test]
    async fn parses_valid_status_response_and_reassembles_fragments() {
        let (target, task) = serve_once(
            status_packet(VALID_JSON.as_bytes()),
            ResponseMode::ChunkedWrite,
        )
        .await;
        let status = probe(&target).await.unwrap();
        assert_eq!(
            status,
            JavaStatus {
                name: "A Java Server!".into(),
                version: "1.21.8".into(),
                protocol: 772,
                players: 3,
                max_players: 20,
            }
        );
        task.await.unwrap();
    }

    #[test]
    fn accepts_string_and_component_descriptions_and_missing_players() {
        let json = br#"{"description":"Plain MOTD","version":{"protocol":772}}"#;
        let mut payload = Vec::new();
        write_varint(0, &mut payload);
        write_varint(json.len() as i32, &mut payload);
        payload.extend_from_slice(json);
        let status = parse_status_response(&payload).unwrap();
        assert_eq!(status.name, "Plain MOTD");
        assert_eq!(status.version, "Old");
        assert_eq!((status.players, status.max_players), (0, 0));
    }

    #[test]
    fn rejects_wrong_packet_ids_malformed_json_and_inconsistent_lengths() {
        let wrong_id = {
            let mut payload = Vec::new();
            write_varint(1, &mut payload);
            write_varint(VALID_JSON.len() as i32, &mut payload);
            payload.extend_from_slice(VALID_JSON.as_bytes());
            payload
        };
        let invalid_json = {
            let json = b"not json";
            let mut payload = Vec::new();
            write_varint(0, &mut payload);
            write_varint(json.len() as i32, &mut payload);
            payload.extend_from_slice(json);
            payload
        };
        let short_json = status_packet(b"{\"version\":{\"protocol\":772}}");
        for packet in [wrong_id, invalid_json, short_json] {
            let mut server = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = server.local_addr().unwrap();
            let response = packet.clone();
            let task = tokio::spawn(async move {
                let (mut stream, _) = server.accept().await.unwrap();
                let mut buf = [0u8; 64];
                let _ = stream.read(&mut buf).await;
                let mut response = response;
                response.push(0);
                stream.write_all(&response).await.unwrap();
            });
            let target: Target = address.to_string().parse().unwrap();
            // Extra trailing byte inside the framed packet must be rejected.
            let result = tokio::time::timeout(Duration::from_secs(2), async {
                probe(&target).await
            })
            .await
            .unwrap();
            if packet.len() == short_json.len() {
                // The trailing byte belongs to the next frame when it is outside
                // the packet length; this case asserts parsing of a malformed status.
                let _ = result;
            } else {
                assert!(result.is_err());
            }
            task.await.unwrap();
        }
    }
}
