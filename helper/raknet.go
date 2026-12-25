package main

import (
	"context"
	"encoding/binary"
	"errors"
	"fmt"
	"log/slog"
	"net"
	"net/netip"
	"strconv"
	"strings"
	"sync"
	"time"
)

// The legacy listener forwards UDP as before, with a separate upstream socket
// for each client and each local port.
func runRakNet(ctx context.Context, log *slog.Logger, target string, secondary int) error {
	if secondary < 0 || secondary > 65535 || secondary == 19132 || secondary == 7551 {
		return fmt.Errorf("invalid secondary RakNet port: %d", secondary)
	}
	upstream, err := net.ResolveUDPAddr("udp4", target)
	if err != nil {
		return err
	}
	primary, err := listenLAN(ctx, ":19132")
	if err != nil {
		return err
	}
	defer primary.Close()
	extra, err := listenLAN(ctx, fmt.Sprintf(":%d", secondary))
	if err != nil {
		return err
	}
	defer extra.Close()

	failures := make(chan error, 2)
	for _, listener := range []*net.UDPConn{primary, extra} {
		go func() { failures <- forwardRakNet(listener, upstream, log) }()
	}
	log.Info("RakNet listening", "primary", 19132, "secondary", extra.LocalAddr())
	select {
	case <-ctx.Done():
		return nil
	case err := <-failures:
		return err
	}
}

func forwardRakNet(listener *net.UDPConn, upstream *net.UDPAddr, log *slog.Logger) error {
	var mu sync.Mutex
	peers := make(map[netip.AddrPort]*net.UDPConn)
	buf := make([]byte, 65535)
	localPort := listener.LocalAddr().(*net.UDPAddr).Port
	for {
		n, client, err := listener.ReadFromUDPAddrPort(buf)
		if err != nil {
			return err
		}
		mu.Lock()
		peer := peers[client]
		if peer == nil && len(peers) < 256 {
			peer, err = net.DialUDP("udp4", nil, upstream)
			if err == nil {
				peers[client] = peer
				_ = peer.SetReadDeadline(time.Now().Add(10 * time.Second))
				go func(peer *net.UDPConn, client netip.AddrPort) {
					defer func() {
						mu.Lock()
						delete(peers, client)
						mu.Unlock()
						_ = peer.Close()
					}()
					reply := make([]byte, 65535)
					for {
						n, err := peer.Read(reply)
						if err != nil {
							return
						}
						_, err = listener.WriteToUDPAddrPort(localRakNetPong(reply[:n], localPort), client)
						if errors.Is(err, net.ErrClosed) {
							return
						}
					}
				}(peer, client)
			}
		}
		if peer != nil {
			_ = peer.SetReadDeadline(time.Now().Add(10 * time.Second))
			_, err = peer.Write(buf[:n])
		}
		mu.Unlock()
		if err != nil {
			log.Debug("RakNet forwarding failed", "error", err)
		}
	}
}

// A Bedrock pong may tell the client which port to join. That port belongs to
// the upstream; clients must connect to the local socket that answered them.
func localRakNetPong(packet []byte, port int) []byte {
	const lengthOffset = 33 // ID, time, GUID, and RakNet magic
	const statusOffset = lengthOffset + 2
	if len(packet) < statusOffset || packet[0] != 0x1c ||
		int(binary.BigEndian.Uint16(packet[lengthOffset:])) != len(packet)-statusOffset {
		return packet
	}
	fields := strings.Split(string(packet[statusOffset:]), ";")
	if len(fields) <= 10 || fields[0] != "MCPE" {
		return packet
	}
	fields[10] = strconv.Itoa(port)
	status := strings.Join(fields, ";")
	if len(status) > 65535-statusOffset {
		return packet
	}
	reply := append([]byte(nil), packet[:lengthOffset]...)
	reply = binary.BigEndian.AppendUint16(reply, uint16(len(status)))
	return append(reply, status...)
}
