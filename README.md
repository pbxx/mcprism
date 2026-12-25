<p align="center">
  <img src="./src/assets/img/mcprism-only.png">
</p>

<h2 align="center">MCPrism</h2>
<p align="center">
  Turns public Minecraft Bedrock servers into LAN games on your network, no DNS changes required! The easiest way to join online servers on consoles without IP.
</p> 
<p align="center">
  Usage requires a PC or Mac to run MCPrism. It will act as a proxy between the console(s) on your LAN and the bedrock server on the internet.
</p> 
<p align="center">
  Once MCPrism is running, the active server will become visible in the "Friends" tab, on your console's Minecraft app.
</p> 
<p align="center">
  <img src="./src/assets/img/onxbox.gif">
</p>

<br />
<br />

<h2 align="center">Setup</h2>


<p align="left">
  Navigate to the latest release in the releases page, then download the binary for your platform.
  <br /><br />
  The Windows `.exe` is a portable executable, so no installation is needed. Simply open the application and add some servers! 
  <br />
  The MacOS `.dmg` installs like a normal MacOS/MacOSX application
</p>




Currently tested on Windows and MacOS. 

## Development

Install [Bun](https://bun.sh/) 1.5 and a supported [Node.js](https://nodejs.org/) release:
22.22.2+, 24.15+, or 26+. Bun manages dependencies, runs project scripts, and
bundles Electron's TypeScript entry points. Vite builds the Vue renderer, and
the desktop app runs on Electron. TypeScript is pinned to 6.0.x until `vue-tsc`
supports TypeScript 7.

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
| `bun run start` | Launch Electron using an existing build. |
| `bun run pack` | Build an unpacked desktop app in `dist/`. |
| `bun run dist` | Build the configured distributable for the current platform. |

<br />

<h2 align="center">Screenshots</h2>
<p align="center">
  <img src="./src/assets/img/screenshot-dual.png">
</p>

<br />

<h2 align="center">Port configuration</h2>
MCPrism uses UDP ports 19132, as well as a random-selected port between 49000-65535 (by default). You can select a custom port range for the random port in the settings menu. 

<br />

<h2 align="center">How it works</h2>
MCPrism proxies Bedrock LAN traffic between your local network and a Minecraft server using UDP. This allows consoles to join internet Bedrock servers, normally only accessible by IP input, using your local network and the "friends" tab on Minecraft. 

<br />

<h2 align="center">Compatibility</h2>

MCPrism has currently been tested on Windows (x64), MacOS (x64 and arm64), and Linux (x64). 

Geyser integration coming soon!
