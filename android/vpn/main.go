// Motore VPN del telefono: vive dentro l'app, senza toccare la rete del resto del telefono. Qui c'è WireGuard, in ovpn.go OpenVPN.
//
// Da stdin arrivano righe "chiave=valore" (token, address, dns, mtu), una riga vuota, la configurazione
// WireGuard nel formato di wireguard-go e un'altra riga vuota. Le chiavi non passano mai da un file.
// Con "kind=openvpn" valgono invece config, user e password in base64, program (openvpn) e dir (cartella privata per i canali).
// Quando stdin si chiude, cioè quando l'app non c'è più, il motore si spegne.
//
// Su stdout esce "porta N" (più " dns" se i nomi si risolvono dentro la VPN) o "errore PERCHÉ". Lì, solo dal telefono stesso, ogni collegamento comincia con "token host porta\n";
// la risposta è "ok\n" oppure "no rete\n" / "no vpn\n" (la VPN non è collegata).
package main

import (
	"bufio"
	"context"
	"crypto/subtle"
	"fmt"
	"io"
	"net"
	"net/netip"
	"os"
	"strconv"
	"strings"
	"time"

	"golang.zx2c4.com/wireguard/conn"
	"golang.zx2c4.com/wireguard/device"
	"golang.zx2c4.com/wireguard/tun/netstack"
)

func die(why string, err error) {
	fmt.Println("errore", why)
	fmt.Fprintln(os.Stderr, why, err)
	os.Exit(1)
}

func addrs(l []string) (out []netip.Addr) {
	for _, x := range l {
		a, err := netip.ParseAddr(strings.Split(x, "/")[0])
		if err != nil {
			die("configurazione", err)
		}
		out = append(out, a)
	}
	return
}

func linked(d *device.Device) bool {
	t, _ := d.IpcGet()
	for _, l := range strings.Split(t, "\n") {
		if v, ok := strings.CutPrefix(l, "last_handshake_time_sec="); ok && v != "0" {
			return true
		}
	}
	return false
}

type engine interface {
	dialer() (*netstack.Net, []string)
	linked() bool
}
type wire struct {
	n *netstack.Net
	d *device.Device
}

func (w wire) dialer() (*netstack.Net, []string) { return w.n, nil }
func (w wire) linked() bool                      { return linked(w.d) }

func serve(c net.Conn, token string, e engine) {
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
	n, domains := e.dialer()
	var far net.Conn
	// Un nome corto si cerca prima nei domini annunciati dalla VPN.
	if !strings.ContainsAny(w[1], ".:") {
		for _, x := range domains {
			if far, err = n.DialContext(ctx, "tcp", net.JoinHostPort(w[1]+"."+x, w[2])); err == nil {
				break
			}
		}
	}
	if far == nil {
		far, err = n.DialContext(ctx, "tcp", net.JoinHostPort(w[1], w[2]))
	}
	if err != nil {
		if e.linked() {
			io.WriteString(c, "no rete\n")
		} else {
			io.WriteString(c, "no vpn\n")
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

func runWire(set map[string][]string, ipc string) engine {
	mtu := 1420
	if v := set["mtu"]; v != nil {
		mtu, _ = strconv.Atoi(v[0])
	}
	tun, n, err := netstack.CreateNetTUN(addrs(set["address"]), addrs(set["dns"]), mtu)
	if err != nil {
		die("configurazione", err)
	}
	d := device.NewDevice(tun, conn.NewDefaultBind(), device.NewLogger(device.LogLevelSilent, ""))
	if err := d.IpcSet(ipc); err != nil {
		die("configurazione", err)
	}
	if err := d.Up(); err != nil {
		die("rete", err)
	}
	return wire{n, d}
}

func main() {
	if os.Getenv("TUNTAP_SOCKET_FD") != "" {
		hand()
		return
	}
	in, set, ipc := bufio.NewReader(os.Stdin), map[string][]string{}, strings.Builder{}
	for part := 0; part < 2; {
		l, err := in.ReadString('\n')
		if err != nil {
			die("configurazione", err)
		}
		if l = strings.TrimSpace(l); l == "" {
			part++
			continue
		}
		if part == 1 {
			ipc.WriteString(l + "\n")
			continue
		}
		k, v, _ := strings.Cut(l, "=")
		set[k] = append(set[k], v)
	}
	if len(set["token"]) != 1 || len(set["token"][0]) < 32 {
		die("configurazione", nil)
	}
	var e engine
	dns := ""
	if k := set["kind"]; k != nil && k[0] == "openvpn" {
		o := runOvpn(set, in)
		if o.dns {
			dns = " dns"
		}
		e = o
	} else {
		e = runWire(set, ipc.String())
		go func() {
			io.Copy(io.Discard, in)
			os.Exit(0)
		}()
	}
	s, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		die("rete", err)
	}
	fmt.Printf("porta %d%s\n", s.Addr().(*net.TCPAddr).Port, dns)
	for {
		c, err := s.Accept()
		if err != nil {
			os.Exit(1)
		}
		go serve(c, set["token"][0], e)
	}
}
