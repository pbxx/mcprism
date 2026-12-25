# RakNet-to-NetherNet translator handoff

**Status:** Proposed for the [Rust/Tauri candidate](../rust-rewrite/README.md). The
current RakNet path has synthetic discovery and UDP relay coverage. A translated
join and gameplay have not been implemented or tested. This is follow-on work
to the [Rust rewrite parity gates](rust-rewrite-handoff.md#implementation-and-exit-gates).

## Goal

Let a legacy Bedrock client select the active server from the RakNet LAN list
and play on a compatible NetherNet-only upstream. Prefer the existing UDP relay
when the upstream answers a RakNet probe. Otherwise, when the bridge supports
the target, maintain two sessions for the lifetime of the connection:

```text
legacy Bedrock client ── RakNet ── MCPrism ── NetherNet ── upstream
```

The bridge is part of the legacy listener. Modern clients continue to use the
independent NetherNet LAN listing and Transfer path. The legacy toggle and
secondary port range still apply only to RakNet.

## Existing code and reuse

| Code | What it does today | Reuse for the bridge |
| --- | --- | --- |
| [`raknet.rs`](../rust-rewrite/crates/mcprism-core/src/raknet.rs) | `start_in_range` requires a valid Bedrock pong before binding UDP `19132` and the secondary port. `forward_listener` relays raw datagrams. | Reuse the probe, port selection, and pong format. Use a RakNet stack to accept connected sessions in bridge mode. |
| [`lan.rs`](../rust-rewrite/crates/mcprism-core/src/lan.rs) and [`supervisor.rs`](../rust-rewrite/crates/mcprism-core/src/supervisor.rs) | Own adapter-scoped bindings, listener readiness, retry, and cancellation. | Keep the existing supervisor and adapter behavior; put relay/bridge selection under `run_raknet`. |
| [`metadata.rs`](../rust-rewrite/crates/mcprism-core/src/metadata.rs) | Probes `/v1/join` using HTTPS first and bounded HTTP fallback. | Use validated metadata for the Bedrock protocol check and the bridge's local pong. A metadata response does not establish a join. |
| [`nethernet/media.rs`](../rust-rewrite/crates/mcprism-core/src/nethernet/media.rs) and [`bedrock.rs`](../rust-rewrite/crates/mcprism-core/src/bedrock.rs) | Answer a local WebRTC offer and run the Bedrock join subset needed to send Transfer. | Reuse framing helpers where compatible. The existing protocol `2259` join templates do not provide a general gameplay session or a NetherNet client. |

## First compatibility target

- Start with one matching Bedrock protocol on both ends. Evaluate a Bedrock
  `26.50` or `26.51` client using RakNet against a `26.50` or `26.51` dedicated
  server configured for NetherNet only. Both releases use protocol `2193` in
  [Mojang's protocol reference](https://mojang.github.io/bedrock-protocol-docs/latest/).
  Confirm the actual client build sends RakNet and the upstream has no usable
  RakNet listener before counting a test result.
- For online servers, use a supported sign-in flow explicitly authorized by the
  player and ensure the upstream sees the intended account. Mojang's [identity
  assertions](https://mojang.github.io/bedrock-protocol-docs/guides/nether-net-onboarding-guide/#5-identity-assertions)
  bind the Minecraft-issued player token to the WebRTC offer. The legacy login
  alone does not authorize a new offer. Keep normal upstream authentication,
  server identity checks, and access controls in effect.
- Treat version translation as a separate milestone. A `2193` client targeting a
  `2259` upstream needs more than a new transport or a rewritten protocol
  number: it needs compatible login, world/registry, and gameplay packet
  handling in both directions. Reject unsupported pairs until there is a tested
  translator for them.

**Open before implementation:** Which legacy client build/device matters first?
Which server software and version will it target, and is the server
operator-controlled or public? Confirm who can authorize upstream sign-in and
who can supply the device and server for a real join test. The rewrite's previous
RakNet test used synthetic peers because a compatible device was unavailable.

## Implementation sequence

1. **Prove both session endpoints headlessly.** Accept a complete RakNet
   handshake on the chosen LAN adapter. Separately, open an authenticated
   outbound NetherNet session using the
   [documented HTTP signaling and data channels](https://mojang.github.io/bedrock-protocol-docs/guides/nether-net-onboarding-guide/).
   Use maintained transport/session libraries. Evaluate the existing
   [`nethernet` dependency](https://docs.rs/nethernet/0.1.1/nethernet/) and
   [Acacia's Rust transport/session crates](https://github.com/acacia-rs/acacia)
   for reuse. Acacia targets `2193` in the reviewed README; its direct-connect
   proxy API does not expose RakNet-in/NetherNet-out for dedicated servers as a
   ready mode. Verify the exact revision, authentication support, license,
   adapter binding, cancellation, and builds before pinning a dependency.
2. **Bridge one same-protocol session.** Negotiate the Bedrock session on each
   leg with its own framing, compression, and security. Relay gameplay and
   resource-pack negotiation from the actual upstream and keep the client on
   the bridge through spawn and gameplay. Preserve packet ordering and
   reliability semantics, bound session counts and queues, and close both legs
   when either one ends. Prove that the player spawns upstream and can move and
   chat before wiring this into listener selection.
3. **Integrate automatic fallback.** If the RakNet probe succeeds, use the
   existing relay. If it fails and validated NetherNet metadata identifies a
   supported target with configured authentication, start the bridge. A failed
   RakNet probe alone is inconclusive. In bridge mode, generate a local pong
   with the supported protocol and the actual port of the socket that answers.
   Report unsupported versions, missing sign-in, signaling failures, and
   gameplay disconnects separately in diagnostics. Mark listener readiness
   after the sockets and bridge prerequisites are ready; record a successful
   upstream join separately. Keep tokens and packet payloads out of logs.
4. **Exercise lifecycle through the desktop entry point.** Use the existing
   supervisor to cancel and await bridge sessions on deactivation, target or
   adapter changes, and quit. Preserve independent modern discovery when only
   the RakNet toggle or secondary range changes. Do the first device run
   headlessly, then repeat it through the Tauri app.

## Acceptance checks

| Scenario | Required evidence |
| --- | --- |
| RakNet-only or dual-transport upstream | Existing relay still works, prefers RakNet, and returns pongs with the correct primary and secondary ports. |
| Compatible NetherNet-only upstream | One real legacy client sees the listing, joins under the intended account, reaches the upstream world, and can move and chat. Record discovery and upstream arrival separately. |
| Unsupported or unavailable target | Reject an unsupported protocol pair or missing authorization. Exercise offline metadata, failed SDP exchange, and media timeout. A visible listing or a successful metadata probe does not count as a join. |
| Cleanup and isolation | Exercise concurrent joins, disconnects on both legs, retry, adapter and target switches, port collisions, deactivation, and quit. Ports can be rebound immediately and stale tasks cannot update the replacement listener. Test with the default and an explicit adapter. |
| Modern NetherNet regression | A modern client still discovers the LAN listing and arrives upstream via Transfer. Changing only RakNet settings leaves the modern listener running. |

Run `cargo fmt --all --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`,
and `cargo test --locked --workspace` from `rust-rewrite/`. Record actual device
results in [the NetherNet handoff](nethernet-handoff.md), including the app
build, host OS/adapter, client build/protocol, upstream version/transport,
authentication mode, and pass/fail for discovery and gameplay.
