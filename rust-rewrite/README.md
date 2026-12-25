# MCPrism Rust/Tauri candidate

The candidate runs the existing Vue UI in Tauri, with both LAN transports in
the Rust desktop process. Install the [Tauri desktop prerequisites](https://v2.tauri.app/start/prerequisites/)
(including `libdbus-1-dev` on Debian/Ubuntu), then run from the repository root:

```sh
bun install --frozen-lockfile
bun run tauri dev
bun run tauri:build
```

The build produces `rust-rewrite/target/release/mcprism-candidate` (`.exe` on
Windows). The candidate stores `profile.json` and `lan-listeners.log` in
Tauri's app-data directory for `io.github.pbxx.mcprism.candidate`.
To test importing a profile, set `MCPRISM_IMPORT_PROFILE` to the absolute path
of a copy of Electron's `mcPrism-state.json` before the first candidate launch.
Import is read-only and runs only if the candidate profile does not yet exist.
Quit Electron before activating a server in the candidate; both need the same
LAN ports.

## Headless commands

The transports can also run without Electron, Go, Bun, or Tauri's system
dependencies. Run these commands from `rust-rewrite/` with the pinned Rust
toolchain and a working native C/C++ toolchain. The WebRTC dependency builds
AWS-LC; see its
[native build prerequisites](https://github.com/aws/aws-lc-rs/blob/main/aws-lc-rs/README.md)
if dependency compilation fails.

```sh
cargo run --locked -p mcprism-core --example lan -- adapters
cargo run --locked -p mcprism-core --example lan -- status bedrock.example.com:19132
cargo run --locked -p mcprism-core --example lan -- nethernet bedrock.example.com:19132
cargo run --locked -p mcprism-core --example lan -- raknet bedrock.example.com:19132 49000 65535
cargo run --locked -p mcprism-core --example lan -- restore ./candidate-state.json ./electron-state-copy.json
```

For explicit adapter testing, append an IPv4 address from `adapters` to either
listener command. `0.0.0.0` is equivalent to omitting it. To test an OS-assigned
RakNet secondary port, pass `0 0`. Stop the Electron app first so its helper
does not occupy the same UDP ports. Press Ctrl+C to stop the prototype. Bind,
metadata, discovery, negotiation, and Transfer phases are logged to the
console; redirect stdout to `lan-listeners.log` to retain a run.
`restore` takes an explicit candidate state path and an optional Electron
profile copy. It commits the candidate state before starting either listener.
Only the candidate path receives writes.

The modern prototype targets Bedrock 26.70, protocol `2259`. For a device run,
use an upstream reachable from the device with
publicly trusted HTTPS. Record whether the card appears, whether the local
Transfer is sent, and whether the player actually reaches the upstream under
their account. Repeat with default and explicit adapter modes. See the
[verification record](../docs/rust-rewrite-handoff.md#verification-record).

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```
