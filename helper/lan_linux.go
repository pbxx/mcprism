package main

import (
	"net"

	"golang.org/x/sys/unix"
)

func configureLAN(fd uintptr, iface *net.Interface) error {
	if iface == nil {
		return nil
	}
	return unix.BindToDevice(int(fd), iface.Name)
}
