// Per le prove: un dispositivo della rete che risponde. Uso: test SERVER CHIAVE CARTELLA PORTA DESTINAZIONE [rete annunciata]
package main

import (
	"context"
	"fmt"
	"io"
	"net"
	"net/netip"
	"os"

	"tailscale.com/envknob"
	"tailscale.com/ipn"
	"tailscale.com/tsnet"
)

func no(err error) {
	if err != nil {
		fmt.Println("errore", err)
		os.Exit(1)
	}
}

func main() {
	a := os.Args[1:]
	envknob.SetNoLogsNoSupport()
	s := &tsnet.Server{ControlURL: a[0], AuthKey: a[1], Dir: a[2], Hostname: "banco", Logf: func(string, ...any) {}}
	st, err := s.Up(context.Background())
	no(err)
	pipe := func(c net.Conn) {
		defer c.Close()
		f, err := net.Dial("tcp", a[4])
		if err != nil {
			return
		}
		defer f.Close()
		go func() { io.Copy(f, c); f.(*net.TCPConn).CloseWrite() }()
		io.Copy(c, f)
	}
	if len(a) > 5 {
		lc, err := s.LocalClient()
		no(err)
		_, err = lc.EditPrefs(context.Background(), &ipn.MaskedPrefs{Prefs: ipn.Prefs{AdvertiseRoutes: []netip.Prefix{netip.MustParsePrefix(a[5])}}, AdvertiseRoutesSet: true})
		no(err)
		s.RegisterFallbackTCPHandler(func(_, dst netip.AddrPort) (func(net.Conn), bool) { return pipe, fmt.Sprint(dst.Port()) == a[3] })
	}
	l, err := s.Listen("tcp", ":"+a[3])
	no(err)
	fmt.Println("pronto", st.TailscaleIPs[0])
	for {
		c, err := l.Accept()
		no(err)
		go pipe(c)
	}
}
