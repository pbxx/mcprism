package main

import (
	"encoding/binary"
	"testing"
)

func TestWrappedLANOfferLayouts(t *testing.T) {
	const sender, recipient, nonce, sequence = 11, 22, 33, 44
	const offer = "CONNECTREQUEST 123 v=0\r\n"
	const continuation = "a=mid:0\r\n"
	makeChunk := func(headerSize int, text string) []byte {
		header := make([]byte, headerSize)
		if headerSize > 0 {
			binary.LittleEndian.PutUint16(header, pktMessage)
			binary.LittleEndian.PutUint64(header[2:], sender)
		}
		embedded := append(header, messageBody(recipient, text)...)
		return append(binary.LittleEndian.AppendUint16(nil, uint16(len(embedded)+2)), embedded...)
	}

	for _, tc := range []struct {
		name string
		body []byte
	}{
		{"full header with raw continuation", append(makeChunk(18, offer), continuation...)},
		{"short header with framed continuation", append(makeChunk(10, offer), makeChunk(10, continuation)...)},
		{"message body only", makeChunk(0, offer+continuation)},
	} {
		t.Run(tc.name, func(t *testing.T) {
			body := append(reliableHeader(recipient, nonce, sequence), tc.body...)
			pk, err := openPacket(sealPacket(pktReliable, sender, body))
			if err != nil {
				t.Fatal(err)
			}
			if !pk.reliable || pk.kind != pktMessage || pk.sender != sender || pk.recipient != recipient ||
				pk.nonce != nonce || pk.sequence != sequence {
				t.Fatalf("incorrect message routing or acknowledgement fields: %+v", pk)
			}
			sig, err := parseSignal(pk.data)
			if err != nil || sig.typ != sigOffer || sig.connID != 123 || sig.data != "v=0\r\n"+continuation {
				t.Fatalf("unexpected offer: %+v, %v", sig, err)
			}
		})
	}

	t.Run("mismatched recipient", func(t *testing.T) {
		body := append(reliableHeader(recipient+1, nonce, sequence), makeChunk(18, offer)...)
		if _, err := openPacket(sealPacket(pktReliable, sender, body)); err == nil {
			t.Fatal("accepted a wrapped message addressed to a different recipient")
		}
	})
}
