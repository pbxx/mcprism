---
title: Network and firewall
description: Choose the right adapter and allow Minecraft LAN discovery and joins.
---

MCPrism announces your active server to players on the local network. The desktop and the players' devices must be able to exchange local broadcasts and reach each other on the local network.

## Use the same local network

Keep the MCPrism desktop and the players' devices on the same LAN or Wi-Fi network. Guest networks, access point isolation, VLANs, and VPNs can block the broadcast traffic that Minecraft uses to find LAN games.

If the desktop has several adapters or a VPN, open **Settings → Network adapter** and select the adapter connected to the players' network. Both NetherNet and the legacy RakNet listener use this adapter. You can also leave **All adapters** selected. Changes are saved and applied automatically.

## Allow inbound traffic

### NetherNet

NetherNet is always on while a server is active.

- Allow inbound **UDP 7551** from your local network for Minecraft LAN discovery.
- The bundled `nethernet-proxy` helper also uses additional UDP ports chosen automatically for the brief local WebRTC join session. In your firewall, allow inbound UDP for the bundled helper executable on private/local networks rather than only a single fixed port.

On iOS, grant Minecraft **Local Network** access in the system settings. On Windows, allow the bundled helper through Windows Firewall for your local network if prompted.

### Legacy RakNet

The **Legacy RakNet listener** setting is enabled by default for older Bedrock clients and compatible RakNet upstreams. It uses:

- **UDP 19132** for the primary listener.
- A secondary port from the configured range, which defaults to **49000–65535**.

You can change the secondary port range in **Settings**, or turn the legacy listener off if you only need NetherNet. Changing the switch or port range does not interrupt NetherNet.

## What the player's device needs

MCPrism does not proxy gameplay traffic. After the LAN handoff, the player's device connects directly to the upstream server.

- The device must be able to reach the upstream server's NetherNet signaling and UDP game endpoints.
- Some current clients require the upstream signaling endpoint to use publicly trusted HTTPS, and the upstream hostname must be on its certificate.
- A RakNet-only upstream needs an older RakNet-capable Minecraft client.
- The upstream still handles Microsoft authentication and allow-lists. Players sign in with their own account and need permission to join the server.

## If something isn't working

Check the listener status bar and the log file as described in [Troubleshooting](../troubleshooting/).
