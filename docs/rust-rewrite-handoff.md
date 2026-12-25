# MCPrism Rust rewrite handoff

**Status:** The [Rust/Tauri candidate](../rust-rewrite/README.md) runs alongside the shipping Electron app. The headless Rust NetherNet path passed on an iPhone. Synthetic RakNet discovery and relay passed; the legacy-device test is waived for this port because no compatible client is available. Desktop and packaging verification are tracked separately.

**Recommendation:** Build the replacement in `rust-rewrite/` alongside the shipping app. Use Tauri 2 and an in-process Rust backend for both LAN transports, status, persistence, and desktop lifecycle. Reuse the Vue/Pinia renderer and keep the Astro docs site. Once the replacement passes the release gates, move its Cargo workspace and Tauri entry point to the root and switch the default build in a separate cutover commit.

This scope removes Electron, the Node desktop runtime, and the bundled Go helper from the shipped app. Bun and the Vue/Vite toolchain still build the UI. An all-Rust UI is a separate decision: keeping the network core independent of Tauri allows a native UI later without repeating the protocol work.

## What the replacement must preserve

| Area | Current behavior and source of truth |
| --- | --- |
| Desktop UI and contract | [`shared/desktop.ts`](../shared/desktop.ts), [`electron/preload.ts`](../electron/preload.ts), [`src/App.vue`](../src/App.vue): list/add/delete servers; activate/deactivate one target; select adapter and port range; toggle legacy RakNet; report per-listener readiness and errors; retry; query status; minimize and close. Keep the active-server card and saved-list behavior, hash routes, and browser-only preview. Server status is fetched when a row's address changes, with stale results discarded. |
| Target and port validation | [`electron/main.ts`](../electron/main.ts) accepts a hostname or IPv4 address, optionally followed by a decimal port `1–65535`, default `19132`; no whitespace or IPv6 syntax. Carry the saved hostname and port through to Transfer/TLS. [`shared/desktop.ts`](../shared/desktop.ts) accepts an inclusive secondary-port range `0–65535`, default `49000–65535`, with `0` meaning OS-assigned and reserved ports skipped when binding. A range consisting of only `19132` or `7551` is invalid. |
| Status and eligibility | [`electron/server-status.ts`](../electron/server-status.ts): `/v1/join` at the entered port, HTTPS first (normal certificate verification), then HTTP, no redirects; HTTP 200, 3.5 s per scheme, 64 KiB cap, validated `name`, `version`, `protocol`, `players`, and `maxPlayers`. RakNet uses a Bedrock-only IPv4 query at the entered port. For a saved target, the UI returns the first successful probe as MOTD and `players/maxPlayers`, or offline if both fail. Each listener separately checks its own transport. |
| Modern NetherNet | [`electron/lan-listener.ts`](../electron/lan-listener.ts), [`helper/nethernet-proxy.patch`](../helper/nethernet-proxy.patch), [`helper/wrapped.go`](../helper/wrapped.go): IPv4 LAN discovery on UDP `7551`, `MCPrism: <upstream name>` listing, LAN signaling and a short local WebRTC session. After the local Bedrock join, Transfer sends the original target; the client then connects directly and the upstream authenticates the player and enforces allow-lists. Upstream metadata loss withdraws the listing; later success can restore it. |
| Legacy RakNet | [`helper/raknet.go`](../helper/raknet.go): require a valid upstream Bedrock pong and both local sockets for readiness; relay on UDP `19132` and the secondary port. Preserve separate upstream sessions by client endpoint and local socket, idle cleanup, and rewriting the pong's advertised IPv4 port to the actual local port. Legacy is enabled by default. |
| Network adapters | [`helper/lan.go`](../helper/lan.go) and its [Windows](../helper/lan_windows.go), [macOS](../helper/lan_darwin.go), and [Linux](../helper/lan_linux.go) implementations: preserve IPv4 broadcast delivery when scoping wildcard listeners to an adapter. Use the selected address for NetherNet media and its advertised WebRTC host candidate. Default selection is `default` / `0.0.0.0`. Re-enumerate addresses and fall back to default when the saved key/address is gone. |
| Lifecycle | [`electron/main.ts`](../electron/main.ts): serialize listener/settings changes; server or adapter changes stop and replace both listeners as applicable; range/toggle changes affect RakNet only. Retry touches unavailable enabled listeners. Keep the active selection and any working transport when the other fails. Deactivating or deleting the active server stops both. Restore selection on restart. On macOS, closing the last window can leave listeners running and the app can reopen; true quit waits for listener cleanup. |
| Packaging | [`package.json`](../package.json), [`helper/build.mjs`](../helper/build.mjs), and [Release workflow](../.github/workflows/release.yml): x64 and arm64 for Windows portable EXE, macOS DMG and ZIP, Linux AppImage and DEB. Runtime files and notices currently accompany the app. Downloads and firewall instructions are part of the user-facing contract. |

