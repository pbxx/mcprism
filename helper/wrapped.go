package main

import (
	"bytes"
	"encoding/binary"
	"errors"
	"io"
	"strings"
)

// A reliable datagram may embed a full Message, an older Message header without
// the discovery version, or just the Message body. The outer header supplies
// the sender and recipient used for acknowledgements in all three cases.
func (pk *discoveryPacket) readWrapped(r *bytes.Reader) error {
	payload, err := io.ReadAll(r)
	if err != nil {
		return err
	}
	text, tail, ok := pk.readWrappedChunk(payload)
	if !ok {
		return errors.New("invalid embedded LAN message")
	}
	var data strings.Builder
	data.WriteString(text)
	for len(tail) > 0 {
		text, remaining, ok := pk.readWrappedChunk(tail)
		if !ok {
			// Some clients append the continuation directly, without another header.
			data.WriteString(strings.TrimRight(string(tail), "\x00"))
			break
		}
		data.WriteString(text)
		tail = remaining
	}
	pk.kind, pk.reliable, pk.data = pktMessage, true, data.String()
	return nil
}

func (pk *discoveryPacket) readWrappedChunk(payload []byte) (text string, tail []byte, ok bool) {
	if len(payload) < 2 {
		return "", nil, false
	}
	length := int(binary.LittleEndian.Uint16(payload))
	if length < 2 || length > len(payload) {
		return "", nil, false
	}
	embedded := payload[2:length]
	for _, headerSize := range []int{18, 10, 0} {
		if len(embedded) < headerSize+12 {
			continue
		}
		if headerSize != 0 && (binary.LittleEndian.Uint16(embedded) != pktMessage ||
			binary.LittleEndian.Uint64(embedded[2:]) != pk.sender) {
			continue
		}
		body := embedded[headerSize:]
		if binary.LittleEndian.Uint64(body) != pk.recipient {
			continue
		}
		textLength := binary.LittleEndian.Uint32(body[8:])
		if textLength <= uint32(len(body)-12) {
			return string(body[12:]), payload[length:], true
		}
	}
	return "", nil, false
}
