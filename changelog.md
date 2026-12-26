# Changelog

## Unreleased

### Changed

- Replaced the Electron desktop runtime and bundled Go helper with a Tauri
  desktop app and in-process Rust LAN backend. Existing Electron profiles can
  be imported read-only on first launch.
- Release builds now produce standalone executables; installer bundles and
  native runtime verification remain outstanding.

## [0.3.0](https://github.com/pbxx/mcprism/compare/v0.2.0...v0.3.0) (2026-12-26)


### Features

* rewrite desktop app in Rust and rename it LANCube ([b9be52e](https://github.com/pbxx/mcprism/commit/b9be52e055dde60787b7be2f8346ddc854addfdb))

## [0.2.0](https://github.com/pbxx/mcprism/compare/0.1.0...v0.2.0) (2026-12-25)


### Features

* modernize MCPrism and add Bedrock NetherNet LAN support ([#5](https://github.com/pbxx/mcprism/issues/5)) ([7101886](https://github.com/pbxx/mcprism/commit/7101886722dd28d89b7600e4e248709529a6638d))

### 0.2.0 release details

#### Desktop modernization

- Migrated the Electron main process, preload bridge, and Vue renderer to TypeScript. The renderer now uses a typed, sandboxed desktop bridge and a shared Pinia store for app state.
- Updated Electron, Vue, Vite, Vitest, and other dependencies. Replaced npm's lockfile with Bun's and added type-checking to the build and packaging workflow.
- Improved server address and port-range validation, made saved-state writes atomic, and fixed active-server tracking when an earlier saved entry is deleted.
- Updated the packaged app to load the bundled renderer through relative paths and hash-based routing.

#### Bedrock LAN support

- Added NetherNet LAN discovery on UDP 7551 for Bedrock 26.70. Selecting the LAN listing transfers the player to the upstream server, which still handles authentication and allow-lists.
- Kept legacy RakNet forwarding as a setting enabled by default for compatible upstreams. It can run alongside NetherNet on the same network adapter. Changing the RakNet toggle or secondary port range leaves NetherNet running.
- Added NetherNet server status and player counts alongside RakNet queries. The active server shows each listener's status, reports failures, and offers a retry. Join diagnostics are written to `lan-listeners.log`.
- Bundled a pinned Go helper and its license notices with desktop packages. Players don't need Go installed.

**Compatibility:** LAN discovery and joining an upstream server were verified on an iPhone using the Windows x64 portable build. Android and PS5 joins and remaining native desktop packaging and runtime checks are pending. See the [NetherNet handoff](docs/nethernet-handoff.md) for details.
