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
	"time"
)

const (
	maxRateKeys = 16384
	// messageBurst lets a participant paste several messages before the steady rate applies.
	messageBurst = 20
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
	logged := &loggedResponse{ResponseWriter: w}
	a.mux.ServeHTTP(logged, r)
	switch {
	case logged.status == http.StatusServiceUnavailable:
		// A client that went away also cancels its database and AUTH calls.
		if r.Context().Err() == nil {
			slog.Error("request failed", "request_id", id, "route", r.Pattern, "status", logged.status,
				"duration", time.Since(started), "error", logged.cause)
		}
	case logged.status >= 400 && r.Method == http.MethodPost:
		slog.Warn("request rejected", "request_id", id, "route", r.Pattern, "status", logged.status)
	}
}

func (a *CommunityAPI) diagnostics(w http.ResponseWriter, r *http.Request) {
	ctx, cancel := context.WithTimeout(r.Context(), 2*time.Second)
	defer cancel()
	var grants int
	ready := a.store.Pool.QueryRow(ctx, "SELECT count(*) FROM media_sessions WHERE NOT revoked").Scan(&grants) == nil
	pool := a.store.Pool.Stat()
	a.mu.Lock()
	streams := len(a.streams)
	a.mu.Unlock()
	status := http.StatusOK
	if !ready {
		status = http.StatusServiceUnavailable
	}
	writeJSON(w, status, struct {
		Ready                bool  `json:"ready"`
		Database             bool  `json:"database"`
		EventStreams         int   `json:"eventStreams"`
		ActiveGrants         int   `json:"activeGrants"`
		PoolAcquires         int64 `json:"poolAcquires"`
		PoolWaitedAcquires   int64 `json:"poolWaitedAcquires"`
		PoolCanceledAcquires int64 `json:"poolCanceledAcquires"`
		PoolAcquireWaitMs    int64 `json:"poolAcquireWaitMs"`
	}{ready, ready, streams, grants, pool.AcquireCount(), pool.EmptyAcquireCount(),
		pool.CanceledAcquireCount(), pool.EmptyAcquireWaitTime().Milliseconds()})
}
