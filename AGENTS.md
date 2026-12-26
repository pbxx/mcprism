# LANCube contributor guide

LANCube is a Tauri desktop app that makes a selected Minecraft Bedrock server discoverable on the local network. It uses a Vue renderer and an in-process Rust backend for LAN discovery and joins.

## Architecture

| Path | Responsibility |
| --- | --- |
| `src/`, `shared/desktop.ts` | Vue/Pinia renderer and its typed desktop contract. `src/App.vue` subscribes to desktop events; the router uses hash history for packaged assets. `src/tauri-desktop.ts` implements the Tauri bridge. |
| `src-tauri/` | Tauri commands, desktop/window lifecycle, application paths, and IPC. `tauri.conf.json` configures the Tauri shell and frontend build. |
| `crates/lancube-core/` | Rust state, profile migration and persistence, upstream status probes, listener supervision, NetherNet, and legacy RakNet. |
| `site/` | Standalone Astro Starlight documentation site published to GitHub Pages at `https://pbxx.github.io/lancube/` by `.github/workflows/deploy-docs.yml`. User guides live in `site/src/content/docs/`; internal handoff notes stay in `docs/`. |

NetherNet discovers the active server over UDP 7551 and uses a brief local WebRTC session to send a Bedrock Transfer. The client then connects directly to the upstream, which handles authentication. Legacy RakNet forwards UDP for compatible upstreams on port 19132 and a configurable secondary port. Both listeners share the selected network adapter; changes to the RakNet toggle or range must leave NetherNet running.

## Build and verify

- Use `bun install --frozen-lockfile` to install the Vue/Tauri CLI dependencies. See [README.md](README.md#development) for supported tool versions and Tauri system prerequisites.
- Run `bun run typecheck`, `bun run test`, and `bun run build` for Vue changes. Use `bun run tauri dev` to exercise the desktop bridge; `bun run dev` is a browser-only preview.
- On Windows, run `bun run screenshots` to regenerate the main-window and settings screenshots in `assets/images/docs/`. The command uses the installed WebView2 runtime and a screenshot-only Tauri session with fixture data.
- Run `bun run tauri:build` for a standalone desktop executable. Run `cargo fmt --all --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, and `cargo test --locked --workspace` from the repository root after Rust changes.
- Protocol packet suites live alongside the Rust NetherNet, RakNet, and Bedrock implementations. Run them with `cargo test --locked -p lancube-core nethernet::` (or `raknet::` / `bedrock::`). Use independent wire fixtures and timeout-bounded local peers; document synthetic fixtures honestly and record real-device discovery/join checks separately.
- [CI](.github/workflows/ci.yml) selects app and docs jobs based on changed files on PRs and pushes to `main`; manual CI runs check both. Require the stable **CI result** job in branch protection instead of individual conditional jobs. Frontend checks and Rust formatting run once; Rust checks and Tauri builds run on three OSes. CI and release builds use Backblaze B2-backed sccache when the `B2_KEY_ID` and `B2_APPLICATION_KEY` Actions secrets are available; otherwise they build without it. Same-repository PRs use the B2 cache read-only, fork PRs receive no B2 credentials, and trusted `main` and release runs populate it. CI also restores a GitHub Actions Cargo dependency cache per OS; only `main` saves it. Compare cache restore/save and build timings and review sccache statistics for hits and storage errors.
- The docs site is a separate Bun project in `site/`. Run `bun install --frozen-lockfile` and `bun run build` from `site/` to verify it, or `bun run dev` for a local preview. CI deploys its existing docs build on relevant pushes to `main`; [Deploy docs](.github/workflows/deploy-docs.yml) remains available for manual redeployment. Pages must use **Source: GitHub Actions**.
- For changes to LAN behavior, verify discovery and joining separately. Check server switching, settings changes, restart, and cleanup when the change affects listener lifecycle. Record the platforms and clients actually tested in [docs/nethernet-handoff.md](docs/nethernet-handoff.md).

## Releases

- Use Conventional Commit titles when writing or suggesting commits and PRs. Use `feat:` for a user-facing feature (minor bump) and `fix:` for a user-facing fix (patch bump). Use `docs:`, `ci:`, or `chore:` for maintenance that should not trigger a release on its own. Write a short description of the change, such as `fix: recover LAN discovery after switching adapters`. Mark intentional breaking changes with `!` in the title or a `BREAKING CHANGE:` footer.
- Release Please reads the commit messages that land on `main`. For a squash merge, use the prefixed PR title as the final squash commit title; intermediate branch commits don't determine the bump. For a regular merge, give the merge commit a prefixed title if it needs to describe the release-worthy change. A prefixed PR title alone does not replace the default `Merge pull request …` commit title.
- After successful CI on `main`, Release Please maintains a PR updating `package.json`, `changelog.md`, and `.release-please-manifest.json`. Merge it when ready to ship. Release packaging and publication require a successful `main` CI run for the exact tagged commit, including all three Tauri checks and the frontend checks; the manual retry has the same gate. If CI failed, rerun it successfully before retrying the release.
- The release workflow currently builds standalone Tauri executables (not installer bundles) for Windows, macOS, and Linux x64/arm64. Do not claim a platform as supported until a clean native launch and LAN smoke test are recorded; full dependency notices and installer-bundle evaluation remain open.
- If packaging or upload fails, rerun the failed jobs. To start a fresh run for an existing draft, choose **Actions → Release → Run workflow** on `main` and enter its tag in `retry_tag`.

/assets/images/onxbox.gif is an important image. Not necessarily to have in the app, but to have in the repo. It is nostalgic and from a good memory of when this app first worked.

## Naming

Use generic names in code, comments, tests, UI text, documentation, and changelog entries. Refer to "a server", "the server", "the active server", or "the upstream server" instead of hardcoding a specific community server name or hostname. When a concrete example address is needed, use a placeholder such as `bedrock.example.com:19132`.

## Keep this guide current

Review this file whenever a change moves responsibilities, changes an entry point or process boundary, alters IPC or persisted state, or changes how the app is built, packaged, or verified. Update the affected sections in the same change so the architecture map and commands match the code. Keep user-facing setup in `README.md`, protocol and compatibility details in `docs/nethernet-handoff.md`, and release notes in `changelog.md`.
