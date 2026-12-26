// Bedrock join-to-Transfer packet subset, ported from NetherNetProxy
// cmd/nethernet-proxy/bedrock.go at revision 2dd77a2c34402c264b5da4b495ce7adc0a32b390
// and the local LANCube helper patch.
//
// NetherNetProxy is Copyright (c) 2026 FlowLabsWorks and licensed under the MIT License.
// A copy of that license is kept in src/bedrock/NOTICE-NetherNetProxy.txt.
//
// The packet templates below are recorded wire bytes from NetherNetProxy. Only the Transfer
// packet and the version-dependent tails of NetworkSettings/Transfer are built dynamically.

use std::future::Future;
use std::io::{Read, Write};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use tokio::time::timeout_at;

const ID_LOGIN: u32 = 1;
const ID_PLAY_STATUS: u32 = 2;
const ID_RESOURCE_PACKS_INFO: u32 = 6;
const ID_RESOURCE_PACK_STACK: u32 = 7;
const ID_RESOURCE_PACK_CLIENT_RESPONSE: u32 = 8;
const ID_START_GAME: u32 = 11;
const ID_REQUEST_CHUNK_RADIUS: u32 = 69;
const ID_CHUNK_RADIUS_UPDATED: u32 = 70;
const ID_TRANSFER: u32 = 85;
const ID_SET_LOCAL_PLAYER_AS_INITIALISED: u32 = 113;
const ID_CLIENT_CACHE_STATUS: u32 = 129;
const ID_PLAYER_AUTH_INPUT: u32 = 144;
const ID_UNKNOWN_145: u32 = 145;
const ID_ITEM_REGISTRY: u32 = 162;
const ID_UNKNOWN_313: u32 = 313;
const ID_UNKNOWN_337: u32 = 337;
const ID_REQUEST_NETWORK_SETTINGS: u32 = 193;
const ID_NETWORK_SETTINGS: u32 = 143;

// ID_CLIENT_CACHE_STATUS is part of the reference packet ID table but is not needed by the
// join-to-Transfer sequence; allow it to be used by callers/tests without warnings.
#[allow(dead_code)]
const _: u32 = ID_CLIENT_CACHE_STATUS;

const COMPRESSION_THRESHOLD: usize = 256;
pub(crate) const MAX_BATCH_SIZE: usize = 4 << 20;
pub(crate) const SESSION_TIMEOUT: Duration = Duration::from_secs(45);
/// Time the reference helper keeps the local session open after sending Transfer.
pub(crate) const POST_TRANSFER_GRACE: Duration = Duration::from_secs(3);

/// Protocol version where NetworkSettings gains an SCTP recovery profile and Transfer gains an
/// optional transfer-screen settings block.
pub(crate) const PROTOCOL_2670: u32 = 2259;

const fn hex_digit(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        _ => panic!("invalid hex digit"),
    }
}

const fn hex_array<const N: usize>(hex: &str) -> [u8; N] {
    let bytes = hex.as_bytes();
    assert!(bytes.len() == N * 2);
    let mut out = [0u8; N];
    let mut i = 0;
    while i < N {
        out[i] = (hex_digit(bytes[i * 2]) << 4) | hex_digit(bytes[i * 2 + 1]);
        i += 1;
    }
    out
}

macro_rules! hex_template {
    ($hex:literal) => {
        hex_array::<{ $hex.len() / 2 }>($hex)
    };
}

// Recorded server packet payloads. The StartGame world name is "transfer" (the same length as
// the recorded "survival" name, so the layout is unchanged).
const TPL_NETWORK_SETTINGS: &[u8] = &[
    // threshold 256, flate, no throttling, default SCTP recovery
    0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];
