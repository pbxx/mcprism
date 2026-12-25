---
title: Add and activate a server
description: Save an upstream Bedrock server and announce it in Minecraft LAN Games.
---

This walkthrough takes you from a fresh install to joining a server from Minecraft on the same network.

## 1. Open LANCube

Launch LANCube on the desktop that shares a network with the players. On the **My Servers** page, you'll see an inactive **Active Server** placeholder and an empty saved server list.

## 2. Add the upstream server

In the **Enter server address here** field, enter the server address as `hostname`, `hostname:port`, or an IPv4 address with an optional port. For example:

```text
bedrock.example.com:19132
```

If you leave out the port, LANCube uses `19132`. Click **Add Server**. LANCube validates the address and port, saves the server, and tries to look up its name and player count when it's reachable.

## 3. Activate the server

Hover over the saved server card and click the green power button to activate it. The server moves to the **Active Server** section at the top of the page.

The status bar shows the state of both listeners:

- **NetherNet** — always used while a server is active. This is the current Bedrock LAN discovery path.
- **RakNet** — shown as `active`, `off`, or `inactive` depending on the legacy listener setting and whether it started.

LANCube remembers your saved servers, settings, and active server across restarts.

## 4. Join from Minecraft

On a player's device connected to the same local network:

1. Open Minecraft Bedrock Edition and sign in with a Microsoft account that can join the upstream server.
2. Go to **Play → LAN Games**.
3. Select the entry named **LANCube: \<server name\>**.
4. Accept the transfer or join prompt if Minecraft shows one.

Your device then connects directly to the upstream server. If you don't see the entry, or the join fails, check [Network and firewall](../network-and-firewall/) and [Troubleshooting](../troubleshooting/).

## 5. Stop or switch servers

- To stop advertising a server, click the power button on the **Active Server** card.
- To switch servers, activate another saved server or add a new one. Only one server is active at a time.
- Deactivating the server, deleting the active server, or quitting LANCube removes the LAN listing and releases the listener ports.

## Tune the listeners

Open **Settings** to choose the network adapter used by both listeners and to configure legacy RakNet. See [Network and firewall](../network-and-firewall/) for the ports and firewall rules.