The [NetherNet handoff](nethernet-handoff.md#implementation-and-verification) records the existing Windows x64 portable → iPhone Bedrock 26.70 (protocol `2259`) result. Keep that as historical evidence and rerun it with the versions available during the port. A working build, a visible LAN listing, and a successful upstream join are three separate results. The current PR checks run Vue/TypeScript tests and a site build; the helper build does not run the Go regression tests, and the existing Vue test does not exercise the desktop bridge.

## Workspace and ownership

```text
rust-rewrite/
  Cargo.toml                    # Workspace
  Cargo.lock
  rust-toolchain.toml
  crates/mcprism-core/          # State, probes, listener supervisor, LAN protocols
  src-tauri/                    # App/window lifecycle, IPC, packaging and app paths
  [Tauri-specific Vite entry/config and build output]
src/                            # Shared Vue renderer
shared/desktop.ts                # Renderer-facing contract during migration
electron/ and helper/            # Shipping reference until cutover
site/                           # Independent docs site
```

- **Build isolation:** Give the candidate its own Vite output, dev port, app identifier/profile, log directory, and artifact names. Use the shared Vue source and Bun lockfile; route desktop calls through one typed adapter, with the Electron preload as the existing implementation and a Tauri implementation selected by the candidate entry/build. Keep root Electron commands working during comparison. Build outputs and dev/import fixtures must never point at a live profile by default. Two builds can be installed side by side; shut one down before running LAN checks with the other because they need the same UDP ports.
- **Core:** Use one serialized state owner, with independently cancellable NetherNet and RakNet tasks. Give each listener instance an identity so late readiness, refresh, or exit events cannot mutate its replacement. Stop and await old sockets, polling and join tasks before rebinding. Separate intended active server, bound socket state, and actual advertisement/readiness. Keep independent server status queries bounded and outside the mutation queue. A headless Cargo example should exercise the same code as the packaged app.
- **IPC:** Port the existing command/snapshot/error contract first. Await Tauri event subscription before requesting the initial snapshot; use a monotonic snapshot revision so a late response cannot replace a newer event. Unsubscribe on window teardown, including teardown before subscription resolves. Validate payloads in Rust; guard index-based mutations against stale snapshots or use stable internal IDs at that boundary. Keep window operations scoped to the calling window. [Tauri capabilities](https://v2.tauri.app/security/capabilities/) apply to the local main window; explicitly scope custom commands too, since registered app commands are otherwise available by default. Use a production CSP and keep arbitrary shell, filesystem and network access out of the renderer.
- **Desktop shell:** Use [Tauri build configuration](https://v2.tauri.app/reference/config/#build) for the candidate's Vite dev URL and embedded assets. Check the fixed 420×750 window, scaling, fonts/assets, native macOS controls, minimize/close, and drag regions on each system webview. Replace the Electron-only drag CSS where needed with [Tauri drag regions](https://v2.tauri.app/learn/window-customization/). Preserve the existing platform distinctions (`win32`, `darwin`, `linux`) at the Vue boundary.
- **Dependencies:** Start by evaluating Tokio, Serde/JSON, `socket2` plus platform APIs, and a bounded HTTPS client. Pin the toolchain and dependency graph after the first working prototype. Preserve certificate verification and hostname handling; verify the selected trust store on packaged targets. Keep WebRTC and cryptographic operations in established libraries. Keep `lan-listeners.log` or a documented equivalent with bind, metadata, discovery, negotiation, and Transfer phases; omit client login and packet payloads.

### Upgrade and rollback contract

1. Use a stable production bundle identifier and versioned state in the new app data directory. Keep candidate defaults separate. On first production launch with no new state, read Electron's `mcPrism-state.json` without editing it. Windows documents `%APPDATA%\MCPrism`; verify packaged Electron's actual macOS and Linux paths, including custom config roots, before shipping. Test import from a profile copy during development.
2. Preserve server order and duplicates, the active selection, adapter key/address, port range and legacy toggle. Resolve the old `activeServerIndex` against the original array before removing any invalid rows. Recompute `active` flags, platform, adapter list and listener booleans. Use existing defaults for missing or unusable settings; report unusable records or a failed import. A malformed new file should surface a recovery error rather than silently falling back to stale Electron data.
3. Atomically persist the new state before starting restored listeners. Serialize writes and guard against two instances using the same profile. If import cannot be committed, allow a retry on next launch and leave the source intact. If a listener fails, retain the selection and show retry. Test missing, partial, malformed and real profiles, failed replacement, and repeat launches.
4. Rollback means quitting the candidate and running the last Electron release with its original profile. Changes made after import stay in the Rust profile. Keep both profiles and the last Electron artifacts available for rollback; verify that reopening either app does not overwrite the other's data.

## Implementation and exit gates

### 0. Capture the baseline

- Record the reference commit, app/Go helper build, OS and architecture, adapter, Bedrock device/build and upstream protocol configuration. Repeat the Windows x64/iPhone modern path. Record discovery and actual join separately. Capture sanitized wire fixtures or test inputs where useful and keep the Go reference runnable.
- Inventory real devices and clean desktop environments, including a host with multiple adapters. Record unavailable combinations as pending. Confirm expected package formats and minimum supported OS/distro versions before choosing the final build runners.

**Exit:** There is a reproducible reference scenario for the first Rust prototype and a checklist of unverified combinations.

### 1. Prove a real Rust NetherNet join

- Start with a headless example. Evaluate [`nethernet-tokio` 0.1.1](https://docs.rs/nethernet-tokio/0.1.1/nethernet_tokio/) and its transport core. Its [`LanSignaling` API](https://docs.rs/nethernet-tokio/0.1.1/nethernet_tokio/signaling/lan/struct.LanSignaling.html) exposes shutdown and discovery data, but its constructors take a bind address instead of a preconfigured socket. Prove actual wildcard broadcast delivery with adapter scoping, media candidate selection, advertisement withdrawal and shutdown. If the high-level wrapper cannot provide parity, evaluate a small upstreamable change or use the lower-level transport with MCPrism-owned sockets. Confirm build prerequisites, license, shutdown behavior and protocol compatibility before choosing a dependency.
- Use the [pinned Go revision](https://github.com/FlowLabsWorks/NetherNetProxy/tree/2dd77a2c34402c264b5da4b495ce7adc0a32b390) and the local patch as the interoperability reference. Port regression cases from [`wrapped_test.go`](../helper/wrapped_test.go), [`advertisement_test.go`](../helper/advertisement_test.go), and [`transfer_test.go`](../helper/transfer_test.go): three wrapped-offer layouts and recipient checks, advertisement auth flags, and spawn/Transfer ordering. Check that reliable retransmits are acknowledged but handled once, that a later legacy discovery packet does not downgrade a peer's signaling version, and that reconnects and concurrent joins use fresh session identities. Check IPv4 host candidates and signaling size with several adapters enabled.
- Implement the versioned Bedrock join-to-Transfer subset above the transport: network settings and batch framing/compression, login/resource packs, spawn, then Transfer after the client sends `SetLocalPlayerAsInitialised` or `PlayerAuthInput` following spawn. Cover the `2259` boundary in NetworkSettings and Transfer with fixtures. The reference's start-game templates are version-coupled; use an existing codec only if it covers the required packet layout and sequence for the tested client. Bound session counts, stage deadlines, packet/decompression sizes and cleanup. After Transfer, the player's device needs direct access to upstream signaling and game endpoints; HTTP metadata success does not guarantee a join on clients that require publicly trusted HTTPS.

**Exit:** A real iPhone discovers the Rust listing, selects it, receives Transfer and arrives on the upstream. The maintainer reported a successful headless run; default and explicit adapter modes were not individually recorded for that device run.

### 2. Complete the network core and state owner

- Port status probes and isolate their deadlines/cancellation. Preserve RakNet's 256-peer cap per local socket and 10-second idle deadline refreshed by client traffic. Leave nonmatching/malformed pongs unchanged. A secondary bind failure must release the primary. Exercise a busy port, port `0`, a range containing a reserved port, concurrent clients and idle cleanup.
- Build per-platform adapter bindings and test both receipt of real broadcasts on the chosen adapter and exclusion on another. Use a normal user account and include adapter disappearance and VPN/multi-adapter cases. Preserve Windows exclusive binding and check Linux's interface-scoping behavior without elevated privileges. Start with the reference's 30-second NetherNet refresh; publish readiness only once the card is available, withdraw on metadata loss, and recover independently of RakNet.
- Add the serialized supervisor, importer and persistence. Use controlled upstreams and loopback sockets to cover probe failure, partial listener startup, rapid settings changes, target switch, active deletion, retry, shutdown during probe or join, and immediate port reuse. Add cross-language fixtures for saved state and the renderer contract.

**Exit:** Both transports can serve the selected target when supported. Changing the RakNet range or toggle leaves NetherNet uninterrupted. Switching adapters/targets, retrying and quitting leave no orphan sockets or stale listings. The real legacy-client join check is waived for this port.

### 3. Integrate Tauri and verify user workflows

- Wire the candidate app through the shared renderer and typed adapter. Use [Tauri commands and events](https://v2.tauri.app/develop/calling-frontend/) to deliver snapshots and errors from the Rust state owner. Verify request/event ordering, absent bridge in the browser preview, early startup errors, and stale status handling.
- Exercise every operation in the parity table through the packaged UI, including real-profile import and restart, deleted active server, partial readiness and retry. On macOS verify last-window close, Dock reopen and explicit quit separately.
- Keep Electron CI ([current checks](../.github/workflows/ci.yml)) and add a candidate job for frozen frontend install, type-check/tests/build, `cargo fmt --all --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, and `cargo test --locked --workspace`. Run the Rust workspace checks from `rust-rewrite/` with Tauri's platform prerequisites installed. Build clean candidates without Go and verify that no legacy LAN or desktop processes ship. Check whether contributor builds still need standalone Node; keep the separate docs job's toolchain independent.

**Exit:** A packaged Windows x64 candidate imports an Electron profile and passes the desktop workflows and the real iPhone NetherNet join with Rust owning the listening sockets. RakNet coverage for this port is synthetic relay verification.

### 4. Rehearse release and platform support

| Target | Candidate output and checks |
| --- | --- |
| Windows x64 / arm64 | Preserve the no-install EXE using the built application binary, with embedded assets and WebView2 available. The [Tauri Windows bundler](https://v2.tauri.app/distribute/windows-installer/) produces installers; a setup EXE does not replace the portable EXE. Test the raw executable on clean supported systems, including WebView2 availability and native arm64 launch. Decide whether to offer a separate NSIS installer and whether it must work offline. Verify inbound firewall prompts/rules against MCPrism itself. |
| macOS Intel / Apple silicon | Use WKWebView and produce a DMG plus a ZIP of the signed `.app` if preserving current outputs. Confirm signing/notarization policy (Electron builds are currently ad hoc, not notarized), bundle identity, clean first launch, local network access, Dock behavior and UDP. |
| Linux x64 / arm64 | Build and run AppImage and DEB on supported native desktops. Verify WebKitGTK, system packages, and adapter scoping without elevated privileges. Choose an [AppImage build base](https://v2.tauri.app/distribute/appimage/) consistent with the oldest supported distro and test there; current Ubuntu 24.04 runners alone do not establish runtime compatibility. |

- Use [Tauri's prerequisites](https://v2.tauri.app/start/prerequisites/) and [system webview reference](https://v2.tauri.app/reference/webview-versions/) when setting the support floor. Inspect each artifact and its runtime processes. Validate icon, project metadata, actual architecture, app version, resources and licenses. Carry notices for frontend/Rust dependencies and translated upstream code or fixtures, including obligations from the [pinned NetherNetProxy license](https://github.com/FlowLabsWorks/NetherNetProxy/blob/2dd77a2c34402c264b5da4b495ce7adc0a32b390/LICENSE).
- Use a build-only candidate workflow until parity gates pass. Rehearse all advertised artifacts from one commit, with unique names and exact per-target/format checks. The current workflow expects **10** files and checks the tagged source commit, version, changelog notes and draft state before publishing. Replace the count-only aggregate with an explicit expected file set if package formats change. Keep retry by draft tag and allow publication only after all required builds and checks pass.
- Keep one public version source: reuse root `package.json` and the existing [Release Please config](../release-please-config.json). Tauri's [version field](https://v2.tauri.app/reference/config/#version) can read a `package.json`; verify the path before and after the move and the actual version in built artifacts. Keep internal Cargo crate versions independent unless required to match, in which case validate synchronization in the release job. Preserve tag and changelog conventions. Continue GitHub Releases downloads; no in-app updater is required for parity.

**Exit:** Every advertised OS/arch and package format has built successfully and launched on a clean supported system, with native LAN smoke results recorded per OS/arch. The release workflow has passed a dry run without publishing. Defer unverified artifacts and cross-reference the last verified Electron release where appropriate.

### 5. Make Rust the default

1. Save the approved candidate commit and last known-good Electron release as references. In a dedicated cutover commit, move the Cargo workspace, core crate and `src-tauri/` from `rust-rewrite/` to the root layout; retain `src/`, `shared/`, `site/` and `src/assets/img/onxbox.gif`. Update paths in Vite, Tauri, scripts, CI and package verification. Run the same gates on the moved build before publication.
2. Switch the root build/dev/package entry points and the release workflow to Rust/Tauri. Remove `electron/`, `helper/`, the preload adapter, GameDig, Electron Builder and their obsolete scripts/configuration once the replacement passes the checks. Preserve the upstream attributions that still apply.
3. Update [`AGENTS.md`](../AGENTS.md), [`README.md`](../README.md), [`changelog.md`](../changelog.md), [`docs/nethernet-handoff.md`](nethernet-handoff.md) and the [Starlight guides](../site/src/content/docs/getting-started/) for the actual build commands, package names, profile and log locations, firewall executable and supported combinations. Verify the site build and deployment path. If a post-release regression blocks users, point them to the last Electron release, then ship a forward fix or revert the cutover in source and build a new release; leave existing tags and profile files intact.

## Verification record

### December 25, 2026 — Windows x64 headless comparison

Host: Windows 11 IoT Enterprise LTSC, build `26100`, x64; default adapter and
explicit `Ethernet 2` (interface index 9). Upstream: local controlled `/v1/join`
HTTP fixture reporting Bedrock `26.70` / protocol `2259`. The fixture provides
metadata only. The discovery input is the Go-generated request in the Rust
wire tests, sent as a directed IPv4 broadcast from the same host.

| Artifact | Discovery | Local handshake / Transfer | Upstream arrival |
| --- | --- | --- | --- |
| Go reference helper, app source `1528b14`, NetherNetProxy `2dd77a2`, Go `1.25.4` | 224-byte response on UDP `7551` in both modes; patched Go tests passed | No real client in this run | Pending repeat of the historical iPhone result |
| Rust debug `lan.exe`, toolchain `1.98.1` | 224-byte response on UDP `7551` in both modes; logs showed metadata readiness and discovery | Synthetic WebRTC peer received the protocol `2259` Transfer after PlayerSpawn | Pending real iPhone test in both modes |

On the same explicit adapter, both Go and Rust relayed broadcast RakNet
queries to a controlled UDP upstream returning a Bedrock pong (protocol `671`).
The pongs advertised their actual local ports: `19132` and `64478` for Go,
`19132` and `64481` for Rust. No legacy client join was attempted.
The headless Rust `restore` command also imported a synthetic Electron profile,
remapped its active index after dropping an invalid row, fell back from a
missing adapter, and reopened the resulting candidate profile. The import
source's checksum was identical after both launches.

The Rust prototype uses `nethernet` 0.1.1 for sans-io WebRTC, with its own
adapter-scoped discovery and LAN signaling. This supports advertisement
withdrawal and the reliable 26.70 wire layout that `nethernet-tokio` 0.1.1
does not handle. Metadata, listener supervision, the RakNet relay, and
isolated profile copy import are also available headlessly. The prototype
advertises protocol `2259`; the 2258/2259 fixture boundary does not establish
support for other versions.

Pending: repeat the Go device baseline and test interface exclusion with traffic
from another adapter. Android, PS5, Xbox, native macOS/Linux, Windows arm64,
packaged profile rollback, and clean desktop launches remain open.
The historical iPhone result is in the
[NetherNet implementation handoff](nethernet-handoff.md#implementation-and-verification).

### December 25, 2026 — real iPhone, headless Rust

The maintainer reported that NetherNet discovery and joining the upstream worked
on an iPhone using the Rust rewrite. The exact client build, host adapter mode,
and upstream configuration were not supplied for this run. The legacy-device
RakNet test was closed as waived because no compatible client was available;
the synthetic RakNet result above remains the coverage for that path.

### December 25, 2026 — Windows x64 Tauri UI smoke test

The standalone release executable ran in WebView2 at 420×750. A copied
Electron fixture imported successfully and remained unchanged. The UI showed
upstream status and Rust validation errors, added and removed saved servers,
persisted adapter and RakNet settings, restored the active server after restart,
and deactivated and quit cleanly. The headless run still owned UDP `7551`, so the
candidate showed the NetherNet bind error on activation and retry. No device
joined through the Tauri executable in this run.

Formatting, workspace Clippy, Vue type-check and unit tests, and both desktop
builds passed. 49 Rust tests passed; the supervisor test that needs UDP `7551`
was blocked by the running headless listener.

For each run record: app commit and artifact, desktop OS/version/arch, adapter/default mode, client model and exact Bedrock build/protocol, upstream transport/TLS, discovery result, local handshake/Transfer result, actual upstream arrival, and relevant log evidence.

| Required evidence | Coverage |
| --- | --- |
| Modern | Windows x64 → iPhone first. Record Android, PS5 and Xbox separately before claiming support for those combinations; the historical Xbox image is not Rust test evidence. |
| Legacy | Synthetic relay verified on both local ports with correct pong port. Older-client join waived for this port. |
| Lifecycle | Both transports and one-transport-only upstreams; metadata loss/recovery, selected/default adapters, port collisions, rapid switch, restart, true quit and port reuse. |
| Upgrade | Real Electron profile → packaged Rust candidate → repeat launch → Electron rollback. Test failed import, malformed state and unavailable adapter. |
| Cross-platform | Clean launches by format and native LAN smoke checks on Windows, macOS and Linux x64/arm64. Record cross-builds separately; WSL or emulation does not establish native support. |

**Decisions before release:** minimum desktop OS versions, whether Windows needs an offline installer, macOS signing/notarization policy, and the device and artifact matrix ready to advertise. The first implementation slice is the Windows x64 headless NetherNet prototype in `rust-rewrite/`.
