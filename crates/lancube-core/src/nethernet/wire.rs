// NetherNet LAN discovery/signaling wire codec, ported from NetherNetProxy
// cmd/nethernet-proxy/nethernet.go at revision 2dd77a2c34402c264b5da4b495ce7adc0a32b390
// and the local LANCube helper patch (wrapped.go, advertisement_test.go, wrapped_test.go).
//
// NetherNetProxy is Copyright (c) 2026 FlowLabsWorks and licensed under the MIT License.
// Protocol formats were implemented with the help of df-mc/nethernet-spec and
// df-mc/go-nethernet (both MIT). Only the ordinary wire layout is reproduced here; the
// discovery envelope uses established RustCrypto AES-256/HMAC-SHA256 implementations.
//
// This module owns no sockets, event loop, timers, or WebRTC state.

use aes::Aes256;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit, generic_array::GenericArray};
use anyhow::{Context, Result, bail, ensure};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

pub(crate) const DISCOVERY_VERSION: u64 = 1;

const KIND_REQUEST: u16 = 0;
const KIND_RESPONSE: u16 = 1;
const KIND_MESSAGE: u16 = 2;
const KIND_RELIABLE: u16 = 3;
const KIND_ACK: u16 = 4;

const AES_BLOCK_SIZE: usize = 16;
const HMAC_SIZE: usize = 32;
// length (u16), kind (u16), sender (u64), discovery version (u64)
const HEADER_SIZE: usize = 2 + 2 + 8 + 8;
const RELIABLE_HEADER_SIZE: usize = 8 * 3;
const MESSAGE_PREFIX_SIZE: usize = 8 + 4;
const MAX_DATAGRAM_SIZE: usize = 16 * 1024;

type HmacSha256 = Hmac<Sha256>;

fn hmac_sha256(key: &[u8; 32]) -> HmacSha256 {
    <HmacSha256 as Mac>::new_from_slice(key).expect("HMAC-SHA256 accepts any key length")
}

/// The type field of a NetherNet LAN discovery packet.
///
/// Opening a reliable packet exposes its embedded message as `PacketKind::Message`
/// with `DiscoveryPacket::reliable` set, matching the reference helper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PacketKind {
    Request,
    Response,
    Message,
    Ack,
}

impl PacketKind {
    fn to_wire(self) -> u16 {
        match self {
            Self::Request => KIND_REQUEST,
            Self::Response => KIND_RESPONSE,
            Self::Message => KIND_MESSAGE,
            Self::Ack => KIND_ACK,
        }
    }
}

/// A decrypted NetherNet LAN discovery or signaling packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiscoveryPacket {
    pub(crate) kind: PacketKind,
    pub(crate) sender: u64,
    pub(crate) version: u64,
    /// Present for messages, reliable messages, and acknowledgements.
    pub(crate) recipient: u64,
    /// Signaling text for message packets; empty for other kinds.
    pub(crate) data: String,
    /// True when the outer packet was reliable and `kind` is its message.
    pub(crate) reliable: bool,
    pub(crate) nonce: u64,
    pub(crate) sequence: u64,
}

/// The format-7 "ServerData" LAN advertisement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerCard {
    pub name: String,
    pub protocol: i32,
    pub version: String,
    pub level: String,
    pub players: i32,
    pub max: i32,
    pub game_type: i32,
    pub editor_world: bool,
    pub hardcore: bool,
    /// The upstream authenticates after Transfer, so a LAN advert does not ask for online auth.
    pub accepts_online_auth: bool,
    pub accepts_self_signed_auth: bool,
    pub nonce: String,
    /// 4 = LAN.
    pub connection_type: i32,
}

impl Default for ServerCard {
    fn default() -> Self {
        Self {
            name: String::new(),
            protocol: 0,
            version: String::new(),
            level: String::new(),
            players: 0,
            max: 0,
            game_type: 0,
            editor_world: false,
            hardcore: false,
            accepts_online_auth: false,
            accepts_self_signed_auth: true,
            nonce: String::new(),
            connection_type: 4,
        }
    }
}

impl ServerCard {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        name: impl Into<String>,
        version: impl Into<String>,
        level: impl Into<String>,
        nonce: impl Into<String>,
        protocol: i32,
        players: i32,
        max: i32,
        game_type: i32,
    ) -> Self {
        Self {
            name: name.into(),
            protocol,
            version: version.into(),
            level: level.into(),
            players,
            max,
            game_type,
            nonce: nonce.into(),
            ..Self::default()
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.push(7);
        put_string(&mut out, &self.name);
        put_varint32(&mut out, self.protocol);
        put_string(&mut out, &self.version);
        put_string(&mut out, &self.level);
        put_varint32(&mut out, self.players);
        put_varint32(&mut out, self.max);
        put_varint32(&mut out, self.game_type);
        out.push(self.editor_world as u8);
        out.push(self.hardcore as u8);
        out.push(self.accepts_online_auth as u8);
        out.push(self.accepts_self_signed_auth as u8);
        put_string(&mut out, &self.nonce);
        put_varint32(&mut out, self.connection_type);
        out
    }

    pub fn decode(data: &[u8]) -> Result<Self> {
        let mut input = data;
        let format = read_u8(&mut input)?;
        ensure!(format == 7, "unsupported LAN advertisement format {format}");
        let name = read_string(&mut input)?;
        let protocol = read_varint32(&mut input)?;
        let version = read_string(&mut input)?;
        let level = read_string(&mut input)?;
        let players = read_varint32(&mut input)?;
        let max = read_varint32(&mut input)?;
        let game_type = read_varint32(&mut input)?;
        let editor_world = read_bool(&mut input)?;
        let hardcore = read_bool(&mut input)?;
        let accepts_online_auth = read_bool(&mut input)?;
        let accepts_self_signed_auth = read_bool(&mut input)?;
        let nonce = read_string(&mut input)?;
        let connection_type = read_varint32(&mut input)?;
        ensure!(input.is_empty(), "trailing bytes in LAN advertisement");
        Ok(Self {
            name,
            protocol,
            version,
            level,
            players,
            max,
            game_type,
            editor_world,
            hardcore,
            accepts_online_auth,
            accepts_self_signed_auth,
            nonce,
            connection_type,
        })
    }
}

