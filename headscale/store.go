package main

import (
	"crypto/aes"
	"crypto/cipher"
	"crypto/rand"
	"encoding/json"
	"errors"
	"io/fs"
	"os"
	"sync"

	"tailscale.com/ipn"
)

// store keeps the device's identity in an encrypted file (AES-256-GCM). The key is in Plancia's vault: the file alone
// is of no use to anyone.
type store struct {
	m    sync.Mutex
	path string
	aead cipher.AEAD
	data map[ipn.StateKey][]byte
}

func openStore(path string, secret []byte) (*store, error) {
	b, err := aes.NewCipher(secret)
	if err != nil {
		return nil, err
	}
	g, err := cipher.NewGCM(b)
	if err != nil {
		return nil, err
	}
	s := &store{path: path, aead: g, data: map[ipn.StateKey][]byte{}}
	raw, err := os.ReadFile(path)
	if errors.Is(err, fs.ErrNotExist) {
		return s, nil
	}
	if err != nil {
		return nil, err
	}
	// A damaged file, or one from another vault, can't be read: it starts again as a new device.
	if n := g.NonceSize(); len(raw) > n {
		if t, err := g.Open(nil, raw[:n], raw[n:], nil); err == nil {
			if json.Unmarshal(t, &s.data) != nil || s.data == nil {
				s.data = map[ipn.StateKey][]byte{}
			}
		}
	}
	return s, nil
}

func (s *store) ReadState(id ipn.StateKey) ([]byte, error) {
	s.m.Lock()
	defer s.m.Unlock()
	if v, ok := s.data[id]; ok {
		return append([]byte(nil), v...), nil
	}
	return nil, ipn.ErrStateNotExist
}

func (s *store) WriteState(id ipn.StateKey, v []byte) error {
	s.m.Lock()
	defer s.m.Unlock()
	if v == nil {
		delete(s.data, id)
	} else {
		s.data[id] = append([]byte(nil), v...)
	}
	t, err := json.Marshal(s.data)
	if err != nil {
		return err
	}
	n := make([]byte, s.aead.NonceSize())
	if _, err := rand.Read(n); err != nil {
		return err
	}
	if err := os.WriteFile(s.path+".new", s.aead.Seal(n, n, t, nil), 0o600); err != nil {
		return err
	}
	return os.Rename(s.path+".new", s.path)
}
