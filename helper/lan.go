package main

import (
	"context"
	"fmt"
	"net"
	"net/netip"
	"os"
	"syscall"
)

// An address alone does not identify the discovery socket: a unicast bind can
// drop LAN broadcasts. Bind the wildcard address and scope it to the adapter.
var lanAdapter *net.Interface
var lanIP netip.Addr

func selectLAN(address string) error {
	if address == "" {
		return nil
	}
	ip, err := netip.ParseAddr(address)
	if err != nil || !ip.Is4() {
		return fmt.Errorf("invalid LAN IPv4 address: %q", address)
	}
	ifaces, err := net.Interfaces()
	if err != nil {
		return err
	}
	for _, iface := range ifaces {
		if iface.Flags&net.FlagUp == 0 {
			continue
		}
		addrs, err := iface.Addrs()
		if err != nil {
			continue
		}
		for _, addr := range addrs {
			prefix, err := netip.ParsePrefix(addr.String())
			if err == nil && prefix.Addr().Unmap() == ip {
				lanAdapter, lanIP = &iface, ip
				return nil
			}
		}
	}
	return fmt.Errorf("no live network adapter has address %s", ip)
}

func listenLAN(ctx context.Context, bind string) (*net.UDPConn, error) {
	cfg := net.ListenConfig{Control: func(_, _ string, raw syscall.RawConn) error {
		var optionErr error
		if err := raw.Control(func(fd uintptr) { optionErr = configureLAN(fd, lanAdapter) }); err != nil {
			return err
		}
		return optionErr
	}}
	conn, err := cfg.ListenPacket(ctx, "udp4", bind)
	if err != nil {
		return nil, err
	}
	return conn.(*net.UDPConn), nil
}

// Electron owns the write end of this pipe. EOF also cleans up after a crash.
func stopOnParentExit(stop context.CancelFunc) {
	go func() {
		var buf [1]byte
		for {
			if _, err := os.Stdin.Read(buf[:]); err != nil {
				stop()
				return
			}
		}
	}()
}