/// Decrypt, authenticate, and parse one NetherNet LAN discovery datagram.
pub(crate) fn open_packet(bytes: &[u8]) -> Result<DiscoveryPacket> {
    ensure!(
        (HMAC_SIZE + AES_BLOCK_SIZE..=MAX_DATAGRAM_SIZE).contains(&bytes.len()),
        "bad packet length"
    );
    ensure!(
        (bytes.len() - HMAC_SIZE).is_multiple_of(AES_BLOCK_SIZE),
        "bad packet length"
    );

    let mut plaintext = ecb_crypt(&bytes[HMAC_SIZE..], false)?;
    let padding = *plaintext
        .last()
        .context("unexpected end of discovery packet")? as usize;
    ensure!(
        padding != 0 && padding <= AES_BLOCK_SIZE && padding <= plaintext.len(),
        "bad padding"
    );
    plaintext.truncate(plaintext.len() - padding);

    let mut mac = hmac_sha256(&discovery_key());
    mac.update(&plaintext);
    mac.verify_slice(&bytes[..HMAC_SIZE])
        .map_err(|_| anyhow::anyhow!("checksum mismatch"))?;

    // The reference skips the leading declared length (old clients wrote a different value).
    ensure!(
        plaintext.len() >= HEADER_SIZE,
        "unexpected end of discovery packet"
    );
    let kind_wire = u16::from_le_bytes([plaintext[2], plaintext[3]]);
    let sender = u64::from_le_bytes(plaintext[4..12].try_into().unwrap());
    let version = u64::from_le_bytes(plaintext[12..20].try_into().unwrap());
    let body = &plaintext[HEADER_SIZE..];

    let mut packet = DiscoveryPacket {
        kind: PacketKind::Request,
        sender,
        version,
        recipient: 0,
        data: String::new(),
        reliable: false,
        nonce: 0,
        sequence: 0,
    };

    match kind_wire {
        KIND_REQUEST => packet.kind = PacketKind::Request,
        KIND_RESPONSE => {
            packet.kind = PacketKind::Response;
            decode_response_body(body).context("invalid LAN discovery response")?;
        }
        KIND_MESSAGE => {
            packet.kind = PacketKind::Message;
            let (recipient, data) = parse_message_body(body)?;
            packet.recipient = recipient;
            packet.data = data;
        }
        KIND_RELIABLE => {
            packet.kind = PacketKind::Message;
            packet.reliable = true;
            ensure!(
                body.len() >= RELIABLE_HEADER_SIZE,
                "unexpected end of reliable packet"
            );
            packet.recipient = u64::from_le_bytes(body[0..8].try_into().unwrap());
            packet.nonce = u64::from_le_bytes(body[8..16].try_into().unwrap());
            packet.sequence = u64::from_le_bytes(body[16..24].try_into().unwrap());
            packet.data = read_wrapped(packet.sender, packet.recipient, &body[24..])?;
        }
        KIND_ACK => {
            packet.kind = PacketKind::Ack;
            ensure!(
                body.len() >= RELIABLE_HEADER_SIZE,
                "unexpected end of acknowledgement"
            );
            packet.recipient = u64::from_le_bytes(body[0..8].try_into().unwrap());
            packet.nonce = u64::from_le_bytes(body[8..16].try_into().unwrap());
            packet.sequence = u64::from_le_bytes(body[16..24].try_into().unwrap());
        }
        other => bail!("unknown LAN discovery packet kind {other}"),
    }

    Ok(packet)
}

/// Seal an arbitrary body with the discovery envelope and the current discovery version.
#[allow(dead_code)]
pub(crate) fn seal_packet(kind: PacketKind, sender: u64, body: &[u8]) -> Result<Vec<u8>> {
    seal_packet_version(kind.to_wire(), sender, DISCOVERY_VERSION, body)
}

