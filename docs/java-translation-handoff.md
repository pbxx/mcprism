# Java server translation handoff

## Goal

Let Bedrock players discover a Java server through LANCube and join it through
an in-process Rust gateway. Detect Java servers automatically, while retaining
an explicit override for ambiguous or unresponsive endpoints. Existing
Bedrock-to-Bedrock behavior must continue to work.

This is a plan, not a claim that Java translation is implemented. The first
playable release should target one explicitly pinned Java/Bedrock protocol
pair and a documented vanilla gameplay subset. Geyser-like breadth is a
longer-term goal, not an initial compatibility promise.

## Current starting point

- `crates/lancube-core/src/java.rs` contains a Java server-list status probe
  that returns the advertised protocol and metadata. At handoff time this file
  is untracked and is not wired into the main status query; preserve and
  review it before integration.
- `crates/lancube-core/src/lib.rs` queries NetherNet metadata and RakNet
  status. It does not currently classify Java upstreams.
- NetherNet currently holds a short local WebRTC session, sends a Bedrock
  Transfer to the upstream, and drains the session. Legacy RakNet forwards
  traffic to a compatible Bedrock upstream. Neither is a complete persistent
  Bedrock game endpoint.
- `crates/lancube-core/src/supervisor.rs` manages listener lifecycle; the
  desktop contract and Vue UI expose status and settings.

## Architecture

```text
Bedrock player
    | LAN discovery and persistent Bedrock game session
    v
LANCube gateway
    | Bedrock transport, authentication, and session
    | Stateful translation and versioned mappings
    | Java client authentication and session
    v
Java server
```

The gateway acts as a Bedrock server and a Java client for each player. It
must translate state and gameplay semantics as well as packet layouts. The
Java server remains authoritative for Java gameplay.

Introduce a separate workspace crate, tentatively `lancube-java-gateway`,
managed by the existing supervisor:

- **Bedrock endpoint:** persistent transport, login, authentication,
  encryption, framing, and per-player sessions, using established libraries
  where appropriate.
- **Java client:** address resolution, handshake, authenticated login,
  compression, configuration and play states, and disconnect handling.
- **Translation session:** bounded asynchronous queues and per-player entity,
  chunk, inventory, dimension, and protocol state.
- **Versioned mappings:** blocks, items, entities, biomes, registries, and
  packet semantics for explicitly supported version pairs.
- **Integration:** listener lifecycle, status, settings, diagnostics, and
  health through the existing core and desktop contract.

Keep the direct Bedrock paths separate. A Java session must persist for the
entire game; transferring to the Java upstream is not sufficient.

### Transport feasibility gate

First prove that a current real Bedrock client can maintain the required
local game session. Investigate extending the existing NetherNet session into
a persistent endpoint; if that is not viable, establish another
client-compatible local path. Do not assume that transferring a console to a
local RakNet address works. Test discovery and joining separately.

## Detection and routing

1. On add or refresh, probe the configured endpoint for NetherNet metadata,
   Bedrock RakNet status, and Java status with bounded timeouts and responses.
2. Classify results as Bedrock, Java, both, or unknown. A failed status query
   does not prove that a server uses a different edition.
3. For Java-only results, automatically select the gateway when the protocol
   pair is supported and the necessary authentication is configured.
4. For dual-stack or ambiguous results, preserve the Bedrock route by default
   and provide an explicit edition override. Support a manual override when
   status queries are disabled or filtered.
5. Do not infer a Java port from a Bedrock port or vice versa. Design and test
   Java SRV resolution separately, including explicit-port behavior and
   preservation of the intended hostname for the Java handshake.
6. Surface actionable states: Java detected, sign-in required, unsupported
   version, gateway starting, gateway ready, and failure details.

Server switching, adapter changes, restarts, and shutdown must stop or drain
gateway sessions predictably. Changing legacy RakNet settings must not take
down NetherNet. An unsupported or failed gateway must not be advertised as
ready.

## Authentication and security

Java online-mode servers require Java account authentication; a Bedrock
identity is not automatically a Java identity. The recommended initial scope
is Java-account sign-in for each player. Validate the practical sign-in flow
on console and other clients before making it a product commitment. Use
established authentication and cryptographic libraries, keep tokens out of
logs and profile JSON, and use OS-backed secure storage where persistence is
necessary. Never silently downgrade authentication.

