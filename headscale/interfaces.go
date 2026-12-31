package main

import (
	"net"
	"net/netip"
	"sync"
	"sync/atomic"

	"tailscale.com/net/netmon"
)

var (
	card atomic.Pointer[[]net.Addr]
	once sync.Once
)

// interfaces gives Tailscale a single network card, with the addresses read by the app.
func interfaces(addrs []string) {
	var l []net.Addr
	for _, a := range addrs {
		if p, err := netip.ParsePrefix(a); err == nil {
			l = append(l, &net.IPNet{IP: p.Addr().AsSlice(), Mask: net.CIDRMask(p.Bits(), p.Addr().BitLen())})
		}
	}
	card.Store(&l)
	once.Do(func() {
		netmon.RegisterInterfaceGetter(func() ([]netmon.Interface, error) {
			return []netmon.Interface{{Interface: &net.Interface{Index: 1, MTU: 1500, Name: "rete", Flags: net.FlagUp | net.FlagRunning | net.FlagMulticast}, AltAddrs: *card.Load()}}, nil
		})
		route("rete")
	})
}
