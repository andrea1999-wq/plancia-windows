// OpenVPN sul telefono, anche lui solo per Plancia. Il programma ufficiale (openvpn, processo a parte) cifra e decifra;
// invece che alla rete del telefono consegna i pacchetti a questo motore ("dev-node unix:"), che li gestisce qui dentro.
//
// openvpn avvia di nuovo questo stesso programma e gli lascia il canale dei pacchetti: quella copia (hand) lo passa al motore e aspetta.
//
// Durante l'accesso il motore può chiedere all'app, una riga per volta:
//
//	chiedi chiave            password della chiave privata
//	chiedi accesso upc TESTO utente, password e codice: solo le lettere presenti; TESTO in base64
//	chiedi codice - TESTO    seconda domanda del server
//
// La risposta è "ecco" seguito dai valori, ognuno come "=" e base64, oppure "annulla".
package main

import (
	"bufio"
	"encoding/base64"
	"errors"
	"fmt"
	"io"
	"net"
	"net/netip"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"runtime"
	"sort"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"

	"golang.zx2c4.com/wireguard/tun"
	"golang.zx2c4.com/wireguard/tun/netstack"
)

const patience = 45 * time.Second

func b64(s string) string { return base64.StdEncoding.EncodeToString([]byte(s)) }
func un64(s string) string {
	b, err := base64.StdEncoding.DecodeString(s)
	if err != nil {
		die("configurazione", err)
	}
	return string(b)
}

// ---------- la copia avviata da openvpn ----------

func hand() {
	fd, err := strconv.Atoi(os.Getenv("TUNTAP_SOCKET_FD"))
	if err != nil {
		os.Exit(1)
	}
	c, err := net.DialUnix("unix", nil, &net.UnixAddr{Name: os.Getenv("PLANCIA_TUN"), Net: "unix"})
	if err != nil {
		os.Exit(1)
	}
	t := strings.Builder{}
	for _, e := range os.Environ() {
		k, v, _ := strings.Cut(e, "=")
		if k == "TUNTAP_MTU" || k == "ifconfig_local" || k == "ifconfig_ipv6_local" || strings.HasPrefix(k, "foreign_option_") || strings.HasPrefix(k, "dns_") {
			t.WriteString(k + "=" + v + "\n")
		}
	}
	if _, _, err := c.WriteMsgUnix([]byte(t.String()+"\n"), syscall.UnixRights(fd), nil); err != nil {
		os.Exit(1)
	}
	syscall.Close(fd)
	// openvpn controlla che questo processo sia vivo: resta finché vive il motore o finché openvpn lo ferma.
	io.Copy(io.Discard, c)
}

// ---------- rete interna ----------

type ovpn struct {
	mu      sync.Mutex
	net     *netstack.Net
	dev     tun.Device
	pipe    *os.File
	key     string
	dns     bool
	domains []string
	on      bool
	ready   chan struct{}
	once    sync.Once
}

func (o *ovpn) linked() bool { o.mu.Lock(); defer o.mu.Unlock(); return o.on }
func (o *ovpn) dialer() (*netstack.Net, []string) {
	o.mu.Lock()
	defer o.mu.Unlock()
	return o.net, o.domains
}

