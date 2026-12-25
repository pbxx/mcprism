package main

import (
	"bytes"
	"testing"
)

func TestLANAdvertisementUsesLocalAuth(t *testing.T) {
	card := serverCard{Nonce: "test"}
	// Format 7 ends with editor, hardcore, online auth, self-signed auth,
	// the length-prefixed nonce, and the LAN connection type (zigzag 4).
	want := []byte{0, 0, 0, 1, 4, 't', 'e', 's', 't', 8}
	if data := card.marshal(); !bytes.HasSuffix(data, want) {
		t.Fatalf("incorrect LAN advertisement auth flags: %x", data)
	}
}