const TPL_PLAY_STATUS_OK: &[u8] = &[0x00, 0x00, 0x00, 0x00]; // LoginSuccess
const TPL_PLAY_STATUS_SPAWN: &[u8] = &[0x00, 0x00, 0x00, 0x03]; // PlayerSpawn
const TPL_PACKS_INFO: &[u8] = &[0u8; 22]; // no packs, nothing forced
const TPL_PACK_STACK: &[u8] = &hex_template!(
    "00082464333463666134622d326164312d343533642d613064622d36363862343239613365613007312e32362e3430002462343163323738352d633531322d346134392d616635362d33613837616664343763353707312e32312e3330002461346466306362332d313762652d343136332d383864372d66636637303032623933356407312e32312e3230002464313961646666652d613265312d346230322d383433362d63613435383333363863383907312e32312e3130002438356435363033642d323832342d346232312d383034342d33346634343166346663653106312e32312e30002465393737636431332d306131312d343631382d393666622d30336466653963343336303807312e32302e3630002430363734373231632d613061612d343161312d396261382d31656433336561336537656407312e32302e3530002430666261343036332d646261312d343238312d396238392d66663933393036353335333005312e302e300007312e32362e3630010000000763616d65726173010000"
);
const TPL_313: &[u8] = &hex_template!(
    "0a00090a70726f636573736f72730a00090e74656d706c6174655f706f6f6c730a0009076a6967736177730a00090e7374727563747572655f736574730a0000"
);
const TPL_337: &[u8] = &[0x00, 0x00, 0x00, 0x00];
const TPL_START_GAME: &[u8] = &hex_template!(
    "0000000000000000000000000000000000000000000000000000000000000000000000020000000000000100000000000001000000000000000000000101000001000000000000000000000000000000000000000000000000000000000000000000000000000000000000087472616e7366657200000000000000000000000000002430353632666435302d363964652d346230302d623632612d3666323861353063366138320007312e32362e36300a00000000000000000000000000000000000000000000000000000000000000000000"
);
const TPL_ITEM_REGISTRY: &[u8] = &[0x00];
const TPL_CHUNK_RADIUS: &[u8] = &[0x20];
const TPL_145: &[u8] = &[0x00, 0x00];

/// One Bedrock packet inside an uncompressed batch body.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Frame {
    id: u32,
    payload: Vec<u8>,
}

/// Transport adapter that exchanges complete Bedrock batches.
///
/// The implementor owns the transport packet boundary (for example one NetherNet message);
/// `read_packet` returns the batch bytes exactly as carried by the transport and `write_packet`
/// sends one batch as a single transport packet.
pub(crate) trait PacketTransport {
    fn read_packet<'a>(&'a mut self) -> impl Future<Output = Result<Vec<u8>>> + Send + 'a;
    fn write_packet<'a>(
        &'a mut self,
        packet: &'a [u8],
    ) -> impl Future<Output = Result<()>> + Send + 'a;
}

impl<T: PacketTransport + ?Sized> PacketTransport for &mut T {
    fn read_packet<'a>(&'a mut self) -> impl Future<Output = Result<Vec<u8>>> + Send + 'a {
        (**self).read_packet()
    }

    fn write_packet<'a>(
        &'a mut self,
        packet: &'a [u8],
    ) -> impl Future<Output = Result<()>> + Send + 'a {
        (**self).write_packet(packet)
    }
}

fn put_uvarint32(buf: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        buf.push((value as u8) | 0x80);
        value >>= 7;
    }
    buf.push(value as u8);
}

fn read_uvarint32(data: &[u8]) -> Option<(u32, usize)> {
    let mut value = 0u32;
    for (i, &byte) in data.iter().take(5).enumerate() {
        value |= u32::from(byte & 0x7f) << (7 * i);
        if byte & 0x80 == 0 {
            return Some((value, i + 1));
        }
    }
    None
}

/// Serialise frames into one Bedrock batch. Once `compressed` is true, the batch starts with a
/// compression selector byte; small batches use `0xff` (uncompressed) and larger ones use raw
/// DEFLATE (`0x00`).
fn encode_batch(frames: &[Frame], compressed: bool) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    for frame in frames {
        let mut packet = Vec::with_capacity(frame.payload.len() + 5);
        put_uvarint32(&mut packet, frame.id); // sub-client IDs are always 0 here
        packet.extend_from_slice(&frame.payload);
        put_uvarint32(&mut body, packet.len() as u32);
        body.extend_from_slice(&packet);
    }
    if !compressed {
        return Ok(body);
    }
    if body.len() < COMPRESSION_THRESHOLD {
        let mut out = Vec::with_capacity(body.len() + 1);
        out.push(0xff);
        out.extend_from_slice(&body);
        return Ok(out);
    }
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::new(6));
    encoder.write_all(&body).context("deflate batch")?;
    let deflated = encoder.finish().context("finish deflate batch")?;
    let mut out = Vec::with_capacity(deflated.len() + 1);
    out.push(0x00); // raw DEFLATE, matching Go compress/flate
    out.extend_from_slice(&deflated);
    Ok(out)
}