Floodgate is a possible later option for Bedrock identities without Java
account login. It requires server-operator cooperation and securely managed
trust material; design it and its threat model separately. Do not assume
access to a server's Floodgate key.

Bound packet sizes, decompression, session counts, queues, timeouts, and
memory. Treat LAN clients and upstream data as untrusted. Avoid logging
credentials, tokens, or unnecessary player data.

## Phases and acceptance gates

### 0. Feasibility and baseline

- Pin a concrete Java/Bedrock protocol pair and list the intended clients.
- Prove a persistent local Bedrock session with a real device.
- Prototype authenticated Java login and entry into a controlled server.
- Benchmark standalone Geyser on the same hardware and scenario: join time,
  chunk throughput, latency, CPU, and memory.
- Audit Geyser code, mappings, data assets, and candidate dependencies
  individually for license terms, provenance, and maintenance. Preserve
  required notices for copied or adapted material.

**Gate:** both the real-device transport proof and authenticated Java session
work before investing in the full translator. Record exactly what was tested.

### 1. Detection and lifecycle

- Integrate the existing Java probe and classify upstreams.
- Add manual override, supported-version checks, and clear UI states.
- Extend supervision for gateway startup, shutdown, adapter changes, and
  server switching. Do not advertise a playable Java gateway prematurely.

**Gate:** automated detection and lifecycle tests pass, including dual-stack,
timeouts, disabled status, and no regressions to Bedrock discovery or joins.

### 2. Minimal end-to-end vertical slice

- Implement the necessary Bedrock and Java session state machines.
- Authenticate, join a controlled vanilla server, receive initial world data,
  spawn, move, and disconnect cleanly.
- Start with one player and one version pair; report unsupported behavior.

**Gate:** an actual Bedrock device repeatedly joins and moves in the
controlled server. Record discovery and joining separately in
`docs/nethernet-handoff.md`.

### 3. Playable vanilla subset

- Add chunks and block updates; entities; inventory and items; interactions;
  chat; health; death and respawn; dimensions; and required registry mappings.
- Define explicit fallbacks for unsupported content rather than silently
  corrupting state.

**Gate:** a documented gameplay acceptance suite passes against a vanilla
Java server, including reconnects and multiple simultaneous players.

### 4. Compatibility and performance

- Expand version pairs and server configurations based on demand.
- Differential-test observable behavior against Geyser; use independent wire
  fixtures, timeout-bounded peers, parser fuzzing, and resource limits.
- Test packet loss, slow clients, malformed input, server restarts, lifecycle
  cleanup, and representative device/platform combinations.
- Profile chunk conversion, allocations, and latency before optimizing.

**Gate:** publish a compatibility matrix and measurements against the
baseline. Claim speed or memory improvements only when measured.

### 5. Broader functionality

Prioritize Floodgate interoperability, richer mappings, plugin compatibility,
resource packs, and other differences based on demand. Full Geyser parity is
an ongoing maintenance commitment as protocols and gameplay change. Treat
modded servers requiring client-side mods as unsupported until demonstrated
otherwise.

## Verification and documentation

Run the repository's Rust formatting, Clippy, and workspace tests for Rust
changes; run frontend typecheck, tests, and build when the UI changes. Add
protocol fixture and local-peer tests alongside the appropriate modules.
Synthetic fixtures must be identified as synthetic. Record real-device
discovery and join results, versions, platforms, and remaining gaps in
`docs/nethernet-handoff.md`. Update `AGENTS.md` if responsibilities,
boundaries, persisted state, or verification commands change; update user
setup documentation and release notes when behavior ships.

## Decisions still needed

1. Is one Java account per Bedrock player acceptable for the first release,
   with Floodgate deferred?
2. Is the initial target vanilla Java only, with one pinned version pair?
3. Which Bedrock client and host platform should be the first real-device
   acceptance target?
4. What performance and compatibility thresholds justify expanding beyond
   the initial experimental release?

## References

- [Geyser project, supported versions, and license](https://github.com/GeyserMC/Geyser)
- [Geyser FAQ: operation, authentication, and limitations](https://geysermc.org/wiki/geyser/faq/)
- [Floodgate setup](https://geysermc.org/wiki/floodgate/setup/)
- [Geyser mappings generator](https://github.com/GeyserMC/mappings-generator)
