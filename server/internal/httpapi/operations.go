package httpapi

import (
	"context"
	"log/slog"
	"maps"
	"math"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

const (
	maxRateKeys = 16384
	// messageBurst lets a participant paste several messages before the steady rate applies.
	messageBurst = 20
	// People click reactions faster than they write, so messages do not share this limit.
	reactionsPerMinute     = 60
	reactionBurst          = 20
	votesPerMinute         = 60
	voteBurst              = 20
	searchesPerMinute      = 60
	searchBurst            = 20
	searchesPerParticipant = 2
	searchTimeout          = 5 * time.Second
)

type rateBucket struct {
	tokens  float64
	updated time.Time
}

type requestLimit struct {
	mu      sync.Mutex
	buckets map[string]rateBucket
	swept   time.Time
}

// take allows a burst per key and refills it evenly, so a key that used its
// allowance waits for the next request instead of the rest of a fixed window.
func (l *requestLimit) take(key string, perMinute, burst int, now time.Time) (allowed bool, retry int) {
	if perMinute == 0 {
		return true, 0
	}
	perSecond, capacity := float64(perMinute)/60, float64(min(perMinute, burst))
	refilled := func(b rateBucket) float64 {
		return min(capacity, b.tokens+max(0, now.Sub(b.updated).Seconds())*perSecond)
	}
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.buckets == nil {
		l.buckets = make(map[string]rateBucket)
	}
	bucket, found := l.buckets[key]
	if !found {
		if len(l.buckets) >= maxRateKeys && now.Sub(l.swept) >= time.Second {
			l.swept = now
			// A full bucket carries no information, so forgetting it changes nothing.
			maps.DeleteFunc(l.buckets, func(_ string, b rateBucket) bool { return refilled(b) >= capacity })
		}
		if len(l.buckets) >= maxRateKeys {
			return false, 1
		}
		bucket = rateBucket{tokens: capacity, updated: now}
	}
	tokens := refilled(bucket)
	if allowed = tokens >= 1; allowed {
		tokens--
	} else {
		retry = max(1, int(math.Ceil((1-tokens)/perSecond)))
	}
	l.buckets[key] = rateBucket{tokens: tokens, updated: now}
	return allowed, retry
}

func allowRequest(w http.ResponseWriter, limit *requestLimit, key string, perMinute, burst int) bool {
	allowed, retry := limit.take(key, perMinute, burst, time.Now())
	if !allowed {
		w.Header().Set("Retry-After", strconv.Itoa(retry))
		fail(w, http.StatusTooManyRequests, "try_later")
	}
	return allowed
}

// requestTimeout ends database and AUTH work early enough to answer before the
// server's write timeout.
const requestTimeout = 12 * time.Second

// traffic counts public API requests since the server started.
type traffic struct {
	started                                 time.Time
	requests, rejected, limited, failed, ms atomic.Int64
}

func (t *traffic) record(status int, took time.Duration) {
	t.requests.Add(1)
	t.ms.Add(took.Milliseconds())
	switch {
	case status >= 500:
		t.failed.Add(1)
	case status == http.StatusTooManyRequests:
		t.limited.Add(1)
	case status >= 400:
		t.rejected.Add(1)
	}
}

type loggedResponse struct {
	http.ResponseWriter
	status int
	cause  error
}

func (w *loggedResponse) WriteHeader(status int) {
	w.status = status
	w.ResponseWriter.WriteHeader(status)
}

// Unwrap keeps WebSocket upgrades and http.ResponseController working.
func (w *loggedResponse) Unwrap() http.ResponseWriter { return w.ResponseWriter }

func (a *CommunityAPI) serveRequest(w http.ResponseWriter, r *http.Request) {
	id := randomToken()
	w.Header().Set("X-Request-ID", id)
	// Keep media proxying on the original ResponseWriter.
	if !strings.HasPrefix(r.URL.Path, "/api/v1/") {
		a.mux.ServeHTTP(w, r)
		return
	}
	started := time.Now()
	client := r.Context()
	// An event stream stays open and a file takes as long as the client's connection
	// needs, so both bound only their own admission checks.
	transfer := isTransfer(r)
	if r.URL.Path != eventsPath && !transfer {
		bounded, cancel := context.WithTimeout(client, requestTimeout)
		defer cancel()
		r = r.WithContext(bounded)
	}
	logged := &loggedResponse{ResponseWriter: w}
	a.mux.ServeHTTP(logged, r)
	// Their duration depends on the client, which says nothing about the server.
	switch {
	case transfer:
		a.traffic.record(logged.status, 0)
	case r.URL.Path != eventsPath:
		a.traffic.record(logged.status, time.Since(started))
	}
	switch {
	case logged.status == http.StatusServiceUnavailable:
		// A client that went away also cancels its database and AUTH calls.
		if client.Err() == nil {
			slog.Error("request failed", "request_id", id, "route", r.Pattern, "status", logged.status,
				"duration", time.Since(started), "error", logged.cause)
		}
	case logged.status >= 400 && r.Method != http.MethodGet:
		slog.Warn("request rejected", "request_id", id, "route", r.Pattern, "status", logged.status)
	}
}

type readiness struct {
	Ready    bool `json:"ready"`
	Database bool `json:"database"`
	Auth     bool `json:"auth"`
	Media    bool `json:"media"`
}

// readiness checks every service that a user action depends on.
func (a *CommunityAPI) readiness(ctx context.Context) readiness {
	ctx, cancel := context.WithTimeout(ctx, 2*time.Second)
	defer cancel()
	var result readiness
	var checks sync.WaitGroup
	checks.Go(func() { result.Database = a.store.Pool.Ping(ctx) == nil })
	checks.Go(func() { result.Auth = a.auth != nil && a.auth.Ready(ctx) == nil })
	checks.Go(func() { result.Media = a.config.Media != nil && a.config.Media.Ready(ctx) == nil })
	checks.Wait()
	result.Ready = result.Database && result.Auth && result.Media
	return result
}

func (r readiness) status() int {
	if r.Ready {
		return http.StatusOK
	}
	return http.StatusServiceUnavailable
}

func (a *CommunityAPI) ready(w http.ResponseWriter, r *http.Request) {
	result := a.readiness(r.Context())
	writeJSON(w, result.status(), result)
}

func (a *CommunityAPI) diagnostics(w http.ResponseWriter, r *http.Request) {
	ctx, cancel := context.WithTimeout(r.Context(), 2*time.Second)
	defer cancel()
	var grants int
	var databaseBytes int64
	services := a.readiness(ctx)
	if a.store.Pool.QueryRow(ctx, "SELECT count(*),pg_database_size(current_database()) FROM media_sessions WHERE NOT revoked").Scan(&grants, &databaseBytes) != nil {
		services.Database, services.Ready = false, false
	}
	storage := a.config.Files != nil && a.config.Files.Check(ctx) == nil
	pool := a.store.Pool.Stat()
	a.mu.Lock()
	streams := len(a.streams)
	a.mu.Unlock()
	writeJSON(w, services.status(), struct {
		readiness
		// Text and voice work without the file store, so readiness leaves it out.
		Storage              bool  `json:"storage"`
		EventStreams         int   `json:"eventStreams"`
		ActiveGrants         int   `json:"activeGrants"`
		PoolAcquires         int64 `json:"poolAcquires"`
		PoolWaitedAcquires   int64 `json:"poolWaitedAcquires"`
		PoolCanceledAcquires int64 `json:"poolCanceledAcquires"`
		PoolAcquireWaitMs    int64 `json:"poolAcquireWaitMs"`
		DatabaseBytes        int64 `json:"databaseBytes"`
		UptimeSeconds        int64 `json:"uptimeSeconds"`
		Requests             int64 `json:"requests"`
		RejectedRequests     int64 `json:"rejectedRequests"`
		LimitedRequests      int64 `json:"limitedRequests"`
		FailedRequests       int64 `json:"failedRequests"`
		RequestMs            int64 `json:"requestMs"`
	}{services, storage, streams, grants, pool.AcquireCount(), pool.EmptyAcquireCount(),
		pool.CanceledAcquireCount(), pool.EmptyAcquireWaitTime().Milliseconds(), databaseBytes,
		int64(time.Since(a.traffic.started).Seconds()), a.traffic.requests.Load(), a.traffic.rejected.Load(),
		a.traffic.limited.Load(), a.traffic.failed.Load(), a.traffic.ms.Load()})
}
