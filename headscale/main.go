// Plancia's Headscale engine: it connects only Plancia to the network, without touching that of the PC or the phone and
// without administrator rights.
// It uses Tailscale's open source library (tsnet), the same for Windows, Linux and Android.
//
// From stdin come "key=value" lines and an empty line: token, server, name (the device's name), dir (private folder),
// secret (32 bytes in hexadecimal: encrypts the device's identity on disk), authkey (optional), and on the phone dns
// and address. Later, on the phone, the same dns and address lines followed by an empty one say that the network has
// changed (Wi-Fi, 5G). When stdin closes, that is when Plancia is gone, the engine turns off.
//
// On stdout come "accesso URL" (the device has to be approved: the page to open), "porta N" (the port) when it is
// connected, "errore WHY [text in base64]". On that port, only from this PC, each connection starts with "token host
// port\n"; the answer is "ok\n", "no rotta\n" (outside the network), "no rete\n" (no network) or "no vpn\n".
package main

import (
	"bufio"
	"context"
	"crypto/subtle"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"net"
	"net/netip"
	"net/url"
	"os"
	"strings"
	"sync/atomic"
	"time"

	"tailscale.com/client/local"
	"tailscale.com/envknob"
	"tailscale.com/ipn"
	"tailscale.com/ipn/ipnstate"
	"tailscale.com/net/dnscache"
	"tailscale.com/net/netmon"
	"tailscale.com/tsnet"
)

func die(why string, err error) {
	t := ""
	if err != nil {
		t = " " + base64.StdEncoding.EncodeToString([]byte(err.Error()))
	}
	fmt.Println("errore " + why + t)
	os.Exit(1)
}

// loopback: without encryption only on this very computer (the tests).
func loopback(h string) bool { return h == "localhost" || h == "127.0.0.1" || h == "::1" }

func main() {
	in, set := bufio.NewReader(os.Stdin), map[string][]string{}
	for {
		l, err := in.ReadString('\n')
		l = strings.TrimRight(l, "\r\n")
		if l == "" {
			if err != nil {
				os.Exit(1)
			}
			break
		}
		if k, v, ok := strings.Cut(l, "="); ok {
			set[k] = append(set[k], v)
		}
	}
	one := func(k string) string {
		if v := set[k]; v != nil {
			return v[0]
		}
		return ""
	}
	secret, err := hex.DecodeString(one("secret"))
	u, bad := url.Parse(one("server"))
	if err != nil || len(secret) != 32 || len(one("token")) < 32 || one("dir") == "" || bad != nil || u.Host == "" || u.Scheme != "https" && (u.Scheme != "http" || !loopback(u.Hostname())) {
		die("configurazione", nil)
	}
	// No technical logs sent to Tailscale.
	envknob.SetNoLogsNoSupport()
	if err := os.MkdirAll(one("dir"), 0o700); err != nil {
		die("cartella", err)
	}
	st, err := openStore(one("dir")+"/device", secret)
	if err != nil {
		die("cartella", err)
	}
	mobile := len(set["address"]) > 0
	phone(set["address"], set["dns"])
	var mon atomic.Pointer[netmon.Monitor]
	go listen(in, mobile, &mon)

	s := &tsnet.Server{Dir: one("dir"), Store: st, Hostname: one("name"), ControlURL: strings.TrimRight(u.String(), "/"), AuthKey: one("authkey"),
		Logf: func(string, ...any) {}, UserLogf: func(string, ...any) {}}
	if err := s.Start(); err != nil {
		die("avvio", err)
	}
	mon.Store(s.Sys().NetMon.Get())
	lc, err := s.LocalClient()
	if err != nil {
		die("avvio", err)
	}
	ctx := context.Background()
	// The home or office networks announced by the other devices.
	if _, err := lc.EditPrefs(ctx, &ipn.MaskedPrefs{Prefs: ipn.Prefs{RouteAll: true}, RouteAllSet: true}); err != nil {
		die("avvio", err)
	}
	var up atomic.Bool
	ready := make(chan struct{})
	go follow(ctx, lc, &up, ready)
	<-ready

	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		die("porta", err)
	}
	fmt.Println("porta", ln.Addr().(*net.TCPAddr).Port)
	for {
		c, err := ln.Accept()
		if err != nil {
			die("porta", err)
		}
		go serve(c, one("token"), s, lc, &up)
	}
}

// follow follows the state: it says when the device has to be approved, when it is connected and whether the access is
// taken away.
func follow(ctx context.Context, lc *local.Client, up *atomic.Bool, ready chan struct{}) {
	w, err := lc.WatchIPNBus(ctx, ipn.NotifyInitialState|ipn.NotifyInitialPrefs)
	if err != nil {
		die("avvio", err)
	}
	said, was := "", false
	for {
		n, err := w.Next()
		if err != nil {
			die("chiusa", err)
		}
		if n.ErrMessage != nil {
			die("rifiutato", errors.New(*n.ErrMessage))
		}
		if v := n.BrowseToURL; v != nil && *v != "" && *v != said {
			if was {
				die("scaduto", nil)
			}
			said = *v
			fmt.Println("accesso", said)
		}
		if n.State == nil {
			continue
		}
		up.Store(*n.State == ipn.Running)
		switch {
		case *n.State == ipn.Running && !was:
			was = true
			close(ready)
		case *n.State == ipn.NeedsLogin && was:
			die("scaduto", nil)
		case *n.State == ipn.NeedsMachineAuth:
			fmt.Println("attesa")
		}
	}
}

