package httpapi

import (
	"bytes"
	"context"
	"encoding/json/v2"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
	"uuid"

	"github.com/MrDeex1k/Yapper/server/internal/community"
	"github.com/MrDeex1k/Yapper/server/internal/identity"
	"github.com/coder/websocket"
	"github.com/golang-jwt/jwt/v5"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

func TestJSONBoundary(t *testing.T) {
	for _, tt := range []struct {
		name, body, media, encoding string
		want                        int
	}{
		{"valid", `{"token":"x"}`, "application/json", "", 200},
		{"duplicate", `{"token":"x","token":"y"}`, "application/json", "", 400},
		{"trailing", `{"token":"x"}{}`, "application/json", "", 400},
		{"unknown", `{"other":true}`, "application/json", "", 400},
		{"large", strings.Repeat("x", 8193), "application/json", "", 413},
		{"media", `{}`, "text/plain", "", 415},
		{"encoding", `{}`, "application/json", "gzip", 415},
	} {
		t.Run(tt.name, func(t *testing.T) {
			r := httptest.NewRequest("POST", "/", strings.NewReader(tt.body))
			r.Header.Set("Content-Type", tt.media)
			r.Header.Set("Content-Encoding", tt.encoding)
			w := httptest.NewRecorder()
			var body struct {
				Token string `json:"token"`
			}
			decode(w, r, &body)
			if w.Code != tt.want {
				t.Fatalf("status=%d want=%d", w.Code, tt.want)
			}
		})
	}
}
func TestGuestHTTPAndForcedDisconnect(t *testing.T) {
	dsn := os.Getenv("TEST_DATABASE_URL")
	if dsn == "" {
		t.Skip("TEST_DATABASE_URL required")
	}
	admin, err := pgxpool.New(t.Context(), dsn)
	if err != nil {
		t.Fatal(err)
	}
	defer admin.Close()
	schema := pgx.Identifier{"http_" + uuid.New().String()}.Sanitize()
	if _, err = admin.Exec(t.Context(), "CREATE SCHEMA "+schema); err != nil {
		t.Fatal(err)
	}
	defer admin.Exec(context.Background(), "DROP SCHEMA "+schema+" CASCADE")
	config, err := pgxpool.ParseConfig(dsn)
	if err != nil {
		t.Fatal(err)
	}
	config.ConnConfig.RuntimeParams["search_path"] = schema
	pool, err := pgxpool.NewWithConfig(t.Context(), config)
	if err != nil {
		t.Fatal(err)
	}
	defer pool.Close()
	store := &community.Store{Pool: pool}
	if err = store.Migrate(t.Context()); err != nil {
		t.Fatal(err)
	}
	if err = store.Setup(t.Context(), "Test", "owner", func(context.Context) (string, error) { return "subject", nil }); err != nil {
		t.Fatal(err)
	}
	owner, err := store.AccountIdentity(t.Context(), "subject")
	if err != nil {
		t.Fatal(err)
	}
	invite, err := store.Invite(t.Context(), owner.ID, community.InvitationOptions{ExpiresInHours: 24, MaxUses: 1})
	if err != nil {
		t.Fatal(err)
	}
	const origin = "http://localhost:5173"
	api, err := NewCommunity(store, nil, nil, CommunityConfig{Origin: origin, SetupToken: strings.Repeat("a", 64), SetupExpires: time.Now().Add(time.Hour)})
	if err != nil {
		t.Fatal(err)
	}
	defer api.Close()
	var workers sync.WaitGroup
	workerCtx, stopWorkers := context.WithCancel(t.Context())
	defer workers.Wait()
	defer stopWorkers()
	workers.Go(func() { api.RunEventAccess(workerCtx) })
	server := httptest.NewServer(api)
	defer server.Close()
	request := func(path string, body any, cookie *http.Cookie, requestOrigin string) (*http.Response, []byte) {
		t.Helper()
		data, e := json.Marshal(body)
		if e != nil {
			t.Fatal(e)
		}
		r, e := http.NewRequestWithContext(t.Context(), "POST", server.URL+path, bytes.NewReader(data))
		if e != nil {
			t.Fatal(e)
		}
		r.Header.Set("Content-Type", "application/json")
		r.Header.Set("Origin", requestOrigin)
		if cookie != nil {
			r.AddCookie(cookie)
		}
		res, e := http.DefaultClient.Do(r)
		if e != nil {
			t.Fatal(e)
		}
		defer res.Body.Close()
		var buf bytes.Buffer
		if _, e = buf.ReadFrom(res.Body); e != nil {
			t.Fatal(e)
		}
		return res, buf.Bytes()
	}
	res, _ := request("/api/v1/guests", map[string]string{"nickname": "friend", "invitation": invite}, nil, "https://evil.invalid")
	if res.StatusCode != 403 {
		t.Fatal("cross-origin admission accepted")
	}
	res, data := request("/api/v1/guests", map[string]string{"nickname": "friend", "invitation": invite}, nil, origin)
	if res.StatusCode != 201 {
		t.Fatalf("join=%d %s", res.StatusCode, data)
	}
	var participant community.Participant
	if err = json.Unmarshal(data, &participant); err != nil {
		t.Fatal(err)
	}
	cookies := res.Cookies()
	if len(cookies) != 1 || !cookies[0].HttpOnly || cookies[0].SameSite != http.SameSiteStrictMode {
		t.Fatal("invalid credential cookie")
	}
	cookie := cookies[0]
	res, _ = request("/api/v1/invitations", map[string]string{}, cookie, origin)
	if res.StatusCode != 403 {
		t.Fatal("guest accessed owner endpoint")
	}
	res, data = request("/api/v1/events/ticket", map[string]string{}, cookie, origin)
	if res.StatusCode != 201 {
		t.Fatal("ticket denied")
	}
	var issued struct {
		Ticket string `json:"ticket"`
	}
	if err = json.Unmarshal(data, &issued); err != nil {
		t.Fatal(err)
	}
	header := http.Header{"Origin": []string{origin}}
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	ws, _, err := websocket.Dial(ctx, "ws"+strings.TrimPrefix(server.URL, "http")+"/api/v1/events", &websocket.DialOptions{HTTPHeader: header, Subprotocols: []string{"yapper.v1", "yapper.ticket." + issued.Ticket}})
	if err != nil {
		t.Fatal(err)
	}
	defer ws.CloseNow()
	if _, _, err = ws.Read(ctx); err != nil {
		t.Fatal("no ready event", err)
	}
	recorder := httptest.NewRecorder()
	api.catalogResult(recorder, store.SaveCategory(t.Context(), owner.ID, "", "Community"))
	if recorder.Code != 200 {
		t.Fatalf("catalog update=%d", recorder.Code)
	}
	if _, event, err := ws.Read(ctx); err != nil || !bytes.Contains(event, []byte(`"type":"catalog.changed"`)) {
		t.Fatalf("catalog invalidation=%s, %v", event, err)
	}
	t.Run("a read channel is announced to the reader only", func(t *testing.T) {
		channels, err := store.Channels(t.Context())
		if err != nil {
			t.Fatal(err)
		}
		text := channels[slices.IndexFunc(channels, func(c community.Channel) bool { return c.Kind == "text" })].ID
		message, _, err := store.Send(t.Context(), owner.ID, text, uuid.New().String(), "hello", nil)
		if err != nil {
			t.Fatal(err)
		}
		api.publish("channel.read", channelReadPayload{ChannelID: text, Sequence: 1}, owner.ID)
		// The second request changes nothing, so it announces nothing.
		for range 2 {
			res, data := request("/api/v1/channels/"+text+"/read", map[string]int64{"sequence": message.Sequence}, cookie, origin)
			if res.StatusCode != 200 {
				t.Fatalf("read=%d %s", res.StatusCode, data)
			}
		}
		api.broadcast("members.changed", struct{}{})
		want := fmt.Sprintf(`{"channelId":"%s","sequence":%d}`, text, message.Sequence)
		if _, event, err := ws.Read(ctx); err != nil || !bytes.Contains(event, []byte(want)) {
			t.Fatalf("read event=%s, %v, want %s", event, err, want)
		}
		if _, event, err := ws.Read(ctx); err != nil || !bytes.Contains(event, []byte("members.changed")) {
			t.Fatalf("next event=%s, %v", event, err)
		}
	})
	t.Run("reading the profile renews the guest cookie", func(t *testing.T) {
		r := httptest.NewRequest(http.MethodGet, "/api/v1/me", nil)
		r.AddCookie(cookie)
		w := httptest.NewRecorder()
		api.ServeHTTP(w, r)
		renewed := w.Result().Cookies()
		if w.Code != 200 || len(renewed) != 1 || renewed[0].Name != cookie.Name || renewed[0].Value != cookie.Value ||
			renewed[0].MaxAge != cookie.MaxAge || !renewed[0].HttpOnly || renewed[0].SameSite != http.SameSiteStrictMode {
			t.Fatalf("profile=%d cookies=%v", w.Code, renewed)
		}
	})
	t.Run("a wake-up purges a deleted channel", func(t *testing.T) {
		cleanupCtx, stop := context.WithCancel(t.Context())
		var cleanup sync.WaitGroup
		defer cleanup.Wait()
		defer stop()
		cleanup.Go(func() { api.RunMessageCleanup(cleanupCtx) })
		if err := store.SaveChannel(t.Context(), owner.ID, "", "doomed", "text", ""); err != nil {
			t.Fatal(err)
		}
		var id string
		if err := pool.QueryRow(t.Context(), "SELECT id::text FROM channels WHERE name='doomed'").Scan(&id); err != nil {
			t.Fatal(err)
		}
		if _, _, err := store.Send(t.Context(), owner.ID, id, uuid.New().String(), "gone soon", nil); err != nil {
			t.Fatal(err)
		}
		if _, err := store.DeleteChannel(t.Context(), owner.ID, id); err != nil {
			t.Fatal(err)
		}
		api.purge <- struct{}{}
		for {
			var left int
			if err := pool.QueryRow(ctx, "SELECT (SELECT count(*) FROM messages WHERE channel_id=$1)+(SELECT count(*) FROM channel_purges)", id).Scan(&left); err != nil {
				t.Fatal(err)
			}
			if left == 0 {
				return
			}
			time.Sleep(10 * time.Millisecond)
		}
	})
	replay, _, err := websocket.Dial(ctx, "ws"+strings.TrimPrefix(server.URL, "http")+"/api/v1/events", &websocket.DialOptions{HTTPHeader: header, Subprotocols: []string{"yapper.v1", "yapper.ticket." + issued.Ticket}})
	if err == nil {
		replay.CloseNow()
		t.Fatal("ticket replay accepted")
	}
	issue := func(t *testing.T) string {
		t.Helper()
		response, body := request("/api/v1/events/ticket", map[string]string{}, cookie, origin)
		if response.StatusCode != 201 {
			t.Fatalf("ticket=%d", response.StatusCode)
		}
		var next struct {
			Ticket string `json:"ticket"`
		}
		if err := json.Unmarshal(body, &next); err != nil {
			t.Fatal(err)
		}
		return next.Ticket
	}
	dial := func(ctx context.Context, ticket string) (*websocket.Conn, *http.Response, error) {
		return websocket.Dial(ctx, "ws"+strings.TrimPrefix(server.URL, "http")+"/api/v1/events",
			&websocket.DialOptions{HTTPHeader: header, Subprotocols: []string{"yapper.v1", "yapper.ticket." + ticket}})
	}
	t.Run("one connection can redeem a shared ticket", func(t *testing.T) {
		ticket := issue(t)
		ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
		defer cancel()
		var attempts [2]struct {
			conn *websocket.Conn
			res  *http.Response
			err  error
		}
		var group sync.WaitGroup
		ready := make(chan struct{}, len(attempts))
		start := make(chan struct{})
		for i := range attempts {
			group.Go(func() {
				ready <- struct{}{}
				<-start
				attempts[i].conn, attempts[i].res, attempts[i].err = dial(ctx, ticket)
			})
		}
		for range attempts {
			<-ready
		}
		close(start)
		group.Wait()

		accepted := 0
		for _, attempt := range attempts {
			if attempt.conn != nil {
				t.Cleanup(func() { _ = attempt.conn.CloseNow() })
			}
			if attempt.err == nil {
				accepted++
			} else if attempt.res == nil || attempt.res.StatusCode != http.StatusForbidden {
				t.Errorf("expected HTTP 403 for the rejected handshake, got %v", attempt.err)
			}
		}
		if accepted != 1 {
			t.Fatalf("accepted %d handshakes on one ticket, want 1", accepted)
		}
	})
	t.Run("a restart is announced and refuses new streams", func(t *testing.T) {
		restarting, err := NewCommunity(store, nil, nil, CommunityConfig{Origin: origin, SetupToken: strings.Repeat("a", 64), SetupExpires: time.Now().Add(time.Hour)})
		if err != nil {
			t.Fatal(err)
		}
		for _, name := range []string{"open", "late"} {
			restarting.tickets[name] = ticket{who: principal{participant: participant}, expires: time.Now().Add(time.Minute)}
		}
		endpoint := httptest.NewServer(restarting)
		defer endpoint.Close()
		ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
		defer cancel()
		dial := func(name string) *websocket.Conn {
			conn, _, err := websocket.Dial(ctx, "ws"+strings.TrimPrefix(endpoint.URL, "http")+"/api/v1/events", &websocket.DialOptions{HTTPHeader: header, Subprotocols: []string{"yapper.v1", "yapper.ticket." + name}})
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { _ = conn.CloseNow() })
			return conn
		}
		conn := dial("open")
		if _, ready, err := conn.Read(ctx); err != nil || !bytes.Contains(ready, []byte(`"heartbeat":20`)) {
			t.Fatalf("ready=%s, %v", ready, err)
		}
		closed := make(chan struct{})
		go func() { restarting.Close(); close(closed) }()
		if _, _, err := conn.Read(ctx); websocket.CloseStatus(err) != websocket.StatusServiceRestart {
			t.Fatalf("restart close status: %v", err)
		}
		select {
		case <-closed:
		case <-ctx.Done():
			t.Fatal("shutdown did not finish")
		}
		if _, _, err := dial("late").Read(ctx); websocket.CloseStatus(err) != websocket.StatusServiceRestart {
			t.Fatalf("a stream opened during shutdown: %v", err)
		}
	})
	staleTicket := issue(t)
	if !api.applyModeration(httptest.NewRecorder(), httptest.NewRequest("POST", "/", nil).WithContext(t.Context()), owner.ID, participant.ID, community.Kick, false) {
		t.Fatal("kick failed")
	}
	if _, _, err = ws.Read(ctx); websocket.CloseStatus(err) != kickedCloseCode {
		t.Fatalf("kick close status=%v", err)
	}
	if closed, _, err := dial(ctx, staleTicket); err == nil {
		closed.CloseNow()
		t.Fatal("ticket issued before kick survived")
	}
	reconnect, finishReconnect := context.WithTimeout(t.Context(), 5*time.Second)
	defer finishReconnect()
	ws, _, err = dial(reconnect, issue(t))
	if err != nil {
		t.Fatalf("fresh reconnect after kick: %v", err)
	}
	defer ws.CloseNow()
	if _, _, err = ws.Read(reconnect); err != nil {
		t.Fatal("no ready after kick", err)
	}
	if _, err = store.Moderate(t.Context(), owner.ID, participant.ID, community.Ban, false); err != nil {
		t.Fatal(err)
	}
	api.broadcast("members.changed", struct{}{})
	ban, finishBan := context.WithTimeout(t.Context(), 5*time.Second)
	defer finishBan()
	for {
		_, _, err = ws.Read(ban)
		if err != nil {
			if ban.Err() != nil || (websocket.CloseStatus(err) < 0 && !errors.Is(err, io.EOF)) {
				t.Fatal("server did not close the banned socket:", err)
			}
			break
		}
	}
	t.Run("a ban applies without another event", func(t *testing.T) {
		invite, err := store.Invite(t.Context(), owner.ID, community.InvitationOptions{MaxUses: 1})
		if err != nil {
			t.Fatal(err)
		}
		res, data := request("/api/v1/guests", map[string]string{"nickname": "quiet", "invitation": invite}, nil, origin)
		if res.StatusCode != 201 {
			t.Fatalf("join=%d %s", res.StatusCode, data)
		}
		var quiet community.Participant
		if err := json.Unmarshal(data, &quiet); err != nil {
			t.Fatal(err)
		}
		_, data = request("/api/v1/events/ticket", map[string]string{}, res.Cookies()[0], origin)
		var issued struct {
			Ticket string `json:"ticket"`
		}
		if err := json.Unmarshal(data, &issued); err != nil {
			t.Fatal(err)
		}
		ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
		defer cancel()
		conn, _, err := dial(ctx, issued.Ticket)
		if err != nil {
			t.Fatal(err)
		}
		defer conn.CloseNow()
		if _, _, err := conn.Read(ctx); err != nil {
			t.Fatal(err)
		}
		// A burst above the former queue size must not disconnect a reading client.
		for range 100 {
			api.broadcast("message.created", map[string]string{"id": "burst"})
		}
		for range 100 {
			if _, _, err := conn.Read(ctx); err != nil {
				t.Fatalf("burst disconnected the stream: %v", err)
			}
		}
		if _, err := store.Moderate(t.Context(), owner.ID, quiet.ID, community.Ban, false); err != nil {
			t.Fatal(err)
		}
		if _, _, err := conn.Read(ctx); err == nil || ctx.Err() != nil {
			t.Fatalf("banned stream stayed open: %v", err)
		}
	})
	res, _ = request("/api/v1/events/ticket", map[string]string{}, cookie, origin)
	if res.StatusCode != 403 {
		t.Fatal("banned credential reconnected")
	}
	res, data = request("/api/v1/guests", map[string]string{"nickname": "rejoin"}, cookie, origin)
	if res.StatusCode != 403 || !bytes.Contains(data, []byte(`"participant_banned"`)) {
		t.Fatalf("banned credential was eligible for replacement: %d %s", res.StatusCode, data)
	}

	t.Run("ready is queued before broadcasts during authorization recheck", func(t *testing.T) {
		var calls atomic.Int32
		blocked, release := make(chan struct{}), make(chan struct{})
		var once sync.Once
		unblock := func() { once.Do(func() { close(release) }) }
		authHTTP := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			if calls.Add(1) == 2 {
				close(blocked)
				select {
				case <-release:
				case <-r.Context().Done():
					return
				}
			}
			_, _ = w.Write([]byte(`{"active":true}`))
		}))
		defer authHTTP.Close()
		defer unblock()
		auth, err := identity.NewAuthClient(authHTTP.URL, strings.Repeat("s", 32))
		if err != nil {
			t.Fatal(err)
		}
		checked, err := NewCommunity(store, nil, auth, CommunityConfig{Origin: origin, SetupToken: strings.Repeat("a", 64), SetupExpires: time.Now().Add(time.Hour)})
		if err != nil {
			t.Fatal(err)
		}
		defer checked.Close()
		checked.tickets["ready-test"] = ticket{who: principal{participant: owner, account: &identity.Account{RegisteredClaims: jwt.RegisteredClaims{Subject: "subject", ExpiresAt: jwt.NewNumericDate(time.Now().Add(time.Minute))}, SessionID: "session"}}, expires: time.Now().Add(time.Minute)}
		finished := make(chan struct{})
		endpoint := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { defer close(finished); checked.events(w, r) }))
		defer endpoint.Close()
		check, stop := context.WithTimeout(t.Context(), 3*time.Second)
		defer stop()
		conn, _, err := websocket.Dial(check, "ws"+strings.TrimPrefix(endpoint.URL, "http"), &websocket.DialOptions{HTTPHeader: header, Subprotocols: []string{"yapper.v1", "yapper.ticket.ready-test"}})
		if err != nil {
			t.Fatal(err)
		}
		defer conn.CloseNow()
		select {
		case <-blocked:
		case <-check.Done():
			t.Fatal("recheck did not start")
		}
		checked.mu.Lock()
		ready := false
		for stream := range checked.streams {
			select {
			case first := <-stream.queue:
				ready = bytes.Contains(first, []byte(`"type":"ready"`))
			default:
			}
		}
		checked.mu.Unlock()
		if !ready {
			unblock()
			t.Fatal("ready was not queued before stream publication")
		}
		for range 2 * eventQueue {
			checked.broadcast("message.created", map[string]string{"id": "test"})
		}
		unblock()
		select {
		case <-finished:
		case <-check.Done():
			t.Fatal("full queue leaked WebSocket handler")
		}
	})

	t.Run("a staff stream follows its session instead of its token", func(t *testing.T) {
		var active, available atomic.Bool
		active.Store(true)
		available.Store(true)
		authHTTP := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
			if !available.Load() {
				w.WriteHeader(http.StatusServiceUnavailable)
				return
			}
			_, _ = fmt.Fprintf(w, `{"active":%t}`, active.Load())
		}))
		defer authHTTP.Close()
		auth, err := identity.NewAuthClient(authHTTP.URL, strings.Repeat("s", 32))
		if err != nil {
			t.Fatal(err)
		}
		staff, err := NewCommunity(store, nil, auth, CommunityConfig{Origin: origin, SetupToken: strings.Repeat("a", 64), SetupExpires: time.Now().Add(time.Hour)})
		if err != nil {
			t.Fatal(err)
		}
		defer staff.Close()
		expired := identity.Account{RegisteredClaims: jwt.RegisteredClaims{Subject: "subject", ExpiresAt: jwt.NewNumericDate(time.Now().Add(-time.Minute))}, SessionID: "session"}
		staff.tickets["staff"] = ticket{who: principal{participant: owner, account: &expired}, expires: time.Now().Add(time.Minute)}
		endpoint := httptest.NewServer(staff)
		defer endpoint.Close()
		ctx, cancel := context.WithTimeout(t.Context(), 10*time.Second)
		defer cancel()
		conn, _, err := websocket.Dial(ctx, "ws"+strings.TrimPrefix(endpoint.URL, "http")+"/api/v1/events", &websocket.DialOptions{HTTPHeader: header, Subprotocols: []string{"yapper.v1", "yapper.ticket.staff"}})
		if err != nil {
			t.Fatal(err)
		}
		defer conn.CloseNow()
		delivered := func(step string) {
			t.Helper()
			staff.broadcast("members.changed", struct{}{})
			if _, _, err := conn.Read(ctx); err != nil {
				t.Fatalf("%s closed the stream: %v", step, err)
			}
		}
		if _, _, err := conn.Read(ctx); err != nil {
			t.Fatal("no ready event", err)
		}
		if err := staff.checkStreams(ctx, true); err != nil {
			t.Fatal(err)
		}
		delivered("an expired token")
		available.Store(false)
		if err := staff.checkStreams(ctx, true); !errors.Is(err, identity.ErrUnavailable) {
			t.Fatalf("AUTH outage was not reported: %v", err)
		}
		delivered("an AUTH outage")
		available.Store(true)
		active.Store(false)
		if err := staff.checkStreams(ctx, true); err != nil {
			t.Fatal(err)
		}
		if _, _, err := conn.Read(ctx); err == nil || ctx.Err() != nil {
			t.Fatalf("a signed-out session kept its stream: %v", err)
		}
	})
}
