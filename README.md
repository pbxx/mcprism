<p align="center">
  <img src="./src/assets/img/mcprism-only.png">
</p>

<h2 align="center">MCPrism</h2>
<p align="center">
  Turns public Minecraft Bedrock servers into LAN games on your network, no DNS changes required! The easiest way to join online servers on consoles without IP.
</p> 
<p align="center">
  Run MCPrism on a desktop on the same network as the players. It announces the active Bedrock server in LAN Games.
</p> 
<p align="center">
  Add a server by hostname and port, activate it, then open LAN Games in Minecraft.
</p> 
<p align="center">
  <img src="./src/assets/img/onxbox.gif">
</p>

<br />
<br />

## Setup

Full installation, usage, network, and troubleshooting guides are available at the [MCPrism documentation](https://pbxx.github.io/mcprism/).

Navigate to the latest release in the releases page, then download the binary for your platform.

The Windows `.exe` is a portable executable, so no installation is needed. Simply open the application and add some servers! 

The MacOS `.dmg` installs like a normal MacOS/MacOSX application


## Development

Install [Bun](https://bun.sh/) 1.5 and a supported [Node.js](https://nodejs.org/) release:
22.22.2+, 24.15+, or 26+. Bun manages dependencies, runs project scripts, and
bundles Electron's TypeScript entry points. Vite builds the Vue renderer, and
the desktop app runs on Electron. TypeScript is pinned to 6.0.x until `vue-tsc`
supports TypeScript 7.

To build the LAN helper, also install Git and [Go](https://go.dev/doc/install) 1.25 or later.
`electron:start` and the packaging commands build the helper from the pinned
[NetherNetProxy v0.2.1 revision](https://github.com/FlowLabsWorks/NetherNetProxy/tree/2dd77a2c34402c264b5da4b495ce7adc0a32b390)
with MCPrism’s changes in [`helper/`](helper/). Packages contain the executable and
license notices outside the ASAR under `resources/nethernet` (`Contents/Resources/nethernet`
on macOS). Players don’t need Go or another SDK.

```sh
bun install --frozen-lockfile
bun run electron:start
```

| Command | Purpose |
| --- | --- |
| `bun run dev` | Preview the Vue UI with hot reload. The desktop bridge is only available in Electron. |
| `bun run typecheck` | Check Vue templates, TypeScript, and Electron entry points. |
| `bun run test` | Run the Vue component tests with Vitest. |
| `bun run build` | Type-check and build both the renderer and desktop code. |
| `bun run build:helper` | Build the LAN helper for the current OS and architecture. |
| `bun run start` | Launch Electron with the existing app and helper builds. |
| `bun run pack` | Build an unpacked desktop app in `dist/`. |
| `bun run dist` | Build the configured distributable for the current platform. |

<br />

<h2 align="center">Screenshots</h2>
<p align="center">
  <img src="./src/assets/img/screenshot-dual.png">
</p>

<br />

## LAN discovery and joins

- **NetherNet (current Bedrock):** Pick the **MCPrism: &lt;server name&gt;** entry under LAN Games. The helper answers discovery on UDP **7551** and hosts a brief local WebRTC session. Once the player can accept a Transfer, it sends the upstream hostname and port. Minecraft connects directly to the upstream with the player’s account, so the upstream still handles authentication and allow-lists.
- **Legacy RakNet:** Leave **Legacy RakNet listener** enabled in Settings to forward traffic for older Bedrock clients when the upstream answers RakNet pings. This uses UDP **19132** and a secondary port from the configured range (default **49000–65535**). Changing the switch or range leaves NetherNet running.
- Both listeners use the network adapter selected in Settings. The desktop and players must share a broadcast domain. On iOS, grant Minecraft **Local Network** access. If the desktop firewall is enabled, allow inbound UDP for the bundled `nethernet-proxy` executable from the LAN; WebRTC uses additional UDP ports independent of the RakNet range.

The player’s device needs direct access to the upstream’s NetherNet signaling and UDP game endpoints. Some current clients require publicly trusted HTTPS on the signaling port. Enter the upstream hostname on its certificate. A RakNet-only upstream needs an older RakNet-capable client.

If discovery works but joining fails, check `lan-listeners.log` in Electron’s user data directory (on Windows, `%APPDATA%\MCPrism`). The log shows WebRTC negotiation failures, local joins, and completed Transfers. After a completed Transfer, check signaling and game endpoint reachability from the player’s device. Use the retry button on the active server to restart unavailable listeners.

## Compatibility

The helper builds for Windows, macOS, and Linux on x64 and arm64. Its Transfer handshake targets Bedrock 26.70. The Windows x64 portable build has been verified from LAN discovery through to joining an upstream server on an iPhone. Native packaged runs on the other desktop targets and joins on Android and PS5 are still release checks. See the [handoff and test results](docs/nethernet-handoff.md).
