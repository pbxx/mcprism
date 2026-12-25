# MCPrism contributor guide

MCPrism is an Electron desktop app that makes a selected Minecraft Bedrock server discoverable on the local network. It uses a Vue renderer and a bundled Go helper for LAN discovery and joins.

## Architecture

| Path | Responsibility |
| --- | --- |
| `src/` | Vue and Pinia renderer. `src/App.vue` subscribes to desktop events and `src/stores/desktop.ts` holds the UI's view of desktop state. The router uses hash history so it works from the packaged HTML file. |
| `shared/desktop.ts`, `electron/preload.ts` | Shared types for desktop commands, events, and state; the preload exposes the narrow `window.mcprism` API. Keep context isolation and sandboxing enabled, and route privileged operations through the bridge. |
| `electron/main.ts` | Owns saved servers, settings, and the active server. Serializes changes to settings and listener lifecycle. State is stored in `mcPrism-state.json` under Electron's user-data directory. |
| `electron/lan-listener.ts`, `electron/server-status.ts` | Starts, monitors, and stops the helper processes, records diagnostics in `lan-listeners.log`, and queries upstream NetherNet metadata or RakNet status. |
| `helper/` | Go sources, tests, and a patch applied to the pinned NetherNetProxy revision. `helper/build.mjs` builds for the requested OS and architecture and collects license notices. `package.json` configures Electron Builder to bundle these as resources outside the ASAR. |
| `rust-rewrite/` | Isolated Rust/Tauri desktop candidate. `crates/mcprism-core/` owns LAN transports, status, listener supervision, and candidate profiles; `src-tauri/` exposes them to the shared Vue renderer through `src/tauri-desktop.ts`. See [candidate commands](rust-rewrite/README.md) and the [rewrite gates](docs/rust-rewrite-handoff.md). |
| `site/` | Standalone Astro Starlight documentation site published to GitHub Pages at `https://pbxx.github.io/mcprism/` by `.github/workflows/deploy-docs.yml`. User guides live in `site/src/content/docs/`; internal handoff notes stay in `docs/`. |

NetherNet discovers the active server over UDP 7551 and uses a brief local WebRTC session to send a Bedrock Transfer. The client then connects directly to the upstream, which handles authentication. Legacy RakNet forwards UDP for compatible upstreams on port 19132 and a configurable secondary port. Both listeners share the selected network adapter; changes to the RakNet toggle or range must leave NetherNet running.

## Build and verify

- Use `bun install --frozen-lockfile` to install dependencies. See [README.md](README.md#development) for supported tool versions and helper prerequisites.
- Run `bun run typecheck` and `bun run test` for TypeScript and Vue changes. `bun run build` also verifies that the desktop and renderer bundles compile.
- Use `bun run electron:start` to build and exercise the desktop app. `bun run dev` is a browser-only renderer preview and does not provide the desktop bridge.
- Run `bun run build:helper` after changes to Go sources, the upstream patch, or the helper build. Run `bun run pack` on the relevant platform to check the packaged app and helper resources. Edit sources rather than generated output in `electron-dist/`, `vuedist/`, `helper-dist/`, or `dist/`.
- [PR CI](.github/workflows/ci.yml) runs TypeScript checks, unit tests, and the docs site build for PRs targeting `main`.
- For the Rust/Tauri candidate, run `bun run tauri dev` from the repository root, or `bun run tauri:build` for a standalone build. The candidate needs the Tauri system prerequisites. Run `cargo fmt --all --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, and `cargo test --locked --workspace` from `rust-rewrite/`. PR CI checks the workspace and builds the candidate on Windows, macOS and Linux.
- The docs site is a separate Bun project in `site/`. Run `bun install --frozen-lockfile` and `bun run build` from `site/` to verify it, or `bun run dev` for a local preview. Pushes to `main` that touch `site/` publish it through [Deploy docs](.github/workflows/deploy-docs.yml); Pages must use **Source: GitHub Actions**.
- For changes to LAN behavior, verify discovery and joining separately. Check server switching, settings changes, restart, and cleanup when the change affects listener lifecycle. Record the platforms and clients actually tested in [docs/nethernet-handoff.md](docs/nethernet-handoff.md).

## Releases

- Use Conventional Commit titles when writing or suggesting commits and PRs. Use `feat:` for a user-facing feature (minor bump) and `fix:` for a user-facing fix (patch bump). Use `docs:`, `ci:`, or `chore:` for maintenance that should not trigger a release on its own. Write a short description of the change, such as `fix: recover LAN discovery after switching adapters`. Mark intentional breaking changes with `!` in the title or a `BREAKING CHANGE:` footer.
- Release Please reads the commit messages that land on `main`. For a squash merge, use the prefixed PR title as the final squash commit title; intermediate branch commits don't determine the bump. For a regular merge, give the merge commit a prefixed title if it needs to describe the release-worthy change. A prefixed PR title alone does not replace the default `Merge pull request …` commit title.
- Release Please maintains a PR updating `package.json`, `changelog.md`, and `.release-please-manifest.json`. Merge it when ready to ship.
- [The release workflow](.github/workflows/release.yml) builds from the release PR commit for Windows, macOS, and Linux (x64 and arm64). It publishes the draft after all packages have been uploaded. macOS builds are ad hoc signed and are not notarized.
- If packaging or upload fails, rerun the failed jobs. To start a fresh run for an existing draft, choose **Actions → Release → Run workflow** on `main` and enter its tag in `retry_tag`.

/src/assets/img/onxbox.gif is an important image. Not necessarily to have in the app, but to have in the repo. It is nostalgic and from a good memory of when this app first worked. 

## Naming

Use generic names in code, comments, tests, UI text, documentation, and changelog entries. Refer to "a server", "the server", "the active server", or "the upstream server" instead of hardcoding a specific community server name or hostname. When a concrete example address is needed, use a placeholder such as `bedrock.example.com:19132`.

## Keep this guide current

Review this file whenever a change moves responsibilities, changes an entry point or process boundary, alters IPC or persisted state, or changes how the app is built, packaged, or verified. Update the affected sections in the same change so the architecture map and commands match the code. Keep user-facing setup in `README.md`, protocol and compatibility details in `docs/nethernet-handoff.md`, and release notes in `changelog.md`.
