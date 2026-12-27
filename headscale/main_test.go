package main

import (
	"bytes"
	"context"
	"net/netip"
	"os"
	"testing"

	"tailscale.com/ipn"
	"tailscale.com/ipn/ipnstate"
	"tailscale.com/types/key"
	"tailscale.com/types/views"
)

func TestStore(t *testing.T) {
	p, k := t.TempDir()+"/device", bytes.Repeat([]byte{7}, 32)
	s, _ := openStore(p, k)
	if err := s.WriteState("a", []byte("chiave segreta")); err != nil {
		t.Fatal(err)
	}
	if raw, _ := os.ReadFile(p); bytes.Contains(raw, []byte("segreta")) {
		t.Fatal("in chiaro sul disco")
	}
	s, _ = openStore(p, k)
	if v, err := s.ReadState("a"); err != nil || string(v) != "chiave segreta" {
		t.Fatal(v, err)
	}
	s, err := openStore(p, bytes.Repeat([]byte{8}, 32))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.ReadState("a"); err != ipn.ErrStateNotExist {
		t.Fatal("letto con la chiave sbagliata")
	}
}

func TestFind(t *testing.T) {
	v := views.SliceOf([]netip.Prefix{netip.MustParsePrefix("100.64.0.2/32"), netip.MustParsePrefix("10.1.0.0/23"), netip.MustParsePrefix("0.0.0.0/0")})
	st := &ipnstate.Status{Peer: map[key.NodePublic]*ipnstate.PeerStatus{key.NewNode().Public(): {DNSName: "nas.rete.example.", TailscaleIPs: []netip.Addr{netip.MustParseAddr("100.64.0.2")}, AllowedIPs: &v}}}
	for h, ok := range map[string]bool{"100.64.0.2": true, "10.1.1.9": true, "10.1.2.9": false, "8.8.8.8": false, "NAS": true, "nas.rete.example": true, "127.0.0.1": false, "localhost": false} {
		if _, err := find(context.Background(), st, h); (err == nil) != ok {
			t.Error(h, err)
		}
	}
}
