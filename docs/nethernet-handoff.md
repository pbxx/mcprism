# LANCube NetherNet implementation handoff

> Historical implementation notes from when the app was named MCPrism.

**Assessment date:** December 25, 2026

**Status:** Historical design and verification notes from before the root
Rust/Tauri cutover. The Electron and Go implementation described below has
been removed; see [the current Rust verification record](rust-rewrite-handoff.md).

**Goal:** Make LANCube’s active server appear in Minecraft Bedrock’s LAN Games list and be joinable from current iOS, Android, and PS5 clients. LANCube still runs on the desktop.

## Diagnosis

At the time of this investigation, LANCube forwarded IPv4 UDP traffic with its
Electron implementation. It bound UDP `19132` and a second port from the
configured range (`49000–65535` by default). Neither listener implemented
NetherNet discovery or joins. [Mojang made NetherNet the dedicated-server
default in 26.50](https://learn.microsoft.com/en-us/minecraft/creator/documents/update1.26.50),
and the [26.60 client transition](https://github.com/DanTheMan827/BedrockLan#why-there-are-two-paths)
moved LAN discovery to UDP `7551`.

On the test PC, LANCube was listening at `10.88.0.54` on UDP `19132` and `59441`. Windows Firewall was disabled on the active Domain profile. The configured upstream, `bedrock.example.com:19132` (placeholder), returned HTTP 200 over both HTTP and HTTPS for `GET /v1/join`. The HTTPS response contained NetherNet server metadata, including protocol, version, player counts, and transport details. This confirms signaling reachability **from the PC**. The iPhone did not list the server through the current proxy; no iOS, Android, or PS5 NetherNet join has been verified.

## Recommended approach

Use a desktop NetherNet helper for discovery and the initial join. When a client selects the LAN listing, the helper hosts a brief local WebRTC session, waits until the client can accept a Bedrock `Transfer`, and sends the real server's hostname and port. The client then connects directly to the upstream and authenticates as itself. This preserves upstream authentication and allow-lists. The player’s device must be able to reach the upstream signaling and game endpoints directly.

- **Windows proof of concept:** Try [FlowLabsWorks/NetherNetProxy](https://github.com/FlowLabsWorks/NetherNetProxy) with an upstream server and HTTPS enabled. It has Windows builds and documents successful Xbox and Windows joins on 26.70; its PlayStation path is explicitly untested. Check macOS packaging before choosing it as a release dependency.
- **Release candidate:** Evaluate [BedrockLan](https://github.com/DanTheMan827/BedrockLan) for its versioned packet layouts, status polling, and after-spawn transfer support. It is a .NET source integration with no published GitHub release as of this assessment. Confirm the build and redistribution terms for both BedrockLan (MPL-2.0) and its WebRTC dependency, SIPSorcery, which has an additional use restriction. Pin the revision of whichever helper is selected.
- **Dual-protocol support:** Run the NetherNet and legacy RakNet listeners side by side for the active server when legacy support is enabled and the upstream supports both join paths. Advertise only paths that can join the upstream. Older clients still need a RakNet upstream compatible with their game version. A RakNet-only upstream cannot be made joinable from a NetherNet-only client by advertising it or sending a Transfer alone. A transport-translating gameplay proxy is outside this handoff.
- **Settings:** Add a persistent **Legacy RakNet listener** on/off switch. Turning it off stops only RakNet. Keep the existing port-range settings for RakNet's secondary UDP listener; NetherNet discovery uses UDP `7551`, and any additional WebRTC ports are managed separately. Use one shared network adapter selection for both listeners.

## Integration plan

1. **Prove the join path before wiring Electron.** Run the candidate helper on the Windows PC and advertise only the upstream server, using `bedrock.example.com:19132` as a placeholder. Use `bedrock.example.com` as the transfer hostname. Test discovery and arrival in the real game on iPhone, Android, and PS5 separately. On iOS, enable Minecraft's Local Network permission. Use a network where the PC and clients share the same broadcast domain.
2. **Tie both listeners to the active server.** In [`electron/main.ts`](../electron/main.ts), manage both listeners through the existing serialized activate/deactivate flow. Pass the validated host and port to the NetherNet helper without a shell. Apply the legacy switch to the active server without restarting NetherNet, and apply adapter changes to both listeners. Report each listener as active only after it has bound and can advertise the target. Report bind failures, an unsupported upstream, or an unexpected helper exit in the existing renderer error flow. Restore the active server and listener settings on relaunch; stop both listeners on deactivation, active-server deletion, and app quit. Ensure switching targets or retrying cannot leave behind a child process or stale advertisement.
3. **Update status queries.** `getServerInfo` currently uses GameDig's Bedrock UDP query. Check NetherNet metadata via `/v1/join` for NetherNet targets and keep the existing query for RakNet. Verify that a NetherNet-only server shows its name and player count and isn't incorrectly marked offline. Keep HTTPS certificate verification on.
4. **Package and document the helper.** Bundle the pinned executable outside Electron's ASAR with the required notices. Verify packaged builds on each supported desktop OS and architecture; avoid requiring players to install an SDK. Keep NetherNet ports distinct from the legacy port-range setting. If the firewall is enabled, scope inbound access to the helper on the LAN: UDP `7551` handles discovery, and the WebRTC join may use additional UDP ports depending on the helper. Verify that discovery works on the selected LAN interface; a unicast socket test does not prove broadcast reception.

## Acceptance checks

| Check | Pass condition |
| --- | --- |
| iPhone, Android, and PS5 on current Bedrock | On each device, the upstream server appears in LAN Games and selecting it loads the real server with the player's own account. Record the exact game versions and results separately. |
| Listing works but joining fails | Logs distinguish the local WebRTC handshake, Transfer, and the subsequent direct join. If the failure follows Transfer, check upstream signaling over publicly trusted HTTPS and device reachability of the upstream UDP game endpoint. Some 26.70 clients have stricter HTTPS requirements; behavior on PS5 is unverified. |
| Lifecycle | Switching servers replaces the listing. Deactivation and quit remove it and release the listener. Relaunch restores the saved active server. Occupied UDP `7551` and helper startup or exit failures are visible and recoverable. |
| Dual-protocol operation and settings | With the legacy switch on and a compatible upstream, current NetherNet and older RakNet clients can discover and join through their respective listeners while both are running. RakNet's secondary listener uses the configured range. Turning the switch off releases the RakNet ports while NetherNet stays available. Changing the shared adapter moves both enabled listeners to the selected interface. The switch state persists across relaunch. |
| Packaging | A fresh packaged desktop build runs the helper without a separately installed SDK. |

**Release gate:** Treat PS5 support as expected, not verified, until a real PS5 completes discovery **and** joins the upstream. Use the same standard for iOS and Android.

## Implementation and verification

The historical Electron release used
[NetherNetProxy v0.2.1 at `2dd77a2`](https://github.com/FlowLabsWorks/NetherNetProxy/tree/2dd77a2c34402c264b5da4b495ce7adc0a32b390)
with LANCube integration in Go. The current Rust implementation and its
attribution are in the root workspace. BedrockLan offered versioned layouts,
but its WebRTC build uses SIPSorcery under
[additional redistribution and use restrictions](https://github.com/DanTheMan827/BedrockLan/blob/aabd56500b8582690cee3e4dde03c212526dcf88/licenses/SIPSorcery.txt);
no BedrockLan or SIPSorcery code is bundled.

Windows x64 smoke tests confirmed that the helper announced the configured upstream server (upstream **26.70**, protocol **2259**) after fetching HTTPS metadata and replied to a synthetic IPv4 broadcast on the selected adapter. A packaged build also passed dual-listener startup against a test upstream, RakNet broadcast replies on both configured ports, adapter changes, server switching, legacy toggle and persistence, recovery from an occupied port and an unexpected helper exit, active-server deletion, and quit.

The Windows x64 portable executable also passed the startup, switching, settings, and recovery smoke checks. Unpacked packages were built for Windows and Linux on x64 and arm64. The Linux x64 packaged helper answered the same discovery broadcast under WSL; the full Linux desktop app has not been run. macOS x64 and arm64 helper builds succeeded; packaging and runtime checks still require macOS. Native arm64 runtime checks remain open.

| Device | Minecraft version tested | LAN listing | Arrival on the upstream server |
| --- | --- | --- | --- |
| iPhone | Protocol 2259 | Verified via the `LANCube: <server name>` entry | Verified with the Windows x64 portable build |
| Android | — | Pending device test | Pending device test |
| PS5 | — | Pending device test | Pending device test |

The Rust/Tauri candidate runs alongside this implementation. The maintainer
verified a headless Rust NetherNet join on iPhone. The real-device RakNet
check was waived because an older compatible client was unavailable. See the
[Rust rewrite verification record](rust-rewrite-handoff.md#verification-record).

Windows x64 loopback tests for the Rust candidate verified NetherNet discovery
through a failed metadata refresh, withdrawal during a sustained failure, and
advertisement recovery. A synthetic WebRTC peer received a Bedrock Transfer.
RakNet replied after a dropped probe and recovered automatically after an
occupied UDP `19132` was released. Changing legacy settings and retrying left
the ready NetherNet listener running. These tests did not use a Minecraft client.

## Automated packet regression suites

The Rust tests include independent NetherNet wire vectors generated with the
pinned Go encoder, fixed RakNet datagrams sent through local UDP peers, and
Bedrock NetworkSettings/Transfer byte expectations at the protocol-2259 boundary.
NetherNet listener tests exercise reliable signaling retries and acknowledgement
cancellation; media tests exercise local WebRTC batch framing and reassembly.
Fixture provenance is documented alongside the tests. These are synthetic
protocol fixtures and local peers, not captured Minecraft sessions.

Run `cargo test --locked -p lancube-core` to include all packet suites. They also
run in the normal workspace CI tests. Physical-device discovery, broadcast
delivery, and arrival on the upstream remain separate checks recorded above.

December 25, 2026 verification: Windows x64 workspace tests passed with default
test parallelism, including the local UDP and WebRTC packet suites. Workspace
formatting and Clippy (`-D warnings`) also passed. The local Tauri test build
required adding the installed Windows SDK's `x64` tools directory to `PATH` for
`rc.exe`. No physical console was used for this automated verification.

### Console-specific evidence and regression scope

- **PS4 reliable signaling:** [go-nethernet #82](https://github.com/df-mc/go-nethernet/pull/82)
  documents PS4/BDS 26.70 packet observations: version 1, reliable message/ACK
  packet IDs 3/4, sequences starting at 1, and retries after 100, 200, 400, then
  500 ms intervals. The local signaling suite exercises this behavior.
- **Small LAN answers:** [go-nethernet #79](https://github.com/df-mc/go-nethernet/pull/79)
  reports Xbox dropping fragmented answers; #82 also reports PS4 needing a
  short answer. The local listener test checks the generated LAN answer stays
  within the documented 1140-byte signal budget, fits a 1280-byte IP packet,
  and omits the HTTP-signaling identity assertion. This checks the generated
  loopback answer, not every physical multi-adapter configuration.
- **Nintendo MTU report:** a [Switch 26.62 field report](https://github.com/Pugmatt/BedrockConnect/issues/730#issuecomment-6723781155)
  describes resource-pack stalls disappearing with a 1400-byte Wi-Fi MTU.
  The large-batch WebRTC regression checks actual datagrams in both directions
  against that IPv4 MTU budget. The report suggests fragmentation sensitivity;
  it does not establish a universal Nintendo packet-size limit.
- **Split-screen headers:** the [Bedrock packet header](https://wiki.bedrock.dev/servers/bedrock#gamepacket-header)
  includes two-bit sender and target subclient IDs above the ten-bit packet ID.
  Fixed header fixtures check packet-ID extraction for all 16 combinations.
  This is framing coverage, not verification of complete split-screen joins.
- **PS5 and Nintendo HTTPS after Transfer:** [BedrockConnect #730](https://github.com/Pugmatt/BedrockConnect/issues/730)
  includes PS5 26.70 captures showing HTTPS on the signaling port and rejection
  of an untrusted certificate, followed by successful joins using a matching
  hostname and publicly trusted certificate. It also includes Switch/Switch 2
  connection reports, including successful HTTPS deployments. The Transfer
  fixtures verify the original hostname and port survive serialization.
  Certificate trust, console DNS, and direct upstream connectivity need device
  checks; a successful local WebRTC test does not establish those results.

These upstream observations inform regression cases; they are not LANCube
PS4, PS5, or Nintendo compatibility certifications or console packet captures.

## References

- [Mojang: Bedrock 26.60 changelog](https://www.minecraft.net/en-us/article/minecraft--bedrock-edition-26-60-changelog)
- [Mojang: Bedrock 26.70 changelog](https://www.minecraft.net/en-us/article/minecraft--bedrock-edition-26-70-changelog)
- [BedrockLan: NetherNet join modes and Transfer timing](https://github.com/DanTheMan827/BedrockLan#nethernet-joins)
- [NetherNetProxy: device compatibility and HTTPS requirements](https://github.com/FlowLabsWorks/NetherNetProxy#compatibility)
