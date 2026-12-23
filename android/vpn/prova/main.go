// Solo per le prove: la rete dietro a un server OpenVPN, senza permessi di amministratore.
// La avvia openvpn con "dev-node unix:". 10.9.0.1 porta 2222 = PROVA_PORTA di questo PC; il DNS conosce solo srv.lan.test.
package main

import (
	"io"
	"net"
	"net/netip"
	"os"
	"strconv"
	"strings"

	"golang.org/x/net/dns/dnsmessage"
	"golang.zx2c4.com/wireguard/tun/netstack"
)

func main() {
	fd, _ := strconv.Atoi(os.Getenv("TUNTAP_SOCKET_FD"))
	pipe, me := os.NewFile(uintptr(fd), "pacchetti"), netip.MustParseAddr("10.9.0.1")
	dev, n, err := netstack.CreateNetTUN([]netip.Addr{me}, nil, 1500)
	if err != nil {
		panic(err)
	}
	go func() {
		b, s := [][]byte{make([]byte, 2000)}, []int{0}
		for {
			if _, err := dev.Read(b, s, 0); err != nil {
				return
			}
			pipe.Write(b[0][:s[0]])
		}
	}()
	go names(n)
	l, err := n.ListenTCP(&net.TCPAddr{Port: 2222})
	if err != nil {
		panic(err)
	}
	go func() {
		for {
			c, err := l.Accept()
			if err != nil {
				return
			}
			go func() {
				defer c.Close()
				d, err := net.Dial("tcp", "127.0.0.1:"+os.Getenv("PROVA_PORTA"))
				if err != nil {
					return
				}
				defer d.Close()
				go io.Copy(d, c)
				io.Copy(c, d)
			}()
		}
	}()
	b := make([]byte, 65536)
	for {
		k, err := pipe.Read(b)
		if err != nil || k == 0 {
			return
		}
		dev.Write([][]byte{b[:k]}, 0)
	}
}

func names(n *netstack.Net) {
	u, err := n.ListenUDP(&net.UDPAddr{Port: 53})
	if err != nil {
		panic(err)
	}
	b := make([]byte, 1500)
	for {
		k, from, err := u.ReadFrom(b)
		if err != nil {
			return
		}
		var m dnsmessage.Message
		if m.Unpack(b[:k]) != nil || len(m.Questions) != 1 {
			continue
		}
		q := m.Questions[0]
		m.Response, m.Additionals = true, nil
		if strings.EqualFold(q.Name.String(), "srv.lan.test.") {
			if q.Type == dnsmessage.TypeA {
				m.Answers = []dnsmessage.Resource{{Header: dnsmessage.ResourceHeader{Name: q.Name, Type: q.Type, Class: q.Class, TTL: 9}, Body: &dnsmessage.AResource{A: [4]byte{10, 9, 0, 1}}}}
			}
		} else {
			m.RCode = dnsmessage.RCodeNameError
		}
		if r, err := m.Pack(); err == nil {
			u.WriteTo(r, from)
		}
	}
}
