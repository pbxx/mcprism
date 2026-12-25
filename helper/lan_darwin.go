package main

import (
	"net"

	"golang.org/x/sys/unix"
)

func configureLAN(fd uintptr, iface *net.Interface) error {
	if iface == nil {
		return nil
	}
	return unix.SetsockoptInt(int(fd), unix.IPPROTO_IP, unix.IP_BOUND_IF, iface.Index)
}
