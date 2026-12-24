package httpapi

import (
	"bytes"
	"context"
	"errors"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/MrDeex1k/Yapper/server/internal/community"
	"github.com/MrDeex1k/Yapper/server/internal/identity"
	"github.com/coder/websocket"
	"github.com/jackc/pgx/v5/pgxpool"
)

func TestRequestLimitSeparatesKeysAndRefillsEvenly(t *testing.T) {
	var limit requestLimit
	now := time.Unix(100, 0)
	take := func(key string, after time.Duration) (bool, int) {
		return limit.take(key, 60, 3, now.Add(after))
	}
	for range 3 {
		if allowed, _ := take("first", 0); !allowed {
			t.Fatal("requests within the burst must pass")
		}
	}
	if allowed, retry := take("first", 0); allowed || retry != 1 {
		t.Fatalf("expected a one-second wait, allowed=%v retry=%d", allowed, retry)
	}
	if allowed, _ := take("second", 0); !allowed {
		t.Fatal("one participant's limit must not affect another key")
	}
	if allowed, _ := take("first", time.Second); !allowed {
		t.Fatal("one second must restore one request at 60 per minute")
	}
	if allowed, _ := take("first", time.Second); allowed {
		t.Fatal("one second must not restore the whole burst")
	}
	if allowed, _ := limit.take("first", 0, 3, now); !allowed {
		t.Fatal("zero must disable the limit")
	}
}

func TestRequestLimitWaitsForSlowRates(t *testing.T) {
	var limit requestLimit
	now := time.Unix(100, 0)
	if allowed, _ := limit.take("key", 2, 20, now); !allowed {
		t.Fatal("first request rejected")
	}
	if allowed, _ := limit.take("key", 2, 20, now); !allowed {
		t.Fatal("the burst must not be below the per-minute limit when the limit is small")
	}
	if allowed, retry := limit.take("key", 2, 20, now); allowed || retry != 30 {
		t.Fatalf("expected a 30-second wait, allowed=%v retry=%d", allowed, retry)
	}
}

func TestRequestLimitBoundsKeys(t *testing.T) {
	var limit requestLimit
	now := time.Unix(100, 0)
	for i := range maxRateKeys {
		if allowed, _ := limit.take(strconv.Itoa(i), 60, 1, now); !allowed {
			t.Fatal("key within the bound rejected")
		}
	}
	if allowed, retry := limit.take("extra", 60, 1, now); allowed || retry != 1 {
		t.Fatalf("key above the bound accepted, retry=%d", retry)
	}
	if allowed, _ := limit.take("extra", 60, 1, now.Add(time.Second)); !allowed {
		t.Fatal("refilled keys were not forgotten")
	}
	if len(limit.buckets) != 1 {
		t.Fatalf("kept %d keys", len(limit.buckets))
	}
}

func TestUnavailableResponseLogsCause(t *testing.T) {
	previous := slog.Default()
	t.Cleanup(func() { slog.SetDefault(previous) })
	var output bytes.Buffer
	slog.SetDefault(slog.New(slog.NewTextHandler(&output, nil)))
	pool, err := pgxpool.New(t.Context(), "postgres://yapper@127.0.0.1:1/yapper")
	if err != nil {
		t.Fatal(err)
	}
	pool.Close()
	api, err := NewCommunity(&community.Store{Pool: pool}, nil, nil, CommunityConfig{
		Origin: "http://127.0.0.1", SetupToken: strings.Repeat("x", 32), SetupExpires: time.Now(),
	})
	if err != nil {
		t.Fatal(err)
	}
	response := httptest.NewRecorder()
	api.ServeHTTP(response, httptest.NewRequest(http.MethodGet, "/api/v1/state", nil))
	if response.Code != http.StatusServiceUnavailable || strings.Contains(response.Body.String(), "closed pool") {
		t.Fatalf("unexpected response: %d %s", response.Code, response.Body)
	}
	for _, want := range []string{"closed pool", "duration=", "GET /api/v1/state", response.Header().Get("X-Request-ID")} {
		if !strings.Contains(output.String(), want) {
			t.Fatalf("log misses %q: %s", want, output.String())
		}
	}
	output.Reset()
	canceled, cancel := context.WithCancel(t.Context())
	cancel()
	api.ServeHTTP(httptest.NewRecorder(), httptest.NewRequest(http.MethodGet, "/api/v1/state", nil).WithContext(canceled))
	if output.Len() != 0 {
		t.Fatalf("a client disconnect was reported as a failure: %s", output.String())
	}
}

func TestStreamsOutliveAFailedAccessCheck(t *testing.T) {
	pool, err := pgxpool.New(t.Context(), "postgres://yapper@127.0.0.1:1/yapper")
	if err != nil {
		t.Fatal(err)
	}
	pool.Close()
	now := time.Now()
	access, deny := context.WithCancelCause(t.Context())
	defer deny(nil)
	s := &stream{deny: deny, confirmed: now}
	api := &CommunityAPI{store: &community.Store{Pool: pool}, streams: map[*stream]struct{}{s: {}}}
	if err := api.checkStreams(t.Context(), true); err == nil {
		t.Fatal("database outage was not reported")
	}
	if access.Err() != nil {
		t.Fatal("database outage was treated as a denial")
	}
	if !api.recentlyConfirmed(s, now.Add(accessGrace-time.Second)) || api.recentlyConfirmed(s, now.Add(accessGrace)) {
		t.Fatal("the stream must close once the grace period ends")
	}
}