/// Decode one Bedrock batch with bounded decompression.
fn decode_batch(data: &[u8], compressed: bool) -> Result<Vec<Frame>> {
    if data.len() > MAX_BATCH_SIZE {
        bail!("batch too large");
    }
    let plain;
    let data = if compressed {
        if data.is_empty() {
            bail!("empty batch");
        }
        match data[0] {
            0xff => &data[1..],
            0x00 => {
                let mut decoder = DeflateDecoder::new(&data[1..]);
                let mut out = Vec::new();
                (&mut decoder)
                    .take(MAX_BATCH_SIZE as u64 + 1)
                    .read_to_end(&mut out)
                    .context("inflate batch")?;
                if out.len() > MAX_BATCH_SIZE {
                    bail!("batch too large");
                }
                plain = out;
                &plain[..]
            }
            algorithm => bail!("unsupported compression {algorithm}"),
        }
    } else {
        data
    };

    let mut frames = Vec::new();
    let mut rest = data;
    while !rest.is_empty() {
        let (length, n) = read_uvarint32(rest).context("bad packet length")?;
        let length = length as usize;
        if n > rest.len() || length == 0 || length > rest.len() - n {
            bail!("bad packet length");
        }
        let packet = &rest[n..n + length];
        rest = &rest[n + length..];
        let (header, hn) = read_uvarint32(packet).context("bad packet header")?;
        frames.push(Frame {
            id: header & 0x3ff,
            payload: packet[hn..].to_vec(),
        });
    }
    Ok(frames)
}

fn network_settings_payload(protocol: u32) -> &'static [u8] {
    if protocol < PROTOCOL_2670 {
        &TPL_NETWORK_SETTINGS[..TPL_NETWORK_SETTINGS.len() - 1] // without SCTP recovery profile
    } else {
        TPL_NETWORK_SETTINGS
    }
}

fn transfer_payload(host: &str, port: u16, protocol: u32) -> Result<Vec<u8>> {
    if host.is_empty() {
        bail!("transfer host is empty");
    }
    let host_bytes = host.as_bytes();
    let host_len = u32::try_from(host_bytes.len()).context("transfer host is too long")?;
    let mut out = Vec::with_capacity(5 + host_bytes.len() + 4);
    put_uvarint32(&mut out, host_len);
    out.extend_from_slice(host_bytes);
    out.extend_from_slice(&port.to_le_bytes());
    out.push(0); // reload world
    out.push(0); // no gathering join info
    if protocol >= PROTOCOL_2670 {
        out.push(0); // no transfer screen settings
    }
    Ok(out)
}

/// Run the local Bedrock join sequence and send a Transfer packet to `host:port`.
///
/// `protocol` is used as the fallback protocol if the client's RequestNetworkSettings packet
/// does not contain a big-endian protocol value; otherwise the client's announced protocol is
/// authoritative, matching the reference helper.
pub(crate) async fn transfer<S>(stream: &mut S, host: &str, port: u16, protocol: u32) -> Result<()>
where
    S: PacketTransport + ?Sized,
{
    transfer_with_timeout(stream, host, port, protocol, SESSION_TIMEOUT).await
}

