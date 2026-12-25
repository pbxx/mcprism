# MCPrism NetherNet implementation handoff

**Assessment date:** December 25, 2026

**Goal:** Make MCPrism’s active server appear in Minecraft Bedrock’s LAN Games list and be joinable from current iOS, Android, and PS5 clients. MCPrism still runs on the desktop.

## Diagnosis

MCPrism currently forwards IPv4 UDP traffic using [`electron/mcproxy.ts`](../electron/mcproxy.ts). It binds UDP `19132` and a second port picked from the configured range (`49000–65535` by default). Neither listener implements NetherNet discovery or joins. [Mojang made NetherNet the dedicated-server default in 26.50](https://learn.microsoft.com/en-us/minecraft/creator/documents/update1.26.50), and the [26.60 client transition](https://github.com/DanTheMan827/BedrockLan#why-there-are-two-paths) moved LAN discovery to NetherNet on UDP `7551`. Opening that port alone won't make the existing proxy answer NetherNet clients.

On the test PC, MCPrism was listening at `10.88.0.54` on UDP `19132` and `59441`. Windows Firewall was disabled on the active Domain profile. The configured upstream, `bedrock.talonmc.net:19132`, returned HTTP 200 over both HTTP and HTTPS for `GET /v1/join`. The HTTPS response contained NetherNet server metadata, including protocol, version, player counts, and transport details. This confirms signaling reachability **from the PC**. The iPhone did not list the server through the current proxy; no iOS, Android, or PS5 NetherNet join has been verified.

## Recommended approach

Use a desktop NetherNet helper for discovery and the initial join. When a client selects the LAN listing, the helper hosts a brief local WebRTC session, waits until the client can accept a Bedrock `Transfer`, and sends the real server's hostname and port. The client then connects directly to the upstream and authenticates as itself. This preserves upstream authentication and allow-lists. The player’s device must be able to reach the upstream signaling and game endpoints directly.

- **Windows proof of concept:** Try [FlowLabsWorks/NetherNetProxy](https://github.com/FlowLabsWorks/NetherNetProxy) with TalonMC and HTTPS enabled. It has Windows builds and documents successful Xbox and Windows joins on 26.70; its PlayStation path is explicitly untested. Check macOS packaging before choosing it as a release dependency.
- **Release candidate:** Evaluate [BedrockLan](https://github.com/DanTheMan827/BedrockLan) for its versioned packet layouts, status polling, and after-spawn transfer support. It is a .NET source integration with no published GitHub release as of this assessment. Confirm the build and redistribution terms for both BedrockLan (MPL-2.0) and its WebRTC dependency, SIPSorcery, which has an additional use restriction. Pin the revision of whichever helper is selected.
- **Legacy behavior:** Keep the existing RakNet proxy available for older clients. A RakNet-only upstream cannot be made joinable from a NetherNet-only client by advertising it or sending a Transfer alone. A transport-translating gameplay proxy is outside this handoff.

## Integration plan

1. **Prove the join path before wiring Electron.** Run the candidate helper on the Windows PC and advertise only `bedrock.talonmc.net:19132`. Use `bedrock.talonmc.net` as the transfer hostname. Test discovery and arrival in the real game on iPhone, Android, and PS5 separately. On iOS, enable Minecraft's Local Network permission. Use a network where the PC and clients share the same broadcast domain.
2. **Tie the helper to the active server.** In [`electron/main.ts`](../electron/main.ts), add the NetherNet backend behind the existing serialized activate/deactivate flow. Pass the validated host and port to the helper without a shell. Consider activation successful only when the chosen backend has bound its listener and can advertise the target. Report bind failures, an unsupported upstream, or an unexpected helper exit in the existing renderer error flow. Start on saved-state restore; stop on deactivation, active-server deletion, and app quit. Ensure switching targets or retrying cannot leave behind a child process or stale advertisement.
3. **Update status queries.** `getServerInfo` currently uses GameDig's Bedrock UDP query. Check NetherNet metadata via `/v1/join` for NetherNet targets and keep the existing query for RakNet. Verify that a NetherNet-only server shows its name and player count and isn't incorrectly marked offline. Keep HTTPS certificate verification on.
4. **Package and document the helper.** Bundle the pinned executable outside Electron's ASAR with the required notices. Verify packaged builds on each supported desktop OS and architecture; avoid requiring players to install an SDK. Keep NetherNet ports distinct from the legacy port-range setting. If the firewall is enabled, scope inbound access to the helper on the LAN: UDP `7551` handles discovery, and the WebRTC join may use additional UDP ports depending on the helper. Verify that discovery works on the selected LAN interface; a unicast socket test does not prove broadcast reception.

## Acceptance checks

| Check | Pass condition |
| --- | --- |
| iPhone, Android, and PS5 on current Bedrock | On each device, TalonMC appears in LAN Games and selecting it loads the real server with the player's own account. Record the exact game versions and results separately. |
| Listing works but joining fails | Logs distinguish the local WebRTC handshake, Transfer, and the subsequent direct join. If the failure follows Transfer, check upstream signaling over publicly trusted HTTPS and device reachability of the upstream UDP game endpoint. Some 26.70 clients have stricter HTTPS requirements; behavior on PS5 is unverified. |
| Lifecycle | Switching servers replaces the listing. Deactivation and quit remove it and release the listener. Relaunch restores the saved active server. Occupied UDP `7551` and helper startup or exit failures are visible and recoverable. |
| Legacy and packaging | A known-good legacy RakNet setup still works; a fresh packaged desktop build runs the helper without a separately installed SDK. |

**Release gate:** Treat PS5 support as expected, not verified, until a real PS5 completes discovery **and** joins the upstream. Use the same standard for iOS and Android.

## References

- [Mojang: Bedrock 26.60 changelog](https://www.minecraft.net/en-us/article/minecraft--bedrock-edition-26-60-changelog)
- [Mojang: Bedrock 26.70 changelog](https://www.minecraft.net/en-us/article/minecraft--bedrock-edition-26-70-changelog)
- [BedrockLan: NetherNet join modes and Transfer timing](https://github.com/DanTheMan827/BedrockLan#nethernet-joins)
- [NetherNetProxy: device compatibility and HTTPS requirements](https://github.com/FlowLabsWorks/NetherNetProxy#compatibility)