var errRoute = errors.New("fuori dalla rete")

// inside: the address belongs to a device or to an announced network. An internet exit (/0) doesn't count.
func inside(st *ipnstate.Status, a netip.Addr) bool {
	for _, p := range st.Peer {
		if p.AllowedIPs == nil {
			continue
		}
		for _, r := range p.AllowedIPs.All() {
			if r.Bits() > 0 && r.Contains(a) {
				return true
			}
		}
	}
	return false
}

// find finds the address: first among the devices' names, then with the normal DNS. What doesn't belong to the network
// is refused, instead of going out from the PC.
func find(ctx context.Context, st *ipnstate.Status, host string) (netip.Addr, error) {
	if a, err := netip.ParseAddr(host); err == nil {
		if a = a.Unmap(); inside(st, a) {
			return a, nil
		}
		return a, errRoute
	}
	h := strings.ToLower(strings.TrimSuffix(host, "."))
	for _, p := range st.Peer {
		full := strings.ToLower(strings.TrimSuffix(p.DNSName, "."))
		short, _, _ := strings.Cut(full, ".")
		if (h == full || h == short) && h != "" && len(p.TailscaleIPs) > 0 {
			return p.TailscaleIPs[0], nil
		}
	}
	l, err := net.DefaultResolver.LookupNetIP(ctx, "ip", h)
	if err != nil {
		return netip.Addr{}, errRoute
	}
	for _, a := range l {
		if a = a.Unmap(); inside(st, a) {
			return a, nil
		}
	}
	return netip.Addr{}, errRoute
}

func serve(c net.Conn, token string, s *tsnet.Server, lc *local.Client, up *atomic.Bool) {
	defer c.Close()
	r := bufio.NewReaderSize(c, 1024)
	c.SetReadDeadline(time.Now().Add(5 * time.Second))
	l, err := r.ReadSlice('\n')
	w := strings.Fields(string(l))
	if err != nil || len(w) != 3 || subtle.ConstantTimeCompare([]byte(w[0]), []byte(token)) != 1 {
		return
	}
	c.SetReadDeadline(time.Time{})
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	far, err := dial(ctx, s, lc, w[1], w[2])
	if err != nil {
		switch {
		case !up.Load():
			io.WriteString(c, "no vpn\n")
		case errors.Is(err, errRoute):
			io.WriteString(c, "no rotta\n")
		default:
			io.WriteString(c, "no rete\n")
		}
		return
	}
	defer far.Close()
	if _, err := io.WriteString(c, "ok\n"); err != nil {
		return
	}
	go func() {
		io.Copy(far, r)
		if t, ok := far.(interface{ CloseWrite() error }); ok {
			t.CloseWrite()
		}
	}()
	io.Copy(c, far)
}

func dial(ctx context.Context, s *tsnet.Server, lc *local.Client, host, port string) (net.Conn, error) {
	var a netip.Addr
	// Just after connecting, the list of devices may arrive a moment later.
	for i := 0; ; i++ {
		st, err := lc.Status(ctx)
		if err != nil {
			return nil, err
		}
		if a, err = find(ctx, st, host); err == nil {
			break
		}
		if i == 4 {
			return nil, err
		}
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-time.After(400 * time.Millisecond):
		}
	}
	return s.Dial(ctx, "tcp", net.JoinHostPort(a.String(), port))
}

// listen waits for the phone's network changes; when Plancia is gone, it turns everything off.
func listen(in *bufio.Reader, mobile bool, mon *atomic.Pointer[netmon.Monitor]) {
	var addrs, dns []string
	for {
		l, err := in.ReadString('\n')
		if err != nil {
			os.Exit(0)
		}
		k, v, _ := strings.Cut(strings.TrimRight(l, "\r\n"), "=")
		switch k {
		case "address":
			addrs = append(addrs, v)
		case "dns":
			dns = append(dns, v)
		case "":
			if mobile && len(addrs) > 0 {
				phone(addrs, dns)
				if m := mon.Load(); m != nil {
					m.InjectEvent()
				}
			}
			addrs, dns = nil, nil
		}
	}
}

// names are the DNS servers of the current network.
var names atomic.Pointer[[]string]

// phone: on Android a program can read neither the network cards nor the DNS servers. The app gives them to it.
func phone(addrs, dns []string) {
	if len(dns) > 0 && names.Swap(&dns) == nil {
		var n atomic.Uint32
		r := &net.Resolver{PreferGo: true, Dial: func(ctx context.Context, network, _ string) (net.Conn, error) {
			dns := *names.Load()
			return (&net.Dialer{Timeout: 5 * time.Second}).DialContext(ctx, network, net.JoinHostPort(dns[int(n.Add(1)-1)%len(dns)], "53"))
		}}
		net.DefaultResolver = r
		dnscache.Get().Forward = r
	}
	if len(addrs) > 0 {
		interfaces(addrs)
	}
}
