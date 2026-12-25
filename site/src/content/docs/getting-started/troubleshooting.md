---
title: Troubleshooting
description: Diagnose MCPrism listener, discovery, and join problems.
---

Most connection problems fall into one of two groups: Minecraft can't see the LAN listing, or it sees the listing but the join fails.

## Check the listener status

The status bar at the top of **My Servers** and **Settings** shows **NetherNet** and **RakNet** states.

- A listener shows **active** once it has started and can advertise the server.
- If a listener fails, the **Active Server** card shows a retry button. Click it to restart the listeners.
- If retrying doesn't help, deactivate the server and activate it again.
- Check that another program isn't already using UDP `7551`, UDP `19132`, or the configured legacy port range. Changing the legacy port range or turning off the legacy listener leaves NetherNet running.

## Open the listener log

MCPrism writes listener diagnostics to `lan-listeners.log` in Electron's user data directory:

- **Windows:** `%APPDATA%\MCPrism\lan-listeners.log`
- **macOS:** `~/Library/Application Support/MCPrism/lan-listeners.log`
- **Linux:** `~/.config/MCPrism/lan-listeners.log`

The log shows helper startup and exits, discovery broadcasts, local WebRTC negotiation failures, local joins, and completed Transfers.

## Server doesn't appear in LAN Games

Check these in order:

1. **Is the server active?** The **Active Server** card must be populated and the NetherNet listener must show **active**.
2. **Is the desktop on the same network?** Move both devices to the same LAN/Wi-Fi, avoid guest networks and VPNs, and select the correct adapter in **Settings**.
3. **Did the firewall allow it?** Allow inbound UDP `7551` and the bundled helper executable from the local network. See [Network and firewall](../network-and-firewall/).
4. **Did iOS block local discovery?** On iPhone and iPad, enable **Local Network** access for Minecraft in iOS Settings.
5. **Is the upstream reachable from the desktop?** If MCPrism can't fetch server metadata or query status, the saved server card may show as offline. Check the address and port and try the server from another device on the same network.

## Listing appears, but joining fails

If Minecraft shows the `MCPrism: <server name>` entry but the join fails:

1. Check the log to see how far the join got. If it logs a completed Transfer, MCPrism's part succeeded and the player's device is now connecting directly to the upstream.
2. Confirm the player's device can reach the upstream hostname and port directly.
3. For current clients, confirm the upstream's NetherNet signaling endpoint uses publicly trusted HTTPS and that the upstream hostname is on the certificate.
4. Confirm the player signed in with a Microsoft account that is allowed to join the upstream server.
5. If the upstream only supports legacy RakNet, use a compatible older Minecraft client and keep **Legacy RakNet listener** enabled in **Settings**.

## Compatibility and current testing

The NetherNet path has been verified with the Windows x64 portable build and an upstream server on an iPhone (Bedrock protocol 2259). Android and PS5 joins, plus native runtime checks on other desktop platforms, are still being verified as part of release checks.

If you find a reproducible issue, include your desktop OS and architecture, Minecraft version, upstream server, the log excerpt, and whether the failure happened before or after Transfer. Report it on the [MCPrism issue tracker](https://github.com/pbxx/mcprism/issues).
