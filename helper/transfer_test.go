package main

import (
	"bytes"
	"errors"
	"io"
	"log/slog"
	"testing"
)

func TestTransferAfterSpawn(t *testing.T) {
	for _, confirmation := range []struct {
		name string
		id   uint32
	}{
		{"initialized", idSetLocalPlayerAsInitialised},
		{"player input", idPlayerAuthInput},
	} {
		t.Run(confirmation.name, func(t *testing.T) {
			conn := &transferTestConn{t: t}
			requests := []frame{
				{id: idRequestNetworkSettings, payload: []byte{0, 0, 8, 211}}, // 2259
				{id: idLogin},
				{id: idResourcePackClientResponse, payload: []byte{2}},
				{id: idResourcePackClientResponse, payload: []byte{3}},
				{id: confirmation.id}, // Early confirmation must not transfer.
				{id: idRequestChunkRadius},
				{id: confirmation.id},
			}
			for i, request := range requests {
				batch, err := encodeBatch([]frame{request}, i != 0)
				if err != nil {
					t.Fatal(err)
				}
				conn.requests = append(conn.requests, batch)
			}

			log := slog.New(slog.NewTextHandler(io.Discard, nil))
			if err := serveTransfer(conn, "example.com", 19132, log, false); !errors.Is(err, errTransferWritten) {
				t.Fatalf("expected Transfer after spawn, got %v", err)
			}
		})
	}
}

var errTransferWritten = errors.New("transfer written")

type transferTestConn struct {
	t          *testing.T
	requests   [][]byte
	compressed bool
	spawnSent  bool
}

func (c *transferTestConn) ReadPacket() ([]byte, error) {
	if len(c.requests) == 0 {
		return nil, io.EOF
	}
	batch := c.requests[0]
	c.requests = c.requests[1:]
	return batch, nil
}

func (c *transferTestConn) Write(b []byte) (int, error) {
	frames, err := decodeBatch(b, c.compressed)
	if err != nil {
		return 0, err
	}
	for _, f := range frames {
		switch f.id {
		case idNetworkSettings:
			c.compressed = true
		case idPlayStatus:
			c.spawnSent = c.spawnSent || bytes.Equal(f.payload, tplPlayStatusSpawn)
		case idTransfer:
			if !c.spawnSent || len(c.requests) != 0 {
				c.t.Fatal("Transfer was sent before the client confirmed spawn")
			}
			// Stop at the Transfer write rather than wait through the disconnect grace period.
			return len(b), errTransferWritten
		}
	}
	return len(b), nil
}

func (c *transferTestConn) Close() error { return nil }