// take riceve il canale dei pacchetti. Dopo una caduta, se gli indirizzi sono gli stessi, i collegamenti aperti continuano.
func (o *ovpn) take(c *net.UnixConn) {
	buf, oob := make([]byte, 65536), make([]byte, 64)
	c.SetReadDeadline(time.Now().Add(5 * time.Second))
	n, m, _, _, err := c.ReadMsgUnix(buf, oob)
	if err != nil {
		c.Close()
		return
	}
	msgs, err := syscall.ParseSocketControlMessage(oob[:m])
	if err != nil || len(msgs) != 1 {
		c.Close()
		return
	}
	fds, err := syscall.ParseUnixRights(&msgs[0])
	if err != nil || len(fds) != 1 {
		c.Close()
		return
	}
	syscall.SetNonblock(fds[0], true)
	pipe, mtu := os.NewFile(uintptr(fds[0]), "pacchetti"), 1500
	var ips, dns []netip.Addr
	var domains, names []string
	env := map[string]string{}
	for _, l := range strings.Split(string(buf[:n]), "\n") {
		if k, v, ok := strings.Cut(l, "="); ok {
			env[k] = v
			names = append(names, k)
		}
	}
	sort.Strings(names)
	add := func(l []netip.Addr, s string) []netip.Addr {
		a, err := netip.ParseAddr(strings.Split(s, "/")[0])
		if err != nil {
			return l
		}
		for _, x := range l {
			if x == a {
				return l
			}
		}
		return append(l, a)
	}
	for _, k := range names {
		v := env[k]
		w := strings.Fields(v)
		switch {
		case k == "TUNTAP_MTU":
			if x, err := strconv.Atoi(v); err == nil && x >= 576 && x <= 65535 {
				mtu = x
			}
		case k == "ifconfig_local", k == "ifconfig_ipv6_local":
			ips = add(ips, v)
		case strings.HasPrefix(k, "foreign_option_") && len(w) == 3 && w[0] == "dhcp-option":
			if w[1] == "DNS" || w[1] == "DNS6" {
				dns = add(dns, w[2])
			} else if w[1] == "DOMAIN" || w[1] == "DOMAIN-SEARCH" {
				domains = append(domains, w[2])
			}
		case strings.HasPrefix(k, "dns_server_") && strings.Contains(k, "_address_"):
			dns = add(dns, v)
		case strings.HasPrefix(k, "dns_search_domain_"):
			domains = append(domains, v)
		}
	}
	if len(ips) == 0 {
		pipe.Close()
		c.Close()
		return
	}
	key := fmt.Sprint(ips, dns, mtu)
	o.mu.Lock()
	if o.pipe != nil {
		o.pipe.Close()
	}
	o.pipe, o.domains = pipe, domains
	if o.key != key {
		if o.dev != nil {
			o.dev.Close()
		}
		dev, n, err := netstack.CreateNetTUN(ips, dns, mtu)
		if err != nil {
			die("rete", err)
		}
		o.dev, o.net, o.key, o.dns = dev, n, key, len(dns) > 0
		go o.out(dev, mtu)
	}
	dev := o.dev
	o.mu.Unlock()
	o.once.Do(func() { close(o.ready) })
	b := make([]byte, 65536)
	for {
		n, err := pipe.Read(b)
		if err != nil || n == 0 {
			break
		}
		dev.Write([][]byte{b[:n]}, 0)
	}
	c.Close()
}

func (o *ovpn) out(dev tun.Device, mtu int) {
	b, n := [][]byte{make([]byte, mtu+64)}, []int{0}
	for {
		if _, err := dev.Read(b, n, 0); err != nil {
			return
		}
		o.mu.Lock()
		p := o.pipe
		o.mu.Unlock()
		// Se la VPN è caduta il pacchetto si perde: TCP lo rimanda.
		p.Write(b[0][:n[0]])
	}
}

// ---------- openvpn ----------

// Direttive che non riguardano un telefono, che avviano programmi o che toccherebbero questo collegamento.
var skip = map[string]bool{}

func init() {
	for _, k := range strings.Fields(`up down up-restart route-up route-pre-down ipchange tls-verify auth-user-pass-verify client-connect client-disconnect learn-address dns-updown tls-crypt-v2-verify plugin script-security setenv setenv-safe
		management management-client management-hold management-query-passwords management-signal management-external-key management-external-cert management-up-down management-forget-disconnect daemon log log-append status writepid syslog verb mute cd chroot user group
		dev dev-type dev-node config iproute lladdr engine providers persist-tun persist-key remap-usr1 remote-random-hostname ip-win32 dhcp-renew dhcp-release register-dns block-outside-dns windows-driver route-method cryptoapicert route-delay disable-dco auth-retry auth-nocache`) {
		skip[k] = true
	}
}

func trim(conf string) (string, bool) {
	out, in, tap := strings.Builder{}, "", false
	for _, l := range strings.Split(conf, "\n") {
		t := strings.TrimSpace(l)
		if in != "" {
			if t == "</"+in+">" {
				in = ""
			}
		} else if strings.HasPrefix(t, "<") && strings.HasSuffix(t, ">") && t != "<connection>" && t != "</connection>" {
			in = t[1 : len(t)-1]
			// Un blocco vale come la direttiva con lo stesso nome.
			if skip[in] {
				die("configurazione", errors.New(in))
			}
		} else if w := strings.Fields(strings.ReplaceAll(t, `"`, "")); len(w) > 0 {
			k := strings.TrimPrefix(w[0], "--")
			if (k == "dev" || k == "dev-type") && len(w) > 1 && strings.HasPrefix(w[1], "tap") {
				tap = true
			}
			if skip[k] {
				continue
			}
		}
		out.WriteString(l + "\n")
	}
	return out.String(), tap
}