fn seal_packet_version(kind: u16, sender: u64, version: u64, body: &[u8]) -> Result<Vec<u8>> {
    let payload = packet_payload(kind, sender, version, body)?;
    let mut mac = hmac_sha256(&discovery_key());
    mac.update(&payload);
    let tag = mac.finalize().into_bytes();

    let padding = AES_BLOCK_SIZE - (payload.len() % AES_BLOCK_SIZE);
    ensure!(
        HMAC_SIZE + payload.len() + padding <= MAX_DATAGRAM_SIZE,
        "LAN discovery datagram too large"
    );
    let mut plaintext = payload;
    plaintext.resize(plaintext.len() + padding, padding as u8);
    let ciphertext = ecb_crypt(&plaintext, true)?;

    let mut out = Vec::with_capacity(HMAC_SIZE + ciphertext.len());
    out.extend_from_slice(&tag);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

fn packet_payload(kind: u16, sender: u64, version: u64, body: &[u8]) -> Result<Vec<u8>> {
    let total = HEADER_SIZE
        .checked_add(body.len())
        .context("LAN discovery packet too large")?;
    ensure!(total <= u16::MAX as usize, "LAN discovery packet too large");
    let mut payload = Vec::with_capacity(total);
    payload.extend_from_slice(&(total as u16).to_le_bytes());
    payload.extend_from_slice(&kind.to_le_bytes());
    payload.extend_from_slice(&sender.to_le_bytes());
    payload.extend_from_slice(&version.to_le_bytes());
    payload.extend_from_slice(body);
    Ok(payload)
}

fn discovery_key() -> [u8; 32] {
    Sha256::digest(0xdead_beefu64.to_le_bytes()).into()
}

fn ecb_crypt(data: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    ensure!(
        data.len().is_multiple_of(AES_BLOCK_SIZE),
        "ciphertext is not block aligned"
    );
    let key = discovery_key();
    let cipher = Aes256::new(GenericArray::from_slice(&key));
    let mut out = data.to_vec();
    for chunk in out.as_chunks_mut::<AES_BLOCK_SIZE>().0 {
        let block = GenericArray::from_mut_slice(&mut chunk[..]);
        if encrypt {
            cipher.encrypt_block(block);
        } else {
            cipher.decrypt_block(block);
        }
    }
    Ok(out)
}

/// Build an empty LAN discovery request.
#[allow(dead_code)]
pub(crate) fn build_request(sender: u64) -> Result<Vec<u8>> {
    seal_packet_version(KIND_REQUEST, sender, DISCOVERY_VERSION, &[])
}

/// Build a LAN discovery response containing the hex-encoded format-7 server card.
pub(crate) fn build_response(sender: u64, card: &ServerCard) -> Result<Vec<u8>> {
    let body = encode_response_body(card);
    seal_packet_version(KIND_RESPONSE, sender, DISCOVERY_VERSION, &body)
}

/// Build the LAN advertisement datagram for an upstream server's fetched metadata.
pub(crate) fn build_advertisement(
    sender: u64,
    metadata: &crate::metadata::Metadata,
    nonce: &str,
) -> anyhow::Result<Vec<u8>> {
    let protocol = i32::try_from(metadata.protocol).unwrap_or(i32::MAX);
    let players = metadata.players.min(i32::MAX as u64) as i32;
    let max = metadata.max_players.min(i32::MAX as u64) as i32;
    let card = ServerCard::new(
        "LANCube",
        metadata.version.as_str(),
        format!("LANCube: {}", metadata.name),
        nonce,
        protocol,
        players,
        max,
        metadata
            .game_type
            .as_i64()
            .and_then(|value| i32::try_from(value).ok())
            .unwrap_or_default(),
    );
    build_response(sender, &card)
}

fn encode_response_body(card: &ServerCard) -> Vec<u8> {
    let hex = hex_encode(&card.encode());
    let mut body = Vec::with_capacity(4 + hex.len());
    body.extend_from_slice(&(hex.len() as u32).to_le_bytes());
    body.extend_from_slice(hex.as_bytes());
    body
}

fn decode_response_body(body: &[u8]) -> Result<ServerCard> {
    ensure!(body.len() >= 4, "response body too short");
    let length = u32::from_le_bytes(body[0..4].try_into().unwrap()) as usize;
    ensure!(length <= body.len() - 4, "response shorter than declared");
    ensure!(length + 4 == body.len(), "trailing bytes in LAN response");
    let card = hex_decode(&body[4..4 + length])?;
    ServerCard::decode(&card)
}

fn message_body(recipient: u64, data: &str) -> Result<Vec<u8>> {
    let length: u32 = data.len().try_into().context("LAN message too long")?;
    let mut body = Vec::with_capacity(MESSAGE_PREFIX_SIZE + data.len());
    body.extend_from_slice(&recipient.to_le_bytes());
    body.extend_from_slice(&length.to_le_bytes());
    body.extend_from_slice(data.as_bytes());
    Ok(body)
}

fn parse_message_body(body: &[u8]) -> Result<(u64, String)> {
    ensure!(
        body.len() >= MESSAGE_PREFIX_SIZE,
        "message shorter than header"
    );
    let recipient = u64::from_le_bytes(body[0..8].try_into().unwrap());
    let length = u32::from_le_bytes(body[8..12].try_into().unwrap()) as usize;
    let data = &body[MESSAGE_PREFIX_SIZE..];
    // Vanilla may write more than the declared length; the signal simply continues.
    ensure!(length <= data.len(), "message shorter than declared");
    let data = String::from_utf8(data.to_vec()).context("invalid UTF-8 in LAN message")?;
    Ok((recipient, data))
}

/// Build an unreliable signaling message.
pub(crate) fn build_message(sender: u64, recipient: u64, data: &str) -> Result<Vec<u8>> {
    let body = message_body(recipient, data)?;
    seal_packet_version(KIND_MESSAGE, sender, DISCOVERY_VERSION, &body)
}

fn reliable_header(recipient: u64, nonce: u64, sequence: u64) -> Vec<u8> {
    let mut body = Vec::with_capacity(RELIABLE_HEADER_SIZE);
    body.extend_from_slice(&recipient.to_le_bytes());
    body.extend_from_slice(&nonce.to_le_bytes());
    body.extend_from_slice(&sequence.to_le_bytes());
    body
}

/// Build a reliable signaling message wrapping a complete embedded message header.
pub(crate) fn build_reliable(
    sender: u64,
    recipient: u64,
    nonce: u64,
    sequence: u64,
    data: &str,
) -> Result<Vec<u8>> {
    let inner_body = message_body(recipient, data)?;
    let inner = packet_payload(KIND_MESSAGE, sender, DISCOVERY_VERSION, &inner_body)?;
    let mut body = reliable_header(recipient, nonce, sequence);
    body.extend_from_slice(&inner);
    seal_packet_version(KIND_RELIABLE, sender, DISCOVERY_VERSION, &body)
}

/// Build an acknowledgement for a reliable packet.
pub(crate) fn build_ack(sender: u64, recipient: u64, nonce: u64, sequence: u64) -> Result<Vec<u8>> {
    let body = reliable_header(recipient, nonce, sequence);
    seal_packet_version(KIND_ACK, sender, DISCOVERY_VERSION, &body)
}

fn read_wrapped(sender: u64, recipient: u64, payload: &[u8]) -> Result<String> {
    let (first, mut tail) =
        read_wrapped_chunk(sender, recipient, payload).context("invalid embedded LAN message")?;
    let mut data = Vec::with_capacity(payload.len());
    data.extend_from_slice(first);
    while !tail.is_empty() {
        if let Some((chunk, remaining)) = read_wrapped_chunk(sender, recipient, tail) {
            data.extend_from_slice(chunk);
            tail = remaining;
        } else {
            // Some clients append the continuation directly, without another header.
            let mut raw = tail;
            while raw.last() == Some(&0) {
                raw = &raw[..raw.len() - 1];
            }
            data.extend_from_slice(raw);
            break;
        }
    }
    String::from_utf8(data).context("invalid UTF-8 in embedded LAN message")
}

/// Accept a reliable datagram embedding a full Message header (18 bytes), an older Message
/// header without the discovery version (10 bytes), or just the Message body.
fn read_wrapped_chunk(sender: u64, recipient: u64, payload: &[u8]) -> Option<(&[u8], &[u8])> {
    if payload.len() < 2 {
        return None;
    }
    let length = u16::from_le_bytes([payload[0], payload[1]]) as usize;
    if length < 2 || length > payload.len() {
        return None;
    }
    let embedded = &payload[2..length];
    for header_size in [18usize, 10, 0] {
        if embedded.len() < header_size + MESSAGE_PREFIX_SIZE {
            continue;
        }
        if header_size != 0 {
            let kind = u16::from_le_bytes([embedded[0], embedded[1]]);
            if kind != KIND_MESSAGE {
                continue;
            }
            let inner_sender = u64::from_le_bytes(embedded[2..10].try_into().unwrap());
            if inner_sender != sender {
                continue;
            }
        }
        let body = &embedded[header_size..];
        let inner_recipient = u64::from_le_bytes(body[0..8].try_into().unwrap());
        if inner_recipient != recipient {
            continue;
        }
        let text_length = u32::from_le_bytes(body[8..12].try_into().unwrap()) as usize;
        if text_length <= body.len() - MESSAGE_PREFIX_SIZE {
            return Some((&body[MESSAGE_PREFIX_SIZE..], &payload[length..]));
        }
    }
    None
}

fn put_string(out: &mut Vec<u8>, value: &str) {
    put_uvarint32(out, value.len() as u32);
    out.extend_from_slice(value.as_bytes());
}

fn put_varint32(out: &mut Vec<u8>, value: i32) {
    let mut zigzag = (value as u32) << 1;
    if value < 0 {
        zigzag = !zigzag;
    }
    put_uvarint32(out, zigzag);
}

fn put_uvarint32(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn read_u8(input: &mut &[u8]) -> Result<u8> {
    let (&byte, rest) = input.split_first().context("unexpected end of card")?;
    *input = rest;
    Ok(byte)
}

fn read_uvarint32(input: &mut &[u8]) -> Result<u32> {
    let mut value = 0u32;
    for index in 0..5 {
        let byte = read_u8(input)?;
        if index == 4 && byte & 0xf0 != 0 {
            bail!("bad varuint32");
        }
        value |= ((byte & 0x7f) as u32) << (7 * index);
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    bail!("bad varuint32")
}

fn read_varint32(input: &mut &[u8]) -> Result<i32> {
    let raw = read_uvarint32(input)?;
    Ok(((raw >> 1) as i32) ^ -((raw & 1) as i32))
}

fn read_string(input: &mut &[u8]) -> Result<String> {
    let length = read_uvarint32(input)? as usize;
    ensure!(length <= input.len(), "string exceeds card");
    let (bytes, rest) = input.split_at(length);
    *input = rest;
    String::from_utf8(bytes.to_vec()).context("invalid UTF-8 in LAN advertisement")
}

fn read_bool(input: &mut &[u8]) -> Result<bool> {
    match read_u8(input)? {
        0 => Ok(false),
        1 => Ok(true),
        other => bail!("invalid boolean {other} in LAN advertisement"),
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn hex_decode(text: &[u8]) -> Result<Vec<u8>> {
    fn digit(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }
    ensure!(text.len().is_multiple_of(2), "odd-length hex string");
    let mut out = Vec::with_capacity(text.len() / 2);
    for pair in text.as_chunks::<2>().0 {
        let high = digit(pair[0]).context("invalid hex digit")?;
        let low = digit(pair[1]).context("invalid hex digit")?;
        out.push((high << 4) | low);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_chunk(header_size: usize, sender: u64, recipient: u64, text: &str) -> Vec<u8> {
        let mut header = vec![0u8; header_size];
        if header_size > 0 {
            header[0..2].copy_from_slice(&KIND_MESSAGE.to_le_bytes());
            header[2..10].copy_from_slice(&sender.to_le_bytes());
        }
        let mut embedded = header;
        embedded.extend_from_slice(&message_body(recipient, text).unwrap());
        let mut chunk = Vec::with_capacity(2 + embedded.len());
        chunk.extend_from_slice(&((embedded.len() + 2) as u16).to_le_bytes());
        chunk.extend_from_slice(&embedded);
        chunk
    }

    #[test]
    fn wrapped_lan_offer_layouts() {
        const SENDER: u64 = 11;
        const RECIPIENT: u64 = 22;
        const NONCE: u64 = 33;
        const SEQUENCE: u64 = 44;
        const OFFER: &str = "CONNECTREQUEST 123 v=0\r\n";
        const CONTINUATION: &str = "a=mid:0\r\n";

        let mut full_with_raw = make_chunk(18, SENDER, RECIPIENT, OFFER);
        full_with_raw.extend_from_slice(CONTINUATION.as_bytes());

        let mut short_with_framed = make_chunk(10, SENDER, RECIPIENT, OFFER);
        short_with_framed.extend_from_slice(&make_chunk(10, SENDER, RECIPIENT, CONTINUATION));

        let body_only = make_chunk(0, SENDER, RECIPIENT, &(OFFER.to_owned() + CONTINUATION));

        for (name, wrapped) in [
            ("full header with raw continuation", full_with_raw),
            ("short header with framed continuation", short_with_framed),
            ("message body only", body_only),
        ] {
            let mut body = reliable_header(RECIPIENT, NONCE, SEQUENCE);
            body.extend_from_slice(&wrapped);
            let sealed =
                seal_packet_version(KIND_RELIABLE, SENDER, DISCOVERY_VERSION, &body).unwrap();
            let packet = open_packet(&sealed).unwrap();
            assert_eq!(packet.kind, PacketKind::Message, "{name}");
            assert!(packet.reliable, "{name}");
            assert_eq!(packet.sender, SENDER, "{name}");
            assert_eq!(packet.recipient, RECIPIENT, "{name}");
            assert_eq!(packet.nonce, NONCE, "{name}");
            assert_eq!(packet.sequence, SEQUENCE, "{name}");
            assert_eq!(
                packet.data,
                format!("{OFFER}{CONTINUATION}"),
                "{name}: offer text"
            );
        }
    }

    #[test]
    fn wrapped_message_rejects_mismatched_recipient_in_every_layout() {
        const SENDER: u64 = 11;
        const RECIPIENT: u64 = 22;
        const NONCE: u64 = 33;
        const SEQUENCE: u64 = 44;
        const OFFER: &str = "CONNECTREQUEST 123 v=0\r\n";

        for header_size in [18, 10, 0] {
            let chunk = make_chunk(header_size, SENDER, RECIPIENT, OFFER);
            // The outer reliable header addresses a different recipient than the inner message.
            let mut body = reliable_header(RECIPIENT + 1, NONCE, SEQUENCE);
            body.extend_from_slice(&chunk);
            let sealed =
                seal_packet_version(KIND_RELIABLE, SENDER, DISCOVERY_VERSION, &body).unwrap();
            assert!(
                open_packet(&sealed).is_err(),
                "accepted wrapped header size {header_size} addressed to a different recipient"
            );

            // The inner sender also has to match the outer sender when a header is present.
            if header_size != 0 {
                let wrong_sender = make_chunk(header_size, SENDER + 1, RECIPIENT, OFFER);
                let mut body = reliable_header(RECIPIENT, NONCE, SEQUENCE);
                body.extend_from_slice(&wrong_sender);
                let sealed =
                    seal_packet_version(KIND_RELIABLE, SENDER, DISCOVERY_VERSION, &body).unwrap();
                assert!(
                    open_packet(&sealed).is_err(),
                    "accepted wrapped header size {header_size} from a different sender"
                );
            }
        }
    }

    #[test]
    fn reliable_round_trip_and_ack() {
        let sealed = build_reliable(111, 222, 7, 3, "CONNECTREQUEST 5 hello world").unwrap();
        let packet = open_packet(&sealed).unwrap();
        assert_eq!(
            packet,
            DiscoveryPacket {
                kind: PacketKind::Message,
                sender: 111,
                version: DISCOVERY_VERSION,
                recipient: 222,
                data: "CONNECTREQUEST 5 hello world".to_owned(),
                reliable: true,
                nonce: 7,
                sequence: 3,
            }
        );

        let ack = open_packet(&build_ack(222, 111, 7, 3).unwrap()).unwrap();
        assert_eq!(ack.kind, PacketKind::Ack);
        assert!(!ack.reliable);
        assert_eq!(ack.sender, 222);
        assert_eq!(ack.version, DISCOVERY_VERSION);
        assert_eq!(ack.recipient, 111);
        assert_eq!(ack.nonce, 7);
        assert_eq!(ack.sequence, 3);
    }

    #[test]
    fn advertisement_uses_local_auth() {
        let card = ServerCard {
            nonce: "test".to_owned(),
            ..ServerCard::default()
        };
        // Format 7 ends with editor, hardcore, online auth, self-signed auth,
        // the length-prefixed nonce, and the LAN connection type (zigzag 4).
        let want = [0, 0, 0, 1, 4, b't', b'e', b's', b't', 8];
        let encoded = card.encode();
        assert!(
            encoded.ends_with(&want),
            "incorrect LAN advertisement auth flags: {encoded:02x?}"
        );
        let decoded = ServerCard::decode(&encoded).unwrap();
        assert_eq!(decoded, card);
        assert!(!decoded.accepts_online_auth);
        assert!(decoded.accepts_self_signed_auth);
        assert_eq!(decoded.connection_type, 4);
    }

    #[test]
    fn request_response_and_message_round_trip() {
        let request = open_packet(&build_request(1234).unwrap()).unwrap();
        assert_eq!(request.kind, PacketKind::Request);
        assert_eq!(request.sender, 1234);
        assert_eq!(request.version, DISCOVERY_VERSION);

        let card = ServerCard::new(
            "LANCube",
            "1.26.70",
            "LANCube: Test World",
            "00112233445566778899aabbccddeeff",
            2259,
            2,
            10,
            1,
        );
        let response = open_packet(&build_response(5678, &card).unwrap()).unwrap();
        assert_eq!(response.kind, PacketKind::Response);
        assert_eq!(response.sender, 5678);
        assert!(response.data.is_empty());

        let sealed = build_message(9, 10, "CONNECTRESPONSE 77 answer").unwrap();
        let message = open_packet(&sealed).unwrap();
        assert_eq!(message.kind, PacketKind::Message);
        assert!(!message.reliable);
        assert_eq!(message.sender, 9);
        assert_eq!(message.recipient, 10);
        assert_eq!(message.data, "CONNECTRESPONSE 77 answer");
    }

    #[test]
    fn legacy_version_is_preserved_and_unknown_kind_is_rejected() {
        let request = seal_packet_version(KIND_REQUEST, 42, 0, &[]).unwrap();
        let packet = open_packet(&request).unwrap();
        assert_eq!(packet.kind, PacketKind::Request);
        assert_eq!(packet.version, 0);

        let unknown = seal_packet_version(99, 42, 0, b"extra").unwrap();
        assert!(open_packet(&unknown).is_err());
    }

    #[test]
    fn go_generated_request_fixture_opens() {
        // Generated by the pinned NetherNetProxy sealPacket implementation (Go 1.25):
        // sealPacket(pktRequest, 1234, nil) with discoveryVersion 1.
        const FIXTURE: &str = "faacab4b38910bc48af9f656652b6c85e89691281bfb871e17a511f64f1d6ed8ce2aaa25e9fddeba6f3aa8c109226479ff0f8709e13bf6858e2051c321db615e";
        let bytes = hex_decode(FIXTURE.as_bytes()).unwrap();
        let packet = open_packet(&bytes).unwrap();
        assert_eq!(
            packet,
            DiscoveryPacket {
                kind: PacketKind::Request,
                sender: 1234,
                version: DISCOVERY_VERSION,
                recipient: 0,
                data: String::new(),
                reliable: false,
                nonce: 0,
                sequence: 0,
            }
        );
        assert_eq!(build_request(1234).unwrap(), bytes);
    }

    #[test]
    fn advertisement_helper_uses_metadata_and_local_auth() {
        let metadata = crate::metadata::Metadata {
            name: "Test World".to_owned(),
            version: "1.26.70".to_owned(),
            protocol: 2259,
            players: i32::MAX as u64 + 10,
            max_players: u64::MAX,
            game_type: 2.into(),
        };
        let sealed = build_advertisement(77, &metadata, "00112233").unwrap();
        let packet = open_packet(&sealed).unwrap();
        assert_eq!(packet.kind, PacketKind::Response);
        assert_eq!(packet.sender, 77);
        let expected = ServerCard::new(
            "LANCube",
            "1.26.70",
            "LANCube: Test World",
            "00112233",
            2259,
            i32::MAX,
            i32::MAX,
            2,
        );
        assert_eq!(sealed, build_response(77, &expected).unwrap());
    }

    #[test]
    fn message_length_rules_match_reference() {
        // Declared length shorter than actual data: remaining bytes still form the signal.
        let mut body = reliable_header(22, 1, 1);
        let mut embedded = Vec::new();
        embedded.extend_from_slice(&KIND_MESSAGE.to_le_bytes());
        embedded.extend_from_slice(&11u64.to_le_bytes());
        embedded.extend_from_slice(&DISCOVERY_VERSION.to_le_bytes());
        embedded.extend_from_slice(&22u64.to_le_bytes());
        embedded.extend_from_slice(&5u32.to_le_bytes());
        embedded.extend_from_slice(b"hello world");
        body.extend_from_slice(&((embedded.len() + 2) as u16).to_le_bytes());
        body.extend_from_slice(&embedded);
        let sealed = seal_packet_version(KIND_RELIABLE, 11, DISCOVERY_VERSION, &body).unwrap();
        assert_eq!(open_packet(&sealed).unwrap().data, "hello world");

        // Declared length longer than the data is rejected.
        let mut message = Vec::new();
        message.extend_from_slice(&22u64.to_le_bytes());
        message.extend_from_slice(&500u32.to_le_bytes());
        message.extend_from_slice(b"short");
        let sealed = seal_packet_version(KIND_MESSAGE, 11, DISCOVERY_VERSION, &message).unwrap();
        assert!(open_packet(&sealed).is_err());
    }

    #[test]
    fn envelope_rejects_bad_lengths_padding_and_checksum() {
        let sealed = build_request(1).unwrap();
        assert!(open_packet(&sealed[..HMAC_SIZE + AES_BLOCK_SIZE - 1]).is_err());
        assert!(open_packet(&sealed[..sealed.len() - 1]).is_err());

        let mut bad_checksum = sealed.clone();
        bad_checksum[0] ^= 0x01;
        assert!(open_packet(&bad_checksum).is_err());

        // Build a valid MAC over a payload whose PKCS#7 padding byte is invalid.
        for bad_padding in [0u8, 17u8] {
            let payload = packet_payload(KIND_REQUEST, 1, DISCOVERY_VERSION, &[]).unwrap();
            let mut padded = payload.clone();
            let padding = AES_BLOCK_SIZE - payload.len() % AES_BLOCK_SIZE;
            padded.resize(padded.len() + padding, padding as u8);
            *padded.last_mut().unwrap() = bad_padding;
            let mut mac = hmac_sha256(&discovery_key());
            mac.update(&payload);
            let tag = mac.finalize().into_bytes();
            let mut datagram = Vec::new();
            datagram.extend_from_slice(&tag);
            datagram.extend_from_slice(&ecb_crypt(&padded, true).unwrap());
            assert!(open_packet(&datagram).is_err());
        }
    }

    #[test]
    fn card_codec_rejects_malformed_ads_and_handles_signed_varints() {
        let mut card = ServerCard {
            name: "LANCube".to_owned(),
            protocol: 2259,
            version: "1.26.70".to_owned(),
            level: "LANCube: Test".to_owned(),
            players: 1,
            max: 20,
            game_type: -1,
            nonce: "00ff".to_owned(),
            ..ServerCard::default()
        };
        let encoded = card.encode();
        assert_eq!(ServerCard::decode(&encoded).unwrap(), card);
        card.connection_type = -7;
        let encoded = card.encode();
        assert_eq!(ServerCard::decode(&encoded).unwrap(), card);

        assert!(ServerCard::decode(&[]).is_err());
        assert!(ServerCard::decode(&[6]).is_err()); // unsupported format
        assert!(ServerCard::decode(&encoded[..encoded.len() - 1]).is_err());
        let mut trailing = encoded.clone();
        trailing.push(0);
        assert!(ServerCard::decode(&trailing).is_err());
        let mut bad_bool = vec![7];
        bad_bool.push(0); // name length
        bad_bool.push(0); // protocol
        bad_bool.push(0); // version length
        bad_bool.push(0); // level length
        bad_bool.push(0); // players
        bad_bool.push(0); // max
        bad_bool.push(0); // game type
        bad_bool.push(2); // invalid editor bool
        assert!(ServerCard::decode(&bad_bool).is_err());

        let response = encode_response_body(&card);
        assert!(decode_response_body(&response).is_ok());
        assert!(decode_response_body(&response[..response.len() - 1]).is_err());
        let mut bad_hex = response.clone();
        bad_hex[4] = b'z';
        assert!(decode_response_body(&bad_hex).is_err());
    }

    /// Fixed wire vectors generated independently by the pinned NetherNetProxy Go encoder:
    /// `sealPacket`, `buildResponse`, `buildMessage`, `buildReliable`, and `buildAck` from
    /// `cmd/nethernet-proxy/nethernet.go` at revision 2dd77a2 (the standalone
    /// generator supplied the standard unsigned-varint helper for card encoding). The card and
    /// response vectors include the local helper patch changing advertisement online-auth from
    /// 1 to 0. These are synthetic upstream-encoder fixtures, not packet captures.
    mod upstream_go_fixtures {
        pub(super) const REQUEST_1234: &str = "faacab4b38910bc48af9f656652b6c85e89691281bfb871e17a511f64f1d6ed8ce2aaa25e9fddeba6f3aa8c109226479ff0f8709e13bf6858e2051c321db615e";
        pub(super) const REQUEST_LARGE_SENDER: &str = "03c5f83a7013c55ed8c852004246fe4a233e1cc28fc91143889c7fb728054451cd68cd08bf3d655f5b110d5ec2aada22ff0f8709e13bf6858e2051c321db615e";
        pub(super) const CARD_LOCAL_AUTH: &str = "07074c414e43756265a62307312e32362e3730134c414e437562653a205465737420576f726c640414020000000120303031313232333334343535363637373838393961616262636364646565666608";
        pub(super) const RESPONSE_LOCAL_AUTH: &str = "a2e9b04dcce9307acc3a19011b204c8e4c937efd97c16f3fadfb2bbb10b83345110b3930b557d941d22cfd892ea207595d5d9256a5dbd20274f4a2d02b748b45541ccfc4a3d67d81976a931b523edf3539e414547f771a62e7c267b1d9dd052be2eb99c87937d0b0497b5af850f608ed21fc5015527aebfe06bf01678419412d5f7308f6d4f083fea333339e732183edc0202f1eb426bb95bed5608e5fd659b0382546aa75cd2fe2c6e8a1e9df01d62783418f68ce2d28196e7448e6753ba1fd41f34791beeef7eb98840be2b18f58850eaa70b7113ab34b8327dd9398eabbe3";
        pub(super) const MESSAGE: &str = "b09acc38b580b49908d8a394e468323eec0d053de89e33668f36440a0cb753235c00dce4e1a2a33aeac3f8528f1c7534b9d29bc31b9338e6ad1fc6a46f8cbb7441c1c04d82587f9ba6f4a45a0582711bed2d61c0d927399e01b5d33fe80cb4d4";
        pub(super) const RELIABLE: &str = "9a64f78966851d748da6d8fd02621687477dc4968bc71104f27320bf07095b55757a2568a08e7c54c8e4773a34e36712147c3a11b95fea3093d09511be504c10b234b7a2418f0c54a8570a0c0d55bc80c733eaea546f9abda2ca8df09650612e2d114f82d0803478cf779fa9439a9b3c01cf92cb219072c337c8b9ce7dcedb968e7123dedbcd88981c25e9ac7b710ead";
        pub(super) const ACK: &str = "f147a3f94c7aac6d898cb4594a13f4bc234700806bd71e986357af546281c8176fb44dcbd1970a4974b041db72c2c90c6f417b329907821972ef13e7871c0955175cc03f8de77b4ee98de6fc91651d20";
        pub(super) const UNKNOWN_KIND: &str = "389f531c74b9e3cc6cea595f423c32749ded19eaddcc6c3455e5b48652bc4112126cda6213be3c3d9cf218edf546126dc629052e70ed1ce992ae078e52ed302b";
        pub(super) const SHORT_RESPONSE_BODY: &str = "43f1f904e02a88843a17ae285a577b32c19869b5442628d20c2d0cc90d9ad25bf267eebf44c4234f32425b29495492fffc6a7aa660965cba3495f9a6f1db4d53";
        pub(super) const MESSAGE_DECLARED_TOO_LONG: &str = "4a6542e9150c310d00872b7e413381878f6cdcb271e2a0ab09ebcaec3f45125fca3ff5aa94afc29d9f1d599cdb0a8eae86c0c465a933d10bf305e1cb6cc77a353739cc47c7f342010bf731d245c3dd81";
        pub(super) const RELIABLE_TRUNCATED_HEADER: &str = "39505506165c4a89d62ef78fddcf87f163fa3d15f132802ca4dc496be67b019a97a354afeaf1b350c09f67c75b5aa687883887b30679355a3f00b0a35b6443a5ff0f8709e13bf6858e2051c321db615e";
        pub(super) const ACK_TRUNCATED_HEADER: &str = "cb61e5cbfd72a5bed357c5cf4187e5611f14cbd84e79b5a021a751eace1466d8799d4d8099851378577be1ef5a3c1d0a355a7b141b58b1fd6057e68b65752791";
        pub(super) const RELIABLE_BAD_INNER_KIND: &str = "6c4cffc85021d43f6e790400eeb56b0c4d96a97a1bd769525d9b1e3add9f2c75ed1c48f671748a55a9407386427ab15c883887b30679355a3f00b0a35b6443a5ef2804f69e0a29309e8c5a31fc1ca09062410924fe60c63ef29590c16571e21cace4bc958e15f99e6322ea5454ce7be3";
        pub(super) const RESPONSE_DECLARED_TOO_LONG: &str = "80a0b9f349840e619e9c96cf488dd0e6675ec663c1dee35233f5ae348ebbe26bf8534c1d6ad8c0bcbddb6d711fa3a52059ef03341b7e9b5cb35bb0cf1a6e6f75541ccfc4a3d67d81976a931b523edf3539e414547f771a62e7c267b1d9dd052be2eb99c87937d0b0497b5af850f608ed21fc5015527aebfe06bf01678419412d5f7308f6d4f083fea333339e732183edc0202f1eb426bb95bed5608e5fd659b0382546aa75cd2fe2c6e8a1e9df01d62783418f68ce2d28196e7448e6753ba1fd41f34791beeef7eb98840be2b18f58850eaa70b7113ab34b8327dd9398eabbe3";
    }

    fn fixture_hex(text: &str) -> Vec<u8> {
        hex_decode(text.as_bytes()).unwrap()
    }

    #[test]
    fn upstream_go_wire_fixtures_match_encoding_and_decoding() {
        use upstream_go_fixtures::*;

        for (fixture, sender) in [
            (REQUEST_1234, 1234),
            (REQUEST_LARGE_SENDER, 0x1122_3344_5566_7788),
        ] {
            let bytes = fixture_hex(fixture);
            let packet = open_packet(&bytes).unwrap();
            assert_eq!(packet.kind, PacketKind::Request);
            assert_eq!(packet.sender, sender);
            assert_eq!(packet.version, DISCOVERY_VERSION);
            assert!(!packet.reliable);
            assert_eq!(build_request(sender).unwrap(), bytes);
        }

        let card_bytes = fixture_hex(CARD_LOCAL_AUTH);
        let expected_card = ServerCard::new(
            "LANCube",
            "1.26.70",
            "LANCube: Test World",
            "00112233445566778899aabbccddeeff",
            2259,
            2,
            10,
            1,
        );
        assert_eq!(ServerCard::decode(&card_bytes).unwrap(), expected_card);
        assert_eq!(expected_card.encode(), card_bytes);
        assert!(!expected_card.accepts_online_auth);
        assert!(expected_card.accepts_self_signed_auth);
        assert_eq!(expected_card.connection_type, 4);

        let response_bytes = fixture_hex(RESPONSE_LOCAL_AUTH);
        let response = open_packet(&response_bytes).unwrap();
        assert_eq!(
            response,
            DiscoveryPacket {
                kind: PacketKind::Response,
                sender: 5678,
                version: DISCOVERY_VERSION,
                recipient: 0,
                data: String::new(),
                reliable: false,
                nonce: 0,
                sequence: 0,
            }
        );
        assert_eq!(
            build_response(5678, &expected_card).unwrap(),
            response_bytes
        );

        let message_bytes = fixture_hex(MESSAGE);
        assert_eq!(
            open_packet(&message_bytes).unwrap(),
            DiscoveryPacket {
                kind: PacketKind::Message,
                sender: 9,
                version: DISCOVERY_VERSION,
                recipient: 10,
                data: "CONNECTRESPONSE 77 answer".to_owned(),
                reliable: false,
                nonce: 0,
                sequence: 0,
            }
        );
        assert_eq!(
            build_message(9, 10, "CONNECTRESPONSE 77 answer").unwrap(),
            message_bytes
        );

        let reliable_bytes = fixture_hex(RELIABLE);
        assert_eq!(
            open_packet(&reliable_bytes).unwrap(),
            DiscoveryPacket {
                kind: PacketKind::Message,
                sender: 111,
                version: DISCOVERY_VERSION,
                recipient: 222,
                data: "CONNECTREQUEST 5 hello world".to_owned(),
                reliable: true,
                nonce: 7,
                sequence: 3,
            }
        );
        assert_eq!(
            build_reliable(111, 222, 7, 3, "CONNECTREQUEST 5 hello world").unwrap(),
            reliable_bytes
        );

        let ack_bytes = fixture_hex(ACK);
        assert_eq!(
            open_packet(&ack_bytes).unwrap(),
            DiscoveryPacket {
                kind: PacketKind::Ack,
                sender: 222,
                version: DISCOVERY_VERSION,
                recipient: 111,
                data: String::new(),
                reliable: false,
                nonce: 7,
                sequence: 3,
            }
        );
        assert_eq!(build_ack(222, 111, 7, 3).unwrap(), ack_bytes);
    }

    #[test]
    fn upstream_go_malformed_fixtures_are_rejected() {
        use upstream_go_fixtures::*;

        for (name, fixture) in [
            ("unknown packet kind", UNKNOWN_KIND),
            ("truncated response body", SHORT_RESPONSE_BODY),
            (
                "response declared longer than body",
                RESPONSE_DECLARED_TOO_LONG,
            ),
            (
                "message declared longer than data",
                MESSAGE_DECLARED_TOO_LONG,
            ),
            ("reliable header truncated", RELIABLE_TRUNCATED_HEADER),
            ("ack header truncated", ACK_TRUNCATED_HEADER),
            (
                "reliable embedded kind is not message",
                RELIABLE_BAD_INNER_KIND,
            ),
        ] {
            let bytes = fixture_hex(fixture);
            assert!(
                open_packet(&bytes).is_err(),
                "accepted malformed fixture: {name}"
            );
        }
    }

    #[test]
    fn fixed_wire_packets_reject_every_truncation_and_corruption() {
        use upstream_go_fixtures::*;

        for fixture in [
            REQUEST_1234,
            REQUEST_LARGE_SENDER,
            RESPONSE_LOCAL_AUTH,
            MESSAGE,
            RELIABLE,
            ACK,
        ] {
            let valid = fixture_hex(fixture);
            assert!(open_packet(&valid).is_ok());
            for cut in 0..valid.len() {
                assert!(
                    open_packet(&valid[..cut]).is_err(),
                    "accepted {cut}-byte truncation of {fixture}"
                );
            }
            for index in [0usize, HMAC_SIZE, valid.len() - 1] {
                let mut corrupted = valid.clone();
                corrupted[index] ^= 0x01;
                assert!(
                    open_packet(&corrupted).is_err(),
                    "accepted corruption at byte {index} of {fixture}"
                );
            }
        }

        let card_bytes = fixture_hex(CARD_LOCAL_AUTH);
        for cut in 0..card_bytes.len() {
            assert!(
                ServerCard::decode(&card_bytes[..cut]).is_err(),
                "accepted {cut}-byte truncated advertisement card"
            );
        }
    }
}
