package main

import (
	"context"
	"crypto/tls"
	"errors"
	"fmt"
	"log/slog"
	"net/http"
	"os"
	"os/signal"
	"strconv"
	"sync"
	"syscall"
	"time"

	"github.com/MrDeex1k/Yapper/server/internal/community"
	"github.com/MrDeex1k/Yapper/server/internal/httpapi"
	"github.com/MrDeex1k/Yapper/server/internal/identity"
	"github.com/MrDeex1k/Yapper/server/internal/media"
	"github.com/MrDeex1k/Yapper/server/internal/objects"
	"github.com/jackc/pgx/v5/pgxpool"
)

func main() {
	if err := run(); err != nil {
		slog.Error("server stopped", "error", err)
		os.Exit(1)
	}
}

func run() error {
	if len(os.Args) > 1 && os.Args[1] == "healthcheck" {
		return healthcheck(os.Args[2:])
	}
	verifier, err := identity.NewVerifier(os.Getenv("AUTH_ISSUER"), "yapper-api", os.Getenv("AUTH_JWKS_URL"))
	if err != nil {
		return err
	}
	address := os.Getenv("HTTP_ADDR")
	if address == "" {
		address = "127.0.0.1:8080"
	}
	auth, err := identity.NewAuthClient(os.Getenv("AUTH_INTERNAL_URL"), os.Getenv("AUTH_INTERNAL_SECRET"))
	if err != nil {
		return err
	}
	databaseURL := os.Getenv("DATABASE_URL")
	if databaseURL == "" {
		return errors.New("DATABASE_URL is required")
	}
	startup, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	config, err := pgxpool.ParseConfig(databaseURL)
	if err != nil {
		return errors.New("invalid database configuration")
	}
	if password, ok := os.LookupEnv("DATABASE_PASSWORD"); ok {
		config.ConnConfig.Password = password
	}
	community.ConfigurePool(config)
	pool, err := pgxpool.NewWithConfig(startup, config)
	if err != nil {
		return errors.New("invalid database configuration")
	}
	defer pool.Close()
	if err = pool.Ping(startup); err != nil {
		return errors.New("database unavailable")
	}
	store := &community.Store{Pool: pool}
	if len(os.Args) == 2 && os.Args[1] == "migrate" {
		// Rebuilding an index of a large history takes longer than a normal start.
		update, cancel := context.WithTimeout(context.Background(), 30*time.Minute)
		defer cancel()
		return store.Migrate(update)
	}
	files, err := fileStore()
	if err != nil {
		return err
	}
	if files != nil {
		defer files.Close()
	}
	if len(os.Args) > 1 && os.Args[1] == "attachments" {
		ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGINT, syscall.SIGTERM)
		defer stop()
		return attachmentArchive(ctx, os.Args[2:], os.Stdin, os.Stdout, store, files)
	}
	expires, err := time.Parse(time.RFC3339, os.Getenv("SETUP_TOKEN_EXPIRES_AT"))
	if err != nil {
		return errors.New("invalid setup token expiry")
	}
	mediaService, err := media.New(store, auth, os.Getenv("LIVEKIT_INTERNAL_URL"), os.Getenv("LIVEKIT_API_KEY"), os.Getenv("LIVEKIT_API_SECRET"), os.Getenv("AUTH_ISSUER"))
	if err != nil {
		return err
	}
	defer mediaService.Close()
	guestRate, err := requestRate("YAPPER_GUEST_JOINS_PER_MINUTE", 180)
	if err != nil {
		return err
	}
	messageRate, err := requestRate("YAPPER_MESSAGES_PER_MINUTE", 120)
	if err != nil {
		return err
	}
	api, err := httpapi.NewCommunity(store, verifier, auth, httpapi.CommunityConfig{
		Media: mediaService, Files: files, Origin: os.Getenv("AUTH_ISSUER"),
		SetupToken: os.Getenv("SETUP_TOKEN"), SetupExpires: expires,
		TrustIngress:        os.Getenv("YAPPER_TRUST_INGRESS_IP") == "true",
		GuestJoinsPerMinute: guestRate, MessagesPerMinute: messageRate,
	})
	if err != nil {
		return err
	}
	defer api.Close()
	server := &http.Server{Addr: address, Handler: api, ReadHeaderTimeout: 5 * time.Second, ReadTimeout: 15 * time.Second, WriteTimeout: 15 * time.Second, IdleTimeout: 60 * time.Second, MaxHeaderBytes: 16 << 10}
	certFile, keyFile := os.Getenv("HTTP_TLS_CERT_FILE"), os.Getenv("HTTP_TLS_KEY_FILE")
	serve := server.ListenAndServe
	if certFile != "" || keyFile != "" {
		tlsConfig, err := loadHTTPServerTLS(certFile, keyFile)
		if err != nil {
			return err
		}
		server.TLSConfig = tlsConfig
		serve = func() error { return server.ListenAndServeTLS("", "") }
	}
	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGINT, syscall.SIGTERM)
	defer stop()
	var workers sync.WaitGroup
	workers.Go(func() { mediaService.Reconcile(ctx) })
	workers.Go(func() { api.RunMessageCleanup(ctx) })
	workers.Go(func() { api.RunEventAccess(ctx) })
	defer func() { stop(); workers.Wait() }()
	done := make(chan error, 1)
	go func() { done <- serve() }()
	slog.Info("server listening", "address", address)
	select {
	case err := <-done:
		if errors.Is(err, http.ErrServerClosed) {
			return nil
		}
		return err
	case <-ctx.Done():
		api.Close()
		shutdown, cancel := context.WithTimeout(context.Background(), 10*time.Second)
		defer cancel()
		if err := server.Shutdown(shutdown); err != nil {
			_ = server.Close()
			return err
		}
		err := <-done
		if errors.Is(err, http.ErrServerClosed) {
			return nil
		}
		return err
	}
}