func quote(s string) string {
	if strings.ContainsAny(s, "\r\n") {
		die("accesso", nil)
	}
	return `"` + strings.NewReplacer(`\`, `\\`, `"`, `\"`).Replace(s) + `"`
}

func runOvpn(set map[string][]string, in *bufio.Reader) *ovpn {
	one := func(k string) string {
		if len(set[k]) == 1 {
			return set[k][0]
		}
		return ""
	}
	conf, tap := trim(un64(one("config")))
	if tap {
		die("tap", nil)
	}
	user, password := un64(one("user")), un64(one("password"))
	me, err := os.Executable()
	if err != nil {
		die("rete", err)
	}
	dir, err := os.MkdirTemp(one("dir"), "ovpn-")
	if err != nil {
		die("rete", err)
	}
	listen := func(n string) *net.UnixListener {
		l, err := net.ListenUnix("unix", &net.UnixAddr{Name: filepath.Join(dir, n), Net: "unix"})
		if err != nil {
			os.RemoveAll(dir)
			die("rete", err)
		}
		return l
	}
	mgmt, tuns := listen("g"), listen("t")
	o := &ovpn{ready: make(chan struct{})}
	go func() {
		for {
			c, err := tuns.AcceptUnix()
			if err != nil {
				return
			}
			go o.take(c)
		}
	}()

	p := exec.Command(one("program"), "--config", "stdin", "--dev", "tun", "--dev-node", "unix:"+me, "--script-security", "2", "--setenv", "PLANCIA_TUN", filepath.Join(dir, "t"), "--persist-tun", "--persist-key", "--route-noexec", "--dns-updown", "disable",
		"--auth-retry", "interact", "--management", filepath.Join(dir, "g"), "unix", "--management-client", "--management-query-passwords", "--management-hold", "--management-signal", "--verb", "3")
	p.Env, p.Stdin, p.Dir = []string{}, strings.NewReader(conf), dir
	// Se il motore muore di colpo, openvpn non deve restare acceso.
	p.SysProcAttr = &syscall.SysProcAttr{Pdeathsig: syscall.SIGKILL}
	said, _ := p.StdoutPipe()
	started, ended := make(chan error, 1), make(chan struct{})
	why := ""
	go func() {
		// Pdeathsig segue il thread che ha avviato il programma: deve vivere quanto lui.
		runtime.LockOSThread()
		err := p.Start()
		started <- err
		if err != nil {
			return
		}
		s := bufio.NewScanner(said)
		for s.Scan() {
			if _, x, ok := strings.Cut(s.Text(), "Options error: "); ok && why == "" {
				why = x
			}
		}
		p.Wait()
		close(ended)
	}()
	if err := <-started; err != nil {
		os.RemoveAll(dir)
		die("rete", err)
	}

	var k net.Conn
	var bye sync.Once
	// Fine ordinata: openvpn saluta il server, poi spariscono i file.
	finish := func(code int, lines ...any) {
		bye.Do(func() {
			if len(lines) > 0 {
				fmt.Println(lines...)
			}
			if k != nil {
				io.WriteString(k, "signal SIGTERM\n")
			}
			select {
			case <-ended:
			case <-time.After(1500 * time.Millisecond):
				p.Process.Kill()
			}
			os.RemoveAll(dir)
			os.Exit(code)
		})
		select {}
	}
	replies := make(chan string)
	got := make(chan net.Conn, 1)
	go func() {
		if c, err := mgmt.Accept(); err == nil {
			got <- c
		}
	}()
	select {
	case k = <-got:
	case <-ended:
		finish(1, "errore", "profilo", b64(why))
	case <-time.After(10 * time.Second):
		finish(1, "errore", "tempo")
	}
	sig := make(chan os.Signal, 1)
	signal.Notify(sig, syscall.SIGTERM, syscall.SIGINT)
	go func() { <-sig; finish(0) }()
	go func() {
		for {
			l, err := in.ReadString('\n')
			if err != nil {
				finish(0)
			}
			replies <- strings.TrimSpace(l)
		}
	}()

	say := func(l string) { io.WriteString(k, l+"\n") }
	up := false
	clock := time.AfterFunc(patience, func() { finish(1, "errore", "tempo") })
	// Mentre l'utente scrive non si conta il tempo.
	ask := func(q ...any) []string {
		if up {
			finish(1)
		}
		clock.Stop()
		fmt.Println(append([]any{"chiedi"}, q...)...)
		w := strings.Fields(<-replies)
		if len(w) == 0 || w[0] != "ecco" {
			finish(1, "errore", "annullato")
		}
		clock.Reset(patience)
		out := []string{}
		for _, x := range w[1:] {
			out = append(out, un64(strings.TrimPrefix(x, "=")))
		}
		return out
	}
	keypass, challenge := "", []string(nil)
	need := func(l string) {
		what, rest, ok := strings.Cut(strings.TrimPrefix(l, "Need '"), "' ")
		if !ok {
			return
		}
		w := quote(what)
		if !strings.HasPrefix(rest, "username/password") {
			if keypass == "" {
				if a := ask("chiave"); len(a) == 1 {
					keypass = a[0]
				}
			}
			say("password " + w + " " + quote(keypass))
			return
		}
		login := func(u, p string) { say("username " + w + " " + quote(u)); say("password " + w + " " + quote(p)) }
		if challenge != nil {
			a := ask("codice", "-", b64(challenge[2]))
			c := challenge
			challenge = nil
			if len(a) != 1 {
				finish(1, "errore", "annullato")
			}
			login(c[1], "CRV1::"+c[0]+"::"+a[0])
			return
		}
		f, text, static := "", "", false
		if user == "" {
			f += "u"
		}
		if password == "" {
			f += "p"
		}
		if _, sc, ok := strings.Cut(rest, " SC:"); ok {
			_, text, _ = strings.Cut(sc, ",")
			f, static = f+"c", true
		}
		code := ""
		if f != "" {
			a := ask("accesso", f, b64(text))
			if len(a) != len(f) {
				finish(1, "errore", "annullato")
			}
			for i, x := range f {
				switch x {
				case 'u':
					user = a[i]
				case 'p':
					password = a[i]
				case 'c':
					code = a[i]
				}
			}
		}
		if static {
			login(user, "SCRV1:"+b64(password)+":"+b64(code))
		} else {
			login(user, password)
		}
	}
	for _, c := range []string{"state on", "hold release"} {
		say(c)
	}
	connected := make(chan struct{})
	go func() {
		over, first := "altro", sync.Once{}
		s := bufio.NewScanner(k)
		s.Buffer(nil, 1<<20)
		for s.Scan() {
			l := strings.TrimSpace(s.Text())
			if strings.HasPrefix(l, ">HOLD:") {
				say("hold release")
			} else if m, ok := strings.CutPrefix(l, ">FATAL:"); ok {
				finish(1, "errore", "profilo", b64(m))
			} else if q, ok := strings.CutPrefix(l, ">PASSWORD:"); ok {
				if strings.HasPrefix(q, "Verification Failed") {
					if _, c, ok := strings.Cut(q, "CRV1:"); ok {
						// opzioni:stato:utente in base64:testo
						if w := strings.SplitN(c, ":", 4); len(w) == 4 {
							challenge = []string{w[1], un64(w[2]), strings.TrimRight(w[3], "']")}
							continue
						}
					}
					if strings.Contains(q, "Private Key") {
						finish(1, "errore", "chiave")
					}
					finish(1, "errore", "accesso")
				}
				need(q)
			} else if t, ok := strings.CutPrefix(l, ">STATE:"); ok {
				f := strings.Split(t, ",")
				if len(f) < 3 {
					continue
				}
				o.mu.Lock()
				o.on = f[1] == "CONNECTED"
				o.mu.Unlock()
				auth := strings.Contains(strings.ToLower(f[2]), "auth")
				if f[1] == "CONNECTED" {
					up = true
					clock.Stop()
					first.Do(func() { close(connected) })
				} else if auth && f[1] == "RECONNECTING" && challenge == nil {
					finish(1, "errore", "accesso")
				} else if auth && f[1] == "EXITING" {
					over = "accesso"
				}
			}
		}
		finish(1, "errore", over)
	}()
	<-connected
	select {
	case <-o.ready:
	case <-time.After(5 * time.Second):
		finish(1, "errore", "rete")
	}
	return o
}
