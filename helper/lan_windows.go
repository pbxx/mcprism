package main

import (
	"encoding/binary"
	"net"

	"golang.org/x/sys/windows"
)

func configureLAN(fd uintptr, iface *net.Interface) error {
	const (
		// Winsock socket options from winsock2.h and ws2ipdef.h.
		exclusiveAddrUse = -5
		ipIfList         = 28
		ipAddIfList      = 29
		ipUnicastIf      = 31
	)
	socket := windows.Handle(fd)
	if err := windows.SetsockoptInt(socket, windows.SOL_SOCKET, exclusiveAddrUse, 1); err != nil || iface == nil {
		return err
	}
	if err := windows.SetsockoptInt(socket, windows.IPPROTO_IP, ipIfList, 1); err != nil {
		return err
	}
	if err := windows.SetsockoptInt(socket, windows.IPPROTO_IP, ipAddIfList, iface.Index); err != nil {
		return err
	}
	var index [4]byte
	binary.BigEndian.PutUint32(index[:], uint32(iface.Index))
	return windows.SetsockoptInt(socket, windows.IPPROTO_IP, ipUnicastIf, int(binary.NativeEndian.Uint32(index[:])))
}