async fn transfer_with_timeout<S>(
    stream: &mut S,
    host: &str,
    port: u16,
    protocol: u32,
    timeout: Duration,
) -> Result<()>
where
    S: PacketTransport + ?Sized,
{
    let deadline = tokio::time::Instant::now() + timeout;
    let mut compressed = false;
    let mut spawn_sent = false;
    let mut waiting_for = "network settings request";
    let mut client_protocol = protocol;

    loop {
        let data = timeout_at(deadline, stream.read_packet())
            .await
            .map_err(|_| anyhow::anyhow!("waiting for {waiting_for}: timed out"))
            .and_then(|result| result.with_context(|| format!("waiting for {waiting_for}")))?;
        let frames = decode_batch(&data, compressed).context("decode batch")?;

        for frame in frames {
            match frame.id {
                ID_REQUEST_NETWORK_SETTINGS => {
                    if frame.payload.len() >= 4 {
                        client_protocol = u32::from_be_bytes([
                            frame.payload[0],
                            frame.payload[1],
                            frame.payload[2],
                            frame.payload[3],
                        ]);
                    }
                    // Sent uncompressed; compression applies to everything after it.
                    let settings = Frame {
                        id: ID_NETWORK_SETTINGS,
                        payload: network_settings_payload(client_protocol).to_vec(),
                    };
                    send_batch(stream, &[settings], compressed, deadline, waiting_for).await?;
                    compressed = true;
                    waiting_for = "login";
                }
                ID_LOGIN => {
                    // The Login packet is ignored on purpose: the real server authenticates the
                    // client after the Transfer.
                    send_batch(
                        stream,
                        &[Frame {
                            id: ID_PLAY_STATUS,
                            payload: TPL_PLAY_STATUS_OK.to_vec(),
                        }],
                        compressed,
                        deadline,
                        waiting_for,
                    )
                    .await?;
                    send_batch(
                        stream,
                        &[Frame {
                            id: ID_RESOURCE_PACKS_INFO,
                            payload: TPL_PACKS_INFO.to_vec(),
                        }],
                        compressed,
                        deadline,
                        waiting_for,
                    )
                    .await?;
                    waiting_for = "resource pack response";
                }
                ID_RESOURCE_PACK_CLIENT_RESPONSE => {
                    let Some(&status) = frame.payload.first() else {
                        bail!("empty resource pack response");
                    };
                    // Status is a varuint32 (0 refused, 1 send packs, 2 all packs downloaded,
                    // 3 stack finished) followed by its name as a string.
                    match status {
                        0 => bail!("console refused resource packs"),
                        3 => {
                            send_batch(
                                stream,
                                &[
                                    Frame {
                                        id: ID_UNKNOWN_313,
                                        payload: TPL_313.to_vec(),
                                    },
                                    Frame {
                                        id: ID_UNKNOWN_337,
                                        payload: TPL_337.to_vec(),
                                    },
                                    Frame {
                                        id: ID_START_GAME,
                                        payload: TPL_START_GAME.to_vec(),
                                    },
                                    Frame {
                                        id: ID_ITEM_REGISTRY,
                                        payload: TPL_ITEM_REGISTRY.to_vec(),
                                    },
                                ],
                                compressed,
                                deadline,
                                waiting_for,
                            )
                            .await?;
                            waiting_for = "chunk radius request";
                        }
                        _ => {
                            // 1: send packs (none offered), 2: all packs downloaded
                            send_batch(
                                stream,
                                &[Frame {
                                    id: ID_RESOURCE_PACK_STACK,
                                    payload: TPL_PACK_STACK.to_vec(),
                                }],
                                compressed,
                                deadline,
                                waiting_for,
                            )
                            .await?;
                            waiting_for = "resource pack completion";
                        }
                    }
                }
                ID_REQUEST_CHUNK_RADIUS => {
                    send_batch(
                        stream,
                        &[
                            Frame {
                                id: ID_CHUNK_RADIUS_UPDATED,
                                payload: TPL_CHUNK_RADIUS.to_vec(),
                            },
                            Frame {
                                id: ID_PLAY_STATUS,
                                payload: TPL_PLAY_STATUS_SPAWN.to_vec(),
                            },
                            Frame {
                                id: ID_UNKNOWN_145,
                                payload: TPL_145.to_vec(),
                            },
                        ],
                        compressed,
                        deadline,
                        waiting_for,
                    )
                    .await?;
                    spawn_sent = true;
                    waiting_for = "spawn confirmation";
                }
                ID_SET_LOCAL_PLAYER_AS_INITIALISED | ID_PLAYER_AUTH_INPUT => {
                    // A client sending gameplay input after PlayerSpawn is ready for Transfer,
                    // even if its explicit initialization packet was not received.
                    if !spawn_sent {
                        continue;
                    }
                    let payload = transfer_payload(host, port, client_protocol)?;
                    send_batch(
                        stream,
                        &[Frame {
                            id: ID_TRANSFER,
                            payload,
                        }],
                        compressed,
                        deadline,
                        waiting_for,
                    )
                    .await?;
                    return Ok(());
                }
                _ => {}
            }
        }
    }
}

