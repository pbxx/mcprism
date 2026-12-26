<p align="center">
  <img src="./assets/images/lancube-only.svg">
</p>

<h2 align="center">LANCube</h2>
<p align="center"><em>Formerly MCPrism</em></p>
<p align="center">
  Turns public Minecraft Bedrock servers into LAN games on your network, no DNS changes required! The easiest way to join online servers on consoles without IP.
</p> 
<p align="center">
  Run LANCube on a desktop on the same network as the players. It announces the active Bedrock server in LAN Games.
</p> 
<p align="center">
  Add a server by hostname and port, activate it, then open LAN Games in Minecraft.
</p> 
<p align="center">
  <img src="./assets/images/onxbox.gif">
</p>

<br />
<br />

## Setup

Full installation, usage, network, and troubleshooting guides are available at the [LANCube documentation](https://pbxx.github.io/lancube/).

Navigate to the latest release in the releases page, then download the binary for your platform.

The Windows `.exe` is a standalone executable. Current Rust release artifacts
for macOS and Linux are also standalone executables rather than installer
bundles; run them from a terminal. These artifacts have not completed native
packaged runtime testing yet.

Existing Electron profiles can be imported read-only on first launch by
setting `LANCUBE_IMPORT_PROFILE` to the absolute path of a copy of the old
`mcPrism-state.json` file. The legacy `MCPRISM_IMPORT_PROFILE` variable is
still accepted. The original file is not modified.


## Development

Install [Bun](https://bun.sh/) 1.5, the pinned Rust toolchain, and the
[Tauri desktop prerequisites](https://v2.tauri.app/start/prerequisites/).
The desktop app uses Tauri and a Rust backend; Bun and Vite build the Vue UI.
The Rust process owns persistence, status queries, and both LAN transports.
Players do not need Bun, Rust, or another SDK.

```sh
bun install --frozen-lockfile
bun run tauri dev
```

| Command | Purpose |
| --- | --- |
| `bun run dev` | Preview the Vue UI in a browser; desktop functionality requires Tauri. |
| `bun run typecheck` | Check Vue templates and TypeScript. |
| `bun run test` | Run the Vue component tests with Vitest. |
| `bun run build` | Type-check and build the Tauri renderer. |
| `bun run screenshots` | On Windows, open the Tauri app with fixture data and capture the main and settings views to `assets/images/docs/` using the installed WebView2 runtime. Requires the normal Windows Tauri development prerequisites. |
| `bun run tauri:build` | Build the standalone desktop executable without an installer bundle. |
| `cargo fmt --all --check` | Check formatting for the Rust workspace. |
| `cargo clippy --locked --workspace --all-targets -- -D warnings` | Lint the Rust workspace. |
| `cargo test --locked --workspace` | Run Rust tests. |

### Protocol packet tests

Run the packet suites without launching Tauri or connecting to a public server:

```sh
cargo test --locked -p lancube-core nethernet::
cargo test --locked -p lancube-core raknet::
cargo test --locked -p lancube-core bedrock::
```

These suites exercise binary packet fixtures and local UDP/WebRTC peers.
They run as part of the normal Rust tests in CI. Wire fixtures are synthetic
protocol examples, not captures from a Minecraft client. Real-device LAN
discovery and joining are tracked separately in the
[verification record](docs/nethernet-handoff.md).

For headless LAN checks, list adapters and probe an upstream status without
launching the desktop app:

```sh
cargo run --locked -p lancube-core --example lan -- adapters
cargo run --locked -p lancube-core --example lan -- status bedrock.example.com:19132
cargo run --locked -p lancube-core --example lan -- nethernet bedrock.example.com:19132
cargo run --locked -p lancube-core --example lan -- raknet bedrock.example.com:19132 49000 65535
```

See the Rust [verification record](docs/rust-rewrite-handoff.md#verification-record)
for the currently tested combinations and remaining release checks.

<br />

<h2 align="center">Screenshots</h2>
<p align="center">
  <img src="./assets/images/screenshot-dual.png">
</p>

<br />

## LAN discovery and joins

- **NetherNet (current Bedrock):** Pick the **LANCube: &lt;server name&gt;** entry under LAN Games. The Rust backend answers discovery on UDP **7551** and hosts a brief local WebRTC session. Once the player can accept a Transfer, it sends the upstream hostname and port. Minecraft connects directly to the upstream with the player’s account, so the upstream still handles authentication and allow-lists.
- **Legacy RakNet:** Leave **Legacy RakNet listener** enabled in Settings to forward traffic for older Bedrock clients when the upstream answers RakNet pings. This uses UDP **19132** and a secondary port from the configured range (default **49000–65535**). Changing the switch or range leaves NetherNet running.
- Both listeners use the network adapter selected in Settings. The desktop and players must share a broadcast domain. On iOS, grant Minecraft **Local Network** access. If the desktop firewall is enabled, allow inbound UDP for **LANCube** from the LAN; WebRTC uses additional UDP ports independent of the RakNet range.

The player’s device needs direct access to the upstream’s NetherNet signaling and UDP game endpoints. Some current clients require publicly trusted HTTPS on the signaling port. Enter the upstream hostname on its certificate. A RakNet-only upstream needs an older RakNet-capable client.

If discovery works but joining fails, check `lan-listeners.log` in Tauri’s
application data directory. The log shows WebRTC negotiation failures, local
joins, and completed Transfers. After a completed Transfer, check signaling
and game endpoint reachability from the player’s device. Use the retry button
on the active server to restart unavailable listeners.

## Compatibility

The Rust implementation targets Bedrock 26.70 (protocol 2259). A headless
Windows x64 Rust run has been reported to discover and join an upstream server
on an iPhone; the Tauri executable has not yet been verified through a real
device join. Native packaged runs on macOS/Linux, Windows arm64, Android and
PS5 remain unverified. See the [handoff and test results](docs/nethernet-handoff.md)
and [Rust rewrite record](docs/rust-rewrite-handoff.md).