// fileStore returns nil without an endpoint, which turns attachments off.
func fileStore() (*objects.Store, error) {
	endpoint := os.Getenv("S3_ENDPOINT")
	if endpoint == "" {
		return nil, nil
	}
	return objects.New(objects.Config{
		Endpoint: endpoint, Region: os.Getenv("S3_REGION"), Bucket: os.Getenv("S3_BUCKET"),
		AccessKey: os.Getenv("S3_ACCESS_KEY"), SecretKey: os.Getenv("S3_SECRET_KEY"),
	})
}

// healthcheck lets the scratch image check itself. It asks only whether the
// process serves HTTP: a dependency outage must not mark this container unhealthy.
func healthcheck(args []string) error {
	target := "http://127.0.0.1:8080"
	if len(args) != 0 {
		target = args[0]
	}
	client := &http.Client{Timeout: 2 * time.Second}
	response, err := client.Get(target + "/internal/live")
	if err != nil {
		return err
	}
	defer response.Body.Close()
	if response.StatusCode != http.StatusOK {
		return fmt.Errorf("health check answered %d", response.StatusCode)
	}
	return nil
}

func loadHTTPServerTLS(certFile, keyFile string) (*tls.Config, error) {
	if certFile == "" || keyFile == "" {
		return nil, errors.New("HTTP_TLS_CERT_FILE and HTTP_TLS_KEY_FILE must both be set")
	}
	cert, err := tls.LoadX509KeyPair(certFile, keyFile)
	if err != nil {
		return nil, fmt.Errorf("load HTTP TLS keypair: %w", err)
	}
	return &tls.Config{
		MinVersion:       tls.VersionTLS13,
		CurvePreferences: []tls.CurveID{tls.X25519MLKEM768},
		Certificates:     []tls.Certificate{cert},
	}, nil
}

func requestRate(name string, fallback int) (int, error) {
	raw, found := os.LookupEnv(name)
	if !found {
		return fallback, nil
	}
	value, err := strconv.Atoi(raw)
	if err != nil || value < 0 || value > 100000 {
		return 0, errors.New(name + " must be an integer from 0 to 100000")
	}
	return value, nil
}