async fn send_batch<S>(
    stream: &mut S,
    frames: &[Frame],
    compressed: bool,
    deadline: tokio::time::Instant,
    waiting_for: &str,
) -> Result<()>
where
    S: PacketTransport + ?Sized,
{
    let batch = encode_batch(frames, compressed)?;
    timeout_at(deadline, stream.write_packet(&batch))
        .await
        .map_err(|_| anyhow::anyhow!("waiting for {waiting_for}: writing packet timed out"))
        .and_then(|result| result)
        .with_context(|| {
            format!(
                "waiting for {waiting_for}: send packet {}",
                frames.first().map_or(0, |frame| frame.id)
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[derive(Default)]
    struct TestTransport {
        requests: VecDeque<Vec<u8>>,
        writes: Vec<Vec<u8>>,
        compressed: bool,
        spawn_sent: bool,
        transfer_written: bool,
        hang_read: bool,
        hang_write: bool,
        fail_write_after_transfer: bool,
    }

    impl TestTransport {
        fn with_requests(requests: impl IntoIterator<Item = Vec<u8>>) -> Self {
            Self {
                requests: requests.into_iter().collect(),
                ..Self::default()
            }
        }
    }

    impl PacketTransport for TestTransport {
        async fn read_packet(&mut self) -> Result<Vec<u8>> {
            if self.hang_read {
                return std::future::pending().await;
            }
            self.requests
                .pop_front()
                .context("test transport ran out of requests")
        }

        async fn write_packet(&mut self, packet: &[u8]) -> Result<()> {
            if self.hang_write {
                return std::future::pending().await;
            }
            self.writes.push(packet.to_vec());
            let frames = decode_batch(packet, self.compressed)?;
            for frame in frames {
                match frame.id {
                    ID_NETWORK_SETTINGS => self.compressed = true,
                    ID_PLAY_STATUS if frame.payload == TPL_PLAY_STATUS_SPAWN => {
                        self.spawn_sent = true;
                    }
                    ID_TRANSFER => {
                        assert!(self.spawn_sent, "Transfer before PlayerSpawn");
                        assert!(
                            self.requests.is_empty(),
                            "Transfer before the client confirmed spawn"
                        );
                        self.transfer_written = true;
                        if self.fail_write_after_transfer {
                            anyhow::bail!("transfer written");
                        }
                    }
                    _ => {}
                }
            }
            Ok(())
        }
    }

    fn request_batches(confirmation: u32) -> Vec<Vec<u8>> {
        let requests = [
            (ID_REQUEST_NETWORK_SETTINGS, &[0, 0, 8, 0xd3][..]),
            (ID_LOGIN, &[][..]),
            (ID_RESOURCE_PACK_CLIENT_RESPONSE, &[2][..]),
            (ID_RESOURCE_PACK_CLIENT_RESPONSE, &[3][..]),
            (confirmation, &[][..]), // Early confirmation must not transfer.
            (ID_REQUEST_CHUNK_RADIUS, &[][..]),
            (confirmation, &[][..]),
        ];
        requests
            .into_iter()
            .enumerate()
            .map(|(i, (id, payload))| {
                encode_batch(
                    &[Frame {
                        id,
                        payload: payload.to_vec(),
                    }],
                    i != 0,
                )
                .unwrap()
            })
            .collect()
    }

    #[test]
    fn network_settings_and_transfer_2259_boundary() {
        assert_eq!(network_settings_payload(2258).len(), 10);
        assert_eq!(&network_settings_payload(2258)[9..], &[0]);
        assert_eq!(network_settings_payload(2259).len(), 11);
        assert_eq!(network_settings_payload(2259)[10], 0);

        let old = transfer_payload("bedrock.example.com", 19132, 2258).unwrap();
        let new = transfer_payload("bedrock.example.com", 19132, 2259).unwrap();
        let host_len = 1 + "bedrock.example.com".len();
        assert_eq!(old.len(), host_len + 2 + 2);
        assert_eq!(new.len(), host_len + 2 + 3);
        assert_eq!(&new[..old.len()], &old[..]);
        assert_eq!(new.last(), Some(&0));
        // Port little-endian, reload-world and no-gathering-join flags.
        assert_eq!(&old[host_len..host_len + 2], &19132u16.to_le_bytes());
        assert_eq!(&old[host_len + 2..], &[0, 0]);
    }

    #[test]
    fn long_transfer_host_uses_varint_length() {
        let host = "a".repeat(130);
        let payload = transfer_payload(&host, 19132, 2258).unwrap();
        assert_eq!(&payload[..2], &[0x82, 0x01]);
        assert_eq!(&payload[2..132], host.as_bytes());
        assert!(transfer_payload("", 19132, 2258).is_err());
    }

    #[test]
    fn batch_compression_threshold_and_raw_deflate() {
        let small = encode_batch(
            &[Frame {
                id: ID_PLAY_STATUS,
                payload: TPL_PLAY_STATUS_OK.to_vec(),
            }],
            true,
        )
        .unwrap();
        assert_eq!(small[0], 0xff);
        assert_eq!(decode_batch(&small, true).unwrap()[0].id, ID_PLAY_STATUS);

        let payload = vec![b'x'; 300];
        let large = encode_batch(
            &[Frame {
                id: ID_START_GAME,
                payload: payload.clone(),
            }],
            true,
        )
        .unwrap();
        assert_eq!(large[0], 0x00);
        // Go compress/flate output is raw DEFLATE (starts with a deflate block header, no zlib).
        let decoded = decode_batch(&large, true).unwrap();
        assert_eq!(decoded[0].id, ID_START_GAME);
        assert_eq!(decoded[0].payload, payload);
    }

    #[test]
    fn decompression_is_bounded() {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::new(6));
        let zeros = vec![0u8; MAX_BATCH_SIZE + 1];
        encoder.write_all(&zeros).unwrap();
        let deflated = encoder.finish().unwrap();
        let mut batch = vec![0x00];
        batch.extend_from_slice(&deflated);
        let err = decode_batch(&batch, true).unwrap_err();
        assert!(err.to_string().contains("batch too large"), "{err:#}");

        // Oversized compressed input is rejected before inflating.
        let oversized = vec![0u8; MAX_BATCH_SIZE + 1];
        let err = decode_batch(&oversized, true).unwrap_err();
        assert!(err.to_string().contains("batch too large"), "{err:#}");
    }

    #[test]
    fn malformed_batches_are_rejected() {
        assert!(decode_batch(&[], true).is_err());
        assert!(decode_batch(&[0x01, 0], true).is_err());
        assert!(decode_batch(&[0xff, 0x00], true).is_err()); // zero-length packet
        assert!(decode_batch(&[0xff, 0x05, 0x01], true).is_err()); // truncated packet
        assert!(decode_batch(&[0xff, 0xff], true).is_err()); // truncated varint
        assert!(decode_batch(&[0xff, 0x80, 0x80, 0x80, 0x80, 0x80], true).is_err());
    }

    #[tokio::test]
    async fn transfers_after_spawn_for_init_and_auth_input() {
        for confirmation in [ID_SET_LOCAL_PLAYER_AS_INITIALISED, ID_PLAYER_AUTH_INPUT] {
            let mut transport = TestTransport::with_requests(request_batches(confirmation));
            transfer(&mut transport, "bedrock.example.com", 19132, 2259)
                .await
                .unwrap();
            assert!(transport.transfer_written);
            assert_eq!(transport.requests.len(), 0);

            // NetworkSettings is uncompressed; following batches use the compression selector.
            let first = decode_batch(&transport.writes[0], false).unwrap();
            assert_eq!(first[0].id, ID_NETWORK_SETTINGS);
            assert_eq!(first[0].payload.len(), 11);
            assert_eq!(transport.writes[1][0], 0xff);

            let transfer_batch = decode_batch(transport.writes.last().unwrap(), true).unwrap();
            assert_eq!(transfer_batch.len(), 1);
            assert_eq!(transfer_batch[0].id, ID_TRANSFER);
            let expected = transfer_payload("bedrock.example.com", 19132, 2259).unwrap();
            assert_eq!(transfer_batch[0].payload, expected);
        }
    }

    #[tokio::test]
    async fn old_protocol_uses_pre_2259_payloads() {
        let mut batches = vec![
            encode_batch(
                &[Frame {
                    id: ID_REQUEST_NETWORK_SETTINGS,
                    payload: 2225u32.to_be_bytes().to_vec(),
                }],
                false,
            )
            .unwrap(),
        ];
        batches.extend(
            request_batches(ID_SET_LOCAL_PLAYER_AS_INITIALISED)
                .into_iter()
                .skip(1),
        );
        let mut transport = TestTransport::with_requests(batches);
        transfer(&mut transport, "bedrock.example.com", 19132, 2259)
            .await
            .unwrap();
        let settings = decode_batch(&transport.writes[0], false).unwrap();
        assert_eq!(settings[0].payload.len(), 10);
        let transfer_batch = decode_batch(transport.writes.last().unwrap(), true).unwrap();
        assert_eq!(
            transfer_batch[0].payload,
            transfer_payload("bedrock.example.com", 19132, 2225).unwrap()
        );
        assert_eq!(transfer_batch[0].payload.len(), 24);
    }

    #[tokio::test]
    async fn late_spawn_does_not_prevent_transfer() {
        // A confirmation before RequestChunkRadius is ignored; a new one after spawn works.
        let mut transport = TestTransport::with_requests(request_batches(ID_PLAYER_AUTH_INPUT));
        transfer(&mut transport, "bedrock.example.com", 19132, 2259)
            .await
            .unwrap();
        assert!(transport.transfer_written);
    }

    #[tokio::test]
    async fn read_deadline_reports_waiting_stage() {
        let mut transport = TestTransport {
            hang_read: true,
            ..TestTransport::default()
        };
        let err = transfer_with_timeout(
            &mut transport,
            "bedrock.example.com",
            19132,
            2259,
            Duration::from_millis(20),
        )
        .await
        .unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("network settings request"), "{text}");
        assert!(text.contains("timed out"), "{text}");
    }

    #[tokio::test]
    async fn write_deadline_is_bounded() {
        let mut transport = TestTransport::with_requests(vec![
            encode_batch(
                &[Frame {
                    id: ID_REQUEST_NETWORK_SETTINGS,
                    payload: 2259u32.to_be_bytes().to_vec(),
                }],
                false,
            )
            .unwrap(),
        ]);
        transport.hang_write = true;
        let err = transfer_with_timeout(
            &mut transport,
            "bedrock.example.com",
            19132,
            2259,
            Duration::from_millis(20),
        )
        .await
        .unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("timed out"), "{text}");
    }

    #[tokio::test]
    async fn write_error_is_propagated_after_transfer() {
        let mut transport = TestTransport::with_requests(request_batches(ID_PLAYER_AUTH_INPUT));
        transport.fail_write_after_transfer = true;
        let err = transfer(&mut transport, "bedrock.example.com", 19132, 2259)
            .await
            .unwrap_err();
        assert!(format!("{err:#}").contains("transfer written"));
        assert!(transport.transfer_written);
    }

    fn unhex(hex: &str) -> Vec<u8> {
        let bytes = hex.as_bytes();
        assert_eq!(bytes.len() % 2, 0);
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| (hex_digit(pair[0]) << 4) | hex_digit(pair[1]))
            .collect()
    }

    #[derive(Default)]
    struct RecordingTransport {
        requests: VecDeque<Vec<u8>>,
        writes: Vec<Vec<u8>>,
    }

    impl PacketTransport for RecordingTransport {
        async fn read_packet(&mut self) -> Result<Vec<u8>> {
            self.requests
                .pop_front()
                .context("fixture transport ran out of requests")
        }

        async fn write_packet(&mut self, packet: &[u8]) -> Result<()> {
            self.writes.push(packet.to_vec());
            Ok(())
        }
    }

    #[test]
    fn known_request_and_raw_deflate_fixtures_decode_independently() {
        // RequestNetworkSettings (id 193, varint c1 01) announcing protocol 2259 (0x08d3),
        // framed as one uncompressed batch packet with no compression selector.
        let request = unhex("06c101000008d3");
        let frames = decode_batch(&request, false).unwrap();
        assert_eq!(
            frames,
            vec![Frame {
                id: ID_REQUEST_NETWORK_SETTINGS,
                payload: vec![0x00, 0x00, 0x08, 0xd3],
            }]
        );

        // Raw DEFLATE (no zlib header/trailer) of a 320-byte two-frame batch, generated with
        // zlib -15. Frame 11 has 300 bytes ((i*7+3) mod 256); frame 85 has "fixture.example".
        // These opaque payloads test batch framing, not complete StartGame/Transfer packets.
        let mut fixture = vec![0x00];
        fixture.extend_from_slice(&unhex("5bcbc4cdcc252821afa66b62ede419101e979a535cd5d8d13f6dee92d59b761e387eeeea9dc7af3efef8cfc62b22ada469606ee7ea131c9598915f56dbd23d69e682e5ebb6ee397ceae28dfbcfde7ef9cdc429202ea7aa636ce5e8e11f169b925d54d9d0de3775cee2551b77ec3f76f6caed472f3f7cffc7ca232ca5a8a16f66ebe21d1499909e575ad3dc3571c6fc656bb7ec3e74f2c2f57b4fdf7cfec5c8c12f26aba26d64e9e0ee171a939c555851dfd63b65f6a2951bb6ef3b7ae6f2ad872fde7ffbcbc22d24a9a0ae676ae3ec1518119f965b52ddd43961fabca56b36ef3a78e2fcb5bb4f5e7ffac9c0ce272aa3ac656861efe61b129d9459505ed7da3379d6c215ebb7ed3d72fad2cd07cfdf7dfd438aff0542d3322b4a4a8b52f5522b12730b725201"));
        let frames = decode_batch(&fixture, true).unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].id, ID_START_GAME);
        assert_eq!(
            frames[0].payload,
            (0..300)
                .map(|i| ((i * 7 + 3) % 256) as u8)
                .collect::<Vec<_>>()
        );
        assert_eq!(frames[1].id, ID_TRANSFER);
        assert_eq!(frames[1].payload, b"fixture.example");
    }

    #[test]
    fn request_network_settings_header_masks_nonzero_subclient_bits() {
        // Game packet header is a varuint32: 10-bit packet ID, 2-bit sender sub-client ID, and
        // 2-bit target sub-client ID. Source:
        // https://wiki.bedrock.dev/servers/bedrock#gamepacket-header
        // These are fixed varint headers for ID 193 (0x0c1) across all 16 sender/target pairs,
        // indexed by target * 4 + sender. This regression covers only ID extraction and batch
        // framing with those bits set; it does not model a complete split-screen session or claim
        // console capture/support.
        const HEADERS: [&str; 16] = [
            "c101", "c109", "c111", "c119", "c121", "c129", "c131", "c139", "c141", "c149", "c151",
            "c159", "c161", "c169", "c171", "c179",
        ];
        let expected_payload = 2259u32.to_be_bytes().to_vec();
        for target in 0u32..4 {
            for sender in 0u32..4 {
                let index = (target * 4 + sender) as usize;
                let header = unhex(HEADERS[index]);
                let header_value = u32::from(header[0] & 0x7f) | (u32::from(header[1]) << 7);
                assert_eq!(header_value & 0x3ff, ID_REQUEST_NETWORK_SETTINGS);
                assert_eq!((header_value >> 10) & 0x3, sender);
                assert_eq!((header_value >> 12) & 0x3, target);

                // Packet length 6: 2-byte header plus 4-byte protocol 2259 payload.
                let mut uncompressed = vec![0x06];
                uncompressed.extend_from_slice(&header);
                uncompressed.extend_from_slice(&expected_payload);
                let expected = vec![Frame {
                    id: ID_REQUEST_NETWORK_SETTINGS,
                    payload: expected_payload.clone(),
                }];
                assert_eq!(decode_batch(&uncompressed, false).unwrap(), expected);

                // Same batch after compression is enabled, wrapped with selector 0xff.
                let mut wrapped = vec![0xff];
                wrapped.extend_from_slice(&uncompressed);
                assert_eq!(decode_batch(&wrapped, true).unwrap(), expected);
            }
        }
    }

    #[tokio::test]
    async fn join_sequence_serializes_fixed_network_settings_and_transfer_bytes() {
        // Independently framed client batches (Bedrock packet length, packet id, payload).
        // Inputs contain only fields consumed by this join state machine, not full client logins.
        let client_batches = [
            "ff0101",   // Login (compression selector 0xff)
            "ff020802", // ResourcePackClientResponse: send packs
            "ff020803", // ResourcePackClientResponse: stack finished
            "ff0171",   // SetLocalPlayerAsInitialised (pre-spawn)
            "ff0145",   // RequestChunkRadius
            "ff0171",   // SetLocalPlayerAsInitialised (post-spawn)
        ];
        for (request_hex, protocol) in [("06c101000008d3", 2259u32), ("06c101000008d2", 2258u32)] {
            let mut batches = vec![unhex(request_hex)];
            batches.extend(client_batches.iter().map(|hex| unhex(hex)));
            let mut transport = RecordingTransport {
                requests: batches.into_iter().collect(),
                writes: Vec::new(),
            };
            // A fallback protocol that disagrees with the request confirms the request wins.
            transfer(&mut transport, "bedrock.example.com", 19132, 2259)
                .await
                .unwrap();
            assert_eq!(transport.requests.len(), 0);
            assert_eq!(transport.writes.len(), 7);

            let expected_settings = if protocol >= PROTOCOL_2670 {
                unhex("0d8f010001000000000000000000")
            } else {
                unhex("0c8f0100010000000000000000")
            };
            let expected_transfer = if protocol >= PROTOCOL_2670 {
                // selector 0xff, packet len 26, id 85, host len 19, host, port LE, 3 flags
                unhex("ff1a5513626564726f636b2e6578616d706c652e636f6dbc4a000000")
            } else {
                unhex("ff195513626564726f636b2e6578616d706c652e636f6dbc4a0000")
            };

            assert_eq!(transport.writes[0], expected_settings);
            assert_eq!(transport.writes[6], expected_transfer);
        }
    }

    #[tokio::test]
    async fn refused_resource_packs_fail() {
        let mut transport = TestTransport::with_requests(vec![
            encode_batch(
                &[Frame {
                    id: ID_REQUEST_NETWORK_SETTINGS,
                    payload: 2259u32.to_be_bytes().to_vec(),
                }],
                false,
            )
            .unwrap(),
            encode_batch(
                &[Frame {
                    id: ID_LOGIN,
                    payload: Vec::new(),
                }],
                true,
            )
            .unwrap(),
            encode_batch(
                &[Frame {
                    id: ID_RESOURCE_PACK_CLIENT_RESPONSE,
                    payload: vec![0],
                }],
                true,
            )
            .unwrap(),
        ]);
        let err = transfer(&mut transport, "bedrock.example.com", 19132, 2259)
            .await
            .unwrap_err();
        assert!(format!("{err:#}").contains("refused resource packs"));
    }
}