func TestGuestAdmissionRateResponse(t *testing.T) {
	const origin = "http://127.0.0.1"
	api, err := NewCommunity(nil, nil, nil, CommunityConfig{
		Origin: origin, SetupToken: strings.Repeat("x", 32), SetupExpires: time.Now(),
		TrustIngress: true, GuestJoinsPerMinute: 1,
	})
	if err != nil {
		t.Fatal(err)
	}
	request := func(address string) *httptest.ResponseRecorder {
		response := httptest.NewRecorder()
		req := httptest.NewRequest(http.MethodPost, "/api/v1/guests", strings.NewReader("{}"))
		req.Header.Set("Origin", origin)
		req.Header.Set("X-Yapper-Client-IP", address)
		req.Header.Set("Content-Type", "application/json")
		api.ServeHTTP(response, req)
		return response
	}
	if got := request("192.0.2.1").Code; got != http.StatusBadRequest {
		t.Fatalf("invalid join after rate admission status=%d", got)
	}
	rejected := request("192.0.2.1")
	if rejected.Code != http.StatusTooManyRequests || rejected.Header().Get("Retry-After") == "" ||
		!strings.Contains(rejected.Body.String(), `"code":"try_later"`) || rejected.Header().Get("X-Request-ID") == "" {
		t.Fatalf("invalid rate response: status=%d body=%s", rejected.Code, rejected.Body)
	}
	if got := request("192.0.2.2").Code; got != http.StatusBadRequest {
		t.Fatalf("a different trusted address was unexpectedly limited, status=%d", got)
	}
}

func TestKeepAliveFindsSilentConnections(t *testing.T) {
	result := make(chan error, 1)
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		conn, err := websocket.Accept(w, r, nil)
		if err != nil {
			result <- err
			return
		}
		defer conn.CloseNow()
		result <- keepAlive(conn.CloseRead(t.Context()), conn, 10*time.Millisecond, 50*time.Millisecond)
	}))
	defer server.Close()
	// A client that never reads never answers a ping, like a vanished host.
	conn, _, err := websocket.Dial(t.Context(), "ws"+strings.TrimPrefix(server.URL, "http"), nil)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.CloseNow()
	select {
	case err := <-result:
		if !errors.Is(err, context.DeadlineExceeded) {
			t.Fatalf("expected an unanswered ping, got %v", err)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("a silent connection stayed open")
	}
}

func TestReadinessNamesUnavailableServices(t *testing.T) {
	pool, err := pgxpool.New(t.Context(), "postgres://yapper@127.0.0.1:1/yapper")
	if err != nil {
		t.Fatal(err)
	}
	pool.Close()
	authHTTP := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/readyz" {
			w.WriteHeader(http.StatusNotFound)
		}
	}))
	defer authHTTP.Close()
	auth, err := identity.NewAuthClient(authHTTP.URL, strings.Repeat("s", 32))
	if err != nil {
		t.Fatal(err)
	}
	api, err := NewCommunity(&community.Store{Pool: pool}, nil, auth, CommunityConfig{
		Origin: "http://127.0.0.1", SetupToken: strings.Repeat("x", 32), SetupExpires: time.Now(), TrustIngress: true,
	})
	if err != nil {
		t.Fatal(err)
	}
	for path, want := range map[string]struct {
		status int
		body   string
	}{
		"/internal/live":        {200, `{"live":true}`},
		"/internal/ready":       {503, `{"ready":false,"database":false,"auth":true,"media":false}`},
		"/internal/diagnostics": {503, `{"ready":false,"database":false,"auth":true,"media":false,"storage":false,"eventStreams":0`},
	} {
		response := httptest.NewRecorder()
		api.ServeHTTP(response, httptest.NewRequest(http.MethodGet, path, nil))
		if response.Code != want.status || !strings.HasPrefix(response.Body.String(), want.body) {
			t.Errorf("%s: %d %s", path, response.Code, response.Body)
		}
	}
}

func TestOnlyStreamsAndTransfersMayOutliveTheRequestTimeout(t *testing.T) {
	api := &CommunityAPI{mux: http.NewServeMux()}
	var limited bool
	probe := func(_ http.ResponseWriter, r *http.Request) {
		deadline, ok := r.Context().Deadline()
		limited = ok && time.Until(deadline) <= requestTimeout
	}
	api.mux.HandleFunc("GET /api/v1/me", probe)
	api.mux.HandleFunc("GET "+eventsPath, probe)
	api.mux.HandleFunc("GET "+contentPattern, probe)
	for path, want := range map[string]bool{"/api/v1/me": true, eventsPath: false, attachmentsPath + "/1/content": false} {
		api.serveRequest(httptest.NewRecorder(), httptest.NewRequest(http.MethodGet, path, nil))
		if limited != want {
			t.Errorf("%s limited=%v, want %v", path, limited, want)
		}
	}
}
