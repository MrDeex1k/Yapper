package main

import (
	"crypto/ed25519"
	"crypto/rand"
	"crypto/tls"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/pem"
	"errors"
	"io/fs"
	"math/big"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func writeSelfSignedKeyPair(t *testing.T, dir, prefix string) (string, string) {
	t.Helper()
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatalf("generate key: %v", err)
	}
	tmpl := &x509.Certificate{
		SerialNumber: big.NewInt(1),
		Subject:      pkix.Name{CommonName: "server"},
		NotBefore:    time.Now().Add(-time.Hour),
		NotAfter:     time.Now().Add(time.Hour),
		DNSNames:     []string{"server"},
	}
	der, err := x509.CreateCertificate(rand.Reader, tmpl, tmpl, pub, priv)
	if err != nil {
		t.Fatalf("create cert: %v", err)
	}
	keyDER, err := x509.MarshalPKCS8PrivateKey(priv)
	if err != nil {
		t.Fatalf("marshal key: %v", err)
	}
	certPath := filepath.Join(dir, prefix+".crt")
	keyPath := filepath.Join(dir, prefix+".key")
	if err := os.WriteFile(certPath, pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der}), 0o600); err != nil {
		t.Fatalf("write cert: %v", err)
	}
	if err := os.WriteFile(keyPath, pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: keyDER}), 0o600); err != nil {
		t.Fatalf("write key: %v", err)
	}
	return certPath, keyPath
}

func TestLoadHTTPServerTLS(t *testing.T) {
	dir := t.TempDir()
	certA, keyA := writeSelfSignedKeyPair(t, dir, "a")
	_, keyB := writeSelfSignedKeyPair(t, dir, "b")

	t.Run("requires both paths", func(t *testing.T) {
		if _, err := loadHTTPServerTLS(certA, ""); err == nil {
			t.Fatal("expected error when key path is empty")
		}
		if _, err := loadHTTPServerTLS("", keyA); err == nil {
			t.Fatal("expected error when cert path is empty")
		}
	})

	t.Run("preserves missing file error", func(t *testing.T) {
		_, err := loadHTTPServerTLS(filepath.Join(dir, "missing.crt"), keyA)
		if !errors.Is(err, fs.ErrNotExist) {
			t.Fatalf("expected fs.ErrNotExist, got %v", err)
		}
	})

	t.Run("preserves key mismatch cause", func(t *testing.T) {
		_, err := loadHTTPServerTLS(certA, keyB)
		if err == nil || !strings.Contains(err.Error(), "does not match") {
			t.Fatalf("expected key mismatch cause, got %v", err)
		}
	})

	t.Run("configures hybrid TLS 1.3", func(t *testing.T) {
		cfg, err := loadHTTPServerTLS(certA, keyA)
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if cfg.MinVersion != tls.VersionTLS13 {
			t.Fatalf("expected TLS 1.3 min version, got %x", cfg.MinVersion)
		}
		if len(cfg.CurvePreferences) != 1 || cfg.CurvePreferences[0] != tls.X25519MLKEM768 {
			t.Fatalf("expected X25519MLKEM768 curve preference, got %v", cfg.CurvePreferences)
		}
		if len(cfg.Certificates) != 1 {
			t.Fatalf("expected one loaded certificate, got %d", len(cfg.Certificates))
		}
	})
}
