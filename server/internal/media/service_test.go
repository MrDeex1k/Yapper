package media

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"net/http/httputil"
	"net/netip"
	"net/url"
	"os"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"testing/synctest"
	"time"
	"uuid"

	"github.com/MrDeex1k/Yapper/server/internal/community"
	"github.com/MrDeex1k/Yapper/server/internal/identity"
	"github.com/coder/websocket"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
	"github.com/livekit/protocol/livekit"
	lksdk "github.com/livekit/server-sdk-go/v2"
	"github.com/twitchtv/twirp"
	"google.golang.org/protobuf/proto"
)

func TestSignalingGrantTransport(t *testing.T) {
	const origin = "https://voice.example"
	for _, tc := range []struct {
		name, origin, query, authorization string
		want                               string
		bearer                             bool
	}{
		{name: "browser", origin: origin, query: "?access_token=browser", want: "browser"},
		{name: "native", authorization: "Bearer native", want: "native", bearer: true},
		{name: "native with matching origin", origin: origin, authorization: "Bearer native", want: "native", bearer: true},
		{name: "browser requires origin", query: "?access_token=browser"},
		{name: "unexpected origin", origin: "https://other.example", authorization: "Bearer native"},
		{name: "ambiguous grant", origin: origin, query: "?access_token=browser", authorization: "Bearer native"},
		{name: "duplicate query", origin: origin, query: "?access_token=one&access_token=two"},
		{name: "non-bearer authorization", authorization: "Basic native"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			request := httptest.NewRequest(http.MethodGet, "/livekit/rtc"+tc.query, nil)
			if tc.origin != "" {
				request.Header.Set("Origin", tc.origin)
			}
			if tc.authorization != "" {
				request.Header.Set("Authorization", tc.authorization)
			}
			token, bearer := signalingGrant(request, origin)
			if token != tc.want || bearer != tc.bearer {
				t.Fatalf("signaling credential = (%q, %t), want (%q, %t)", token, bearer, tc.want, tc.bearer)
			}
		})
	}
}

func TestAbandonedSessionNeedsContinuousAbsence(t *testing.T) {
	service := &Service{connections: map[string]map[*trackedBody]struct{}{}, absent: map[string]time.Time{}}
	start := time.Now()
	if service.abandoned("a", start) || service.abandoned("a", start.Add(abandonedAfter-time.Second)) {
		t.Fatal("session removed before the recovery window ended")
	}
	service.connections["a"] = map[*trackedBody]struct{}{{}: {}}
	if service.abandoned("a", start.Add(abandonedAfter)) {
		t.Fatal("connected session removed")
	}
	delete(service.connections, "a")
	if service.abandoned("a", start.Add(abandonedAfter)) {
		t.Fatal("reconnecting did not restart the window")
	}
	if !service.abandoned("a", start.Add(2*abandonedAfter)) {
		t.Fatal("abandoned session kept")
	}
}

func TestSelfHostedReplayGate(t *testing.T) {
	dsn, endpoint := os.Getenv("TEST_DATABASE_URL"), os.Getenv("TEST_LIVEKIT_URL")
	if dsn == "" || endpoint == "" {
		t.Skip("TEST_DATABASE_URL and TEST_LIVEKIT_URL required")
	}
	ctx, cancel := context.WithTimeout(t.Context(), 30*time.Second)
	defer cancel()
	admin, err := pgxpool.New(ctx, dsn)
	if err != nil {
		t.Fatal(err)
	}
	defer admin.Close()
	schema := pgx.Identifier{"media_" + uuid.New().String()}.Sanitize()
	if _, err = admin.Exec(ctx, "CREATE SCHEMA "+schema); err != nil {
		t.Fatal(err)
	}
	defer admin.Exec(context.Background(), "DROP SCHEMA "+schema+" CASCADE")
	config, err := pgxpool.ParseConfig(dsn)
	if err != nil {
		t.Fatal(err)
	}
	config.ConnConfig.RuntimeParams["search_path"] = schema
	pool, err := pgxpool.NewWithConfig(ctx, config)
	if err != nil {
		t.Fatal(err)
	}
	defer pool.Close()
	store := &community.Store{Pool: pool}
	if err = store.Migrate(ctx); err != nil {
		t.Fatal(err)
	}
	if err = store.Setup(ctx, "Test", "owner", func(context.Context) (string, error) { return "owner", nil }); err != nil {
		t.Fatal(err)
	}
	owner, err := store.AccountIdentity(ctx, "owner")
	if err != nil {
		t.Fatal(err)
	}
	invite, err := store.Invite(ctx, owner.ID, community.InvitationOptions{ExpiresInHours: 24, MaxUses: 1})
	if err != nil {
		t.Fatal(err)
	}
	guest, _, err := store.Guest(ctx, "friend", invite, netip.Addr{})
	if err != nil {
		t.Fatal(err)
	}
	channels, err := store.Channels(ctx)
	if err != nil {
		t.Fatal(err)
	}
	var channel string
	for _, c := range channels {
		if c.Kind == "voice" {
			channel = c.ID
		}
	}
	const origin = "http://localhost:5173"
	service, err := New(store, nil, endpoint, os.Getenv("LIVEKIT_API_KEY"), os.Getenv("LIVEKIT_API_SECRET"), origin)
	if err != nil {
		t.Fatal(err)
	}
	defer service.Close()
	proxy := httptest.NewServer(service)
	defer proxy.Close()
	grant, err := service.Grant(ctx, guest, channel, "", "", "")
	if err != nil {
		t.Fatal("grant failed", err)
	}
	address := "ws" + strings.TrimPrefix(proxy.URL, "http") + "/livekit/rtc?access_token=" + url.QueryEscape(grant.Token) + "&protocol=15&auto_subscribe=1"
	header := http.Header{"Origin": []string{origin}}
	connection, _, err := websocket.Dial(ctx, address, &websocket.DialOptions{HTTPHeader: header})
	if err != nil {
		t.Fatal("LiveKit signaling handshake failed")
	}
	defer connection.CloseNow()
	if _, _, err = connection.Read(ctx); err != nil {
		t.Fatal("LiveKit did not send join response")
	}
	if _, err = store.Moderate(ctx, owner.ID, guest.ID, community.Ban, false); err != nil {
		t.Fatal(err)
	}
	if err = service.Revoke(ctx, guest.ID); err != nil {
		t.Fatal("media removal failed", err)
	}
	closed, cancelClose := context.WithTimeout(ctx, 2*time.Second)
	for {
		_, _, readErr := connection.Read(closed)
		if readErr != nil {
			if closed.Err() != nil {
				t.Fatal("revoked signaling did not close promptly")
			}
			break
		}
	}
	cancelClose()
	requireRemoved(t, ctx, service, channel, grant.Identity)

	replay, response, err := websocket.Dial(ctx, address, &websocket.DialOptions{HTTPHeader: header})
	if err == nil {
		replay.CloseNow()
		t.Fatal("revoked grant replay succeeded")
	}
	if response == nil || response.StatusCode != 403 {
		t.Fatal("replay was not rejected at admission")
	}
	if _, err = service.Grant(ctx, guest, channel, "", "", ""); err == nil {
		t.Fatal("banned participant obtained a new grant")
	}
	// Verify the premise against the pinned real server: its private endpoint
	// still accepts the old token. Production must not publish this endpoint.
	direct := "ws" + strings.TrimPrefix(endpoint, "http") + "/rtc?access_token=" + url.QueryEscape(grant.Token) + "&protocol=15&auto_subscribe=1"
	bypass, _, err := websocket.Dial(ctx, direct, &websocket.DialOptions{HTTPHeader: header})
	if err != nil {
		t.Fatal("expected pinned self-hosted token behavior changed; review gate")
	}
	defer bypass.CloseNow()
	if _, _, err = bypass.Read(ctx); err != nil {
		t.Fatal("private server did not accept reused token")
	}
	if _, err = service.room.RemoveParticipant(ctx, &livekit.RoomParticipantIdentity{Room: channel, Identity: grant.Identity}); err != nil {
		t.Fatal("cleanup failed", err)
	}

	t.Run("registered session survives AUTH outage but not revocation", func(t *testing.T) {
		var active atomic.Bool
		var unavailable atomic.Bool
		active.Store(true)
		authHTTP := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			if unavailable.Load() {
				w.WriteHeader(503)
				return
			}
			w.Header().Set("Content-Type", "application/json")
			if active.Load() {
				_, _ = w.Write([]byte(`{"active":true}`))
			} else {
				_, _ = w.Write([]byte(`{"active":false}`))
			}
		}))
		defer authHTTP.Close()
		auth, err := identity.NewAuthClient(authHTTP.URL, strings.Repeat("s", 32))
		if err != nil {
			t.Fatal(err)
		}
		registered, err := New(store, auth, endpoint, os.Getenv("LIVEKIT_API_KEY"), os.Getenv("LIVEKIT_API_SECRET"), origin)
		if err != nil {
			t.Fatal(err)
		}
		defer registered.Close()
		ownerGrant, err := registered.Grant(ctx, owner, channel, "owner", "session", "")
		if err != nil {
			t.Fatal(err)
		}
		ownerProxy := httptest.NewServer(registered)
		defer ownerProxy.Close()
		ownerAddress := "ws" + strings.TrimPrefix(ownerProxy.URL, "http") + "/livekit/rtc?access_token=" + url.QueryEscape(ownerGrant.Token) + "&protocol=15"
		voice, _, err := websocket.Dial(ctx, ownerAddress, &websocket.DialOptions{HTTPHeader: header})
		if err != nil {
			t.Fatal(err)
		}
		defer voice.CloseNow()
		if _, _, err := voice.Read(ctx); err != nil {
			t.Fatal(err)
		}
		unavailable.Store(true)
		registered.reconcileOnce(ctx)
		if _, err := store.VoiceSession(ctx, ownerGrant.Identity); err != nil {
			t.Fatal("AUTH outage revoked stored session", err)
		}
		if _, err := registered.room.GetParticipant(ctx, &livekit.RoomParticipantIdentity{Room: channel, Identity: ownerGrant.Identity}); err != nil {
			t.Fatal("AUTH outage removed active voice", err)
		}
		unavailable.Store(false)
		active.Store(false)
		registered.reconcileOnce(ctx)
		if _, err := store.VoiceSession(ctx, ownerGrant.Identity); !errors.Is(err, community.ErrDenied) {
			t.Fatal("revoked account retained voice")
		}
		requireRemoved(t, ctx, registered, channel, ownerGrant.Identity)
		denied, response, err := websocket.Dial(ctx, ownerAddress, &websocket.DialOptions{HTTPHeader: header})
		if err == nil {
			denied.CloseNow()
			t.Fatal("revoked account token replay succeeded")
		}
		if response == nil || response.StatusCode != 403 {
			t.Fatal("revoked account replay was not denied")
		}
	})
	t.Run("switching rooms removes the old identity before admitting its replacement", func(t *testing.T) {
		invitation, err := store.Invite(ctx, owner.ID, community.InvitationOptions{MaxUses: 1})
		if err != nil {
			t.Fatal(err)
		}
		switcher, _, err := store.Guest(ctx, "switcher", invitation, netip.Addr{})
		if err != nil {
			t.Fatal(err)
		}
		if err := store.SaveChannel(ctx, owner.ID, "", "Second voice", "voice", ""); err != nil {
			t.Fatal(err)
		}
		channels, err := store.Channels(ctx)
		if err != nil {
			t.Fatal(err)
		}
		var nextChannel string
		for _, item := range channels {
			if item.Name == "Second voice" {
				nextChannel = item.ID
			}
		}
		connect := func(grant Grant) (*websocket.Conn, *http.Response, error) {
			address := "ws" + strings.TrimPrefix(proxy.URL, "http") + "/livekit/rtc?protocol=15&access_token=" + url.QueryEscape(grant.Token)
			return websocket.Dial(ctx, address, &websocket.DialOptions{HTTPHeader: header})
		}
		enter := func(channelID string) Grant {
			t.Helper()
			grant, err := service.Grant(ctx, switcher, channelID, "", "", "")
			if err != nil {
				t.Fatal(err)
			}
			ws, _, err := connect(grant)
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { _ = ws.CloseNow() })
			if _, _, err := ws.Read(ctx); err != nil {
				t.Fatal(err)
			}
			return grant
		}
		previous := enter(channel)
		if _, err := service.Grant(ctx, switcher, nextChannel, "", "", previous.Identity); !errors.Is(err, community.ErrDenied) {
			t.Fatalf("automatic recovery switched rooms: %v", err)
		}

		replacement := enter(nextChannel)
		requireRemoved(t, ctx, service, channel, previous.Identity)
		if replay, res, err := connect(previous); err == nil || res == nil || res.StatusCode != 403 {
			if replay != nil {
				_ = replay.CloseNow()
			}
			t.Fatalf("old grant was not rejected: %v", err)
		}
		if err := service.Leave(ctx, switcher.ID, previous.Identity); err != nil {
			t.Fatal(err)
		}
		if m, err := store.VoiceSession(ctx, replacement.Identity); err != nil || m.ChannelID != nextChannel {
			t.Fatalf("stale leave changed the replacement grant: %+v %v", m, err)
		}
		if _, err := service.room.GetParticipant(ctx, &livekit.RoomParticipantIdentity{Room: nextChannel, Identity: replacement.Identity}); err != nil {
			t.Fatal("replacement missing in LiveKit", err)
		}
		recovered, err := service.Grant(ctx, switcher, nextChannel, "", "", replacement.Identity)
		if err != nil || recovered.Identity == replacement.Identity {
			t.Fatalf("automatic recovery did not rotate the media grant: %+v %v", recovered, err)
		}
		if _, err := service.Grant(ctx, switcher, nextChannel, "", "", replacement.Identity); !errors.Is(err, community.ErrDenied) {
			t.Fatalf("replaced media identity authorized automatic recovery: %v", err)
		}
		if err := service.Leave(ctx, switcher.ID, recovered.Identity); err != nil {
			t.Fatal(err)
		}
	})

	t.Run("reconciliation preserves a pending resume", func(t *testing.T) {
		invitation, err := store.Invite(ctx, owner.ID, community.InvitationOptions{MaxUses: 1})
		if err != nil {
			t.Fatal(err)
		}
		guest, _, err := store.Guest(ctx, "resuming", invitation, netip.Addr{})
		if err != nil {
			t.Fatal(err)
		}
		previous, err := service.Grant(ctx, guest, channel, "", "", "")
		if err != nil {
			t.Fatal(err)
		}
		cleanupFailure := errors.New("temporary LiveKit failure")
		var pendingIdentity string
		_, err = store.StartVoice(ctx, guest, channel, "", "", previous.Identity, netip.Addr{}, func(ctx context.Context, _ community.MediaSession) error {
			err := store.Pool.QueryRow(ctx, "SELECT identity FROM media_sessions WHERE participant_id=$1", guest.ID).Scan(&pendingIdentity)
			if err != nil {
				return err
			}
			service.reconcileOnce(ctx)
			return cleanupFailure
		})
		if !errors.Is(err, cleanupFailure) {
			t.Fatalf("interrupted resume: %v", err)
		}
		_, err = store.VoiceSession(ctx, pendingIdentity)
		if !errors.Is(err, community.ErrVoiceResumePending) {
			t.Fatalf("resume should still be pending after reconciliation: %v", err)
		}
		retried, err := service.Grant(ctx, guest, channel, "", "", previous.Identity)
		if err != nil || retried.Identity != pendingIdentity {
			t.Fatalf("retry did not reuse pending identity: %v", err)
		}
		if err := service.Leave(ctx, guest.ID, retried.Identity); err != nil {
			t.Fatal(err)
		}
	})

	t.Run("blocked authorization does not hold other upgrades or hide a revocation", func(t *testing.T) {
		ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
		defer cancel()
		checking := make(chan struct{})
		release := make(chan struct{})
		resumeCheck := sync.OnceFunc(func() { close(release) })
		var checks atomic.Int32
		authHTTP := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			if checks.Add(1) == 2 {
				close(checking)
				select {
				case <-release:
				case <-r.Context().Done():
					return
				}
			}
			_, _ = w.Write([]byte(`{"active":true}`))
		}))
		defer authHTTP.Close()
		auth, err := identity.NewAuthClient(authHTTP.URL, strings.Repeat("s", 32))
		if err != nil {
			t.Fatal(err)
		}
		service, err := New(store, auth, endpoint, os.Getenv("LIVEKIT_API_KEY"), os.Getenv("LIVEKIT_API_SECRET"), origin)
		if err != nil {
			t.Fatal(err)
		}
		defer service.Close()
		proxy := httptest.NewServer(service)
		defer proxy.Close()
		dial := func(grant Grant) (*websocket.Conn, *http.Response, error) {
			address := "ws" + strings.TrimPrefix(proxy.URL, "http") + "/livekit/rtc?protocol=15&access_token=" + url.QueryEscape(grant.Token)
			return websocket.Dial(ctx, address, &websocket.DialOptions{HTTPHeader: header})
		}
		grant, err := service.Grant(ctx, owner, channel, "owner", "session", "")
		if err != nil {
			t.Fatal(err)
		}
		invitation, err := store.Invite(ctx, owner.ID, community.InvitationOptions{MaxUses: 1})
		if err != nil {
			t.Fatal(err)
		}
		otherGuest, _, err := store.Guest(ctx, "concurrent", invitation, netip.Addr{})
		if err != nil {
			t.Fatal(err)
		}
		other, err := service.Grant(ctx, otherGuest, channel, "", "", "")
		if err != nil {
			t.Fatal(err)
		}
		var group sync.WaitGroup
		defer group.Wait()
		defer resumeCheck()
		status := make(chan int, 1)
		group.Go(func() {
			conn, response, err := dial(grant)
			if err == nil {
				_ = conn.CloseNow()
			}
			if response == nil {
				status <- 0
				return
			}
			status <- response.StatusCode
		})
		select {
		case <-checking:
		case <-ctx.Done():
			t.Fatal("registered upgrade did not reach its second session check")
		}
		conn, _, err := dial(other)
		if err != nil {
			t.Fatalf("unrelated guest upgrade blocked: %v", err)
		}
		defer conn.CloseNow()
		if err := service.Leave(ctx, owner.ID, grant.Identity); err != nil {
			t.Fatalf("leave during authorization: %v", err)
		}
		resumeCheck()
		if got := <-status; got != http.StatusBadGateway {
			t.Fatalf("revoked upgrade status=%d, want 502", got)
		}
		if err := service.Leave(ctx, otherGuest.ID, other.Identity); err != nil {
			t.Fatal(err)
		}
	})

	t.Run("force mute removes the publishing session and preserves listen access", func(t *testing.T) {
		invite, err := store.Invite(ctx, owner.ID, community.InvitationOptions{MaxUses: 1})
		if err != nil {
			t.Fatal(err)
		}
		speaker, _, err := store.Guest(ctx, "speaker", invite, netip.Addr{})
		if err != nil {
			t.Fatal(err)
		}
		dial := func(grant Grant) (*websocket.Conn, *http.Response, error) {
			address := "ws" + strings.TrimPrefix(proxy.URL, "http") + "/livekit/rtc?access_token=" + url.QueryEscape(grant.Token) + "&protocol=15&auto_subscribe=1"
			return websocket.Dial(ctx, address, &websocket.DialOptions{HTTPHeader: header})
		}
		join := func(grant Grant, publish bool) *websocket.Conn {
			t.Helper()
			ws, _, err := dial(grant)
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { _ = ws.CloseNow() })
			if _, _, err := ws.Read(ctx); err != nil {
				t.Fatal("join response:", err)
			}
			member, err := service.room.GetParticipant(ctx, &livekit.RoomParticipantIdentity{Room: channel, Identity: grant.Identity})
			if err != nil || member.GetPermission().GetCanPublish() != publish || !member.GetPermission().GetCanSubscribe() {
				t.Fatalf("LiveKit join permissions=%v, err=%v, publish wanted=%v", member.GetPermission(), err, publish)
			}
			return ws
		}
		grantFor := func(publish bool) Grant {
			t.Helper()
			grant, err := service.Grant(ctx, speaker, channel, "", "", "")
			if err != nil || grant.CanPublish != publish {
				t.Fatalf("grant permission=%v err=%v, publish wanted=%v", grant.CanPublish, err, publish)
			}
			return grant
		}
		apply := func(action community.ModerationAction) {
			t.Helper()
			sessions, err := store.Moderate(ctx, owner.ID, speaker.ID, action, false)
			if err != nil || len(sessions) != 1 {
				t.Fatalf("revocations=%d err=%v", len(sessions), err)
			}
			service.FinishRevocations(ctx, sessions)
		}
		requestTrack := func(ws *websocket.Conn, wantPublished bool) {
			t.Helper()
			data, err := proto.Marshal(&livekit.SignalRequest{Message: &livekit.SignalRequest_AddTrack{
				AddTrack: &livekit.AddTrackRequest{Cid: "test-mic", Name: "test-mic", Type: livekit.TrackType_AUDIO, Source: livekit.TrackSource_MICROPHONE},
			}})
			if err != nil {
				t.Fatal(err)
			}
			if err := ws.Write(ctx, websocket.MessageBinary, data); err != nil {
				t.Fatal(err)
			}
			probe, stop := context.WithCancel(ctx)
			t.Cleanup(stop)
			read := make(chan error, 1)
			go func() {
				for {
					_, data, err := ws.Read(probe)
					if err != nil {
						read <- err
						return
					}
					var response livekit.SignalResponse
					if err := proto.Unmarshal(data, &response); err != nil {
						read <- err
						return
					}
					if response.GetTrackPublished() != nil {
						read <- nil
						return
					}
				}
			}()
			wait := 2 * time.Second
			if !wantPublished {
				wait = 750 * time.Millisecond
			}
			select {
			case err := <-read:
				if err != nil {
					t.Fatal("signaling probe failed:", err)
				}
				if !wantPublished {
					t.Fatal("LiveKit accepted a microphone track from a listen-only participant")
				}
			case <-time.After(wait):
				if wantPublished {
					t.Fatal("control publication was not accepted")
				}
				// LiveKit can deny AddTrack silently. Require a live peer to answer.
				ping, cancel := context.WithTimeout(ctx, 2*time.Second)
				defer cancel()
				if err := ws.Ping(ping); err != nil {
					t.Fatal("listener stopped responding during the publication probe:", err)
				}
				select {
				case err := <-read:
					t.Fatalf("listener probe ended unexpectedly: %v", err)
				default:
				}
			case <-ctx.Done():
				t.Fatal("publication probe exceeded the test deadline:", ctx.Err())
			}
		}
		before := grantFor(true)
		active := join(before, true)
		requestTrack(active, true)
		apply(community.Mute)
		if _, err := service.Grant(ctx, speaker, channel, "", "", before.Identity); !errors.Is(err, community.ErrDenied) {
			t.Fatalf("moderated grant authorized automatic recovery: %v", err)
		}
		requireRemoved(t, ctx, service, channel, before.Identity)
		if replay, response, err := dial(before); err == nil || response == nil || response.StatusCode != 403 {
			if replay != nil {
				_ = replay.CloseNow()
			}
			t.Fatalf("forced mute did not deny old publishing grant: %v", err)
		}
		listenerGrant := grantFor(false)
		listener := join(listenerGrant, false)
		requestTrack(listener, false)
		member, err := service.room.GetParticipant(ctx, &livekit.RoomParticipantIdentity{Room: channel, Identity: listenerGrant.Identity})
		if err != nil || len(member.GetTracks()) != 0 {
			t.Fatalf("listen-only participant state after publication probe: tracks=%d, err=%v", len(member.GetTracks()), err)
		}
		apply(community.Unmute)
		restored := grantFor(true)
		join(restored, true)
		removedFromVoice, err := store.RemoveFromVoice(ctx, owner.ID, speaker.ID, channel, restored.Identity)
		if err != nil || len(removedFromVoice) != 1 {
			t.Fatalf("remove from voice: %+v, %v", removedFromVoice, err)
		}
		service.FinishPendingRemovals(ctx, removedFromVoice)
		requireRemoved(t, ctx, service, channel, restored.Identity)
		if _, err := service.Grant(ctx, speaker, channel, "", "", restored.Identity); !errors.Is(err, community.ErrDenied) {
			t.Fatalf("a removed grant authorized automatic recovery: %v", err)
		}
		previous := restored
		restored = grantFor(true)
		join(restored, true)
		if stale, err := store.RemoveFromVoice(ctx, owner.ID, speaker.ID, channel, previous.Identity); err != nil || len(stale) != 0 {
			t.Fatalf("stale voice removal affected the new session: %+v, %v", stale, err)
		}
		archived, err := store.ArchiveChannel(ctx, owner.ID, channel)
		if err != nil {
			t.Fatal(err)
		}
		service.FinishRevocations(ctx, archived)
		requireRemoved(t, ctx, service, channel, restored.Identity)
		if _, err := service.Grant(ctx, speaker, channel, "", "", ""); !errors.Is(err, community.ErrDenied) {
			t.Fatalf("archived channel admitted a grant: %v", err)
		}
		if err := store.SaveChannel(ctx, owner.ID, "", "voice to delete", "voice", ""); err != nil {
			t.Fatal(err)
		}
		if err := store.SaveChannel(ctx, owner.ID, "", "replacement after deletion", "voice", ""); err != nil {
			t.Fatal(err)
		}
		channels, err := store.Channels(ctx)
		if err != nil {
			t.Fatal(err)
		}
		var replacementChannel string
		for _, candidate := range channels {
			switch candidate.Name {
			case "voice to delete":
				channel = candidate.ID
			case "replacement after deletion":
				replacementChannel = candidate.ID
			}
		}
		removed := grantFor(true)
		join(removed, true)
		pending, err := store.DeleteChannel(ctx, owner.ID, channel)
		if err != nil || len(pending) != 1 {
			t.Fatalf("voice deletion cleanup: %+v, %v", pending, err)
		}
		if _, err := service.Grant(ctx, speaker, channel, "", "", ""); !errors.Is(err, community.ErrDenied) {
			t.Fatalf("deleted channel admitted a grant: %v", err)
		}
		deletedChannel := channel
		var failRemovals atomic.Bool
		failRemovals.Store(true)
		livekitProxy := httputil.NewSingleHostReverseProxy(service.target)
		roomService := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			if failRemovals.Load() && strings.HasSuffix(r.URL.Path, "/RemoveParticipant") {
				http.Error(w, "temporarily unavailable", http.StatusServiceUnavailable)
				return
			}
			livekitProxy.ServeHTTP(w, r)
		}))
		defer roomService.Close()
		originalRoom := service.room
		service.room = lksdk.NewRoomServiceClient(roomService.URL, service.key, service.secret)
		defer func() { service.room = originalRoom }()
		service.FinishPendingRemovals(ctx, pending)
		if _, err := service.Grant(ctx, speaker, replacementChannel, "", "", ""); err == nil || errors.Is(err, community.ErrDenied) {
			t.Fatalf("join in another channel should wait for old cleanup: %v", err)
		}
		queued, err := store.PendingVoiceRemovals(ctx)
		if err != nil || len(queued) != 1 || queued[0].Identity != removed.Identity {
			t.Fatalf("cleanup lost after RoomService failure: %+v, %v", queued, err)
		}

		failRemovals.Store(false)
		service.reconcileOnce(ctx)
		requireRemoved(t, ctx, service, deletedChannel, removed.Identity)
		channel = replacementChannel
		replacement := grantFor(true)
		join(replacement, true)
		service.reconcileOnce(ctx)
		if queued, err := store.PendingVoiceRemovals(ctx); err != nil || len(queued) != 0 {
			t.Fatalf("cleanup after retry: %+v, %v", queued, err)
		}
		if m, err := store.VoiceSession(ctx, replacement.Identity); err != nil || m.ChannelID != replacementChannel {
			t.Fatalf("cleanup changed the replacement grant: %+v, %v", m, err)
		}
		if _, err := service.room.GetParticipant(ctx, &livekit.RoomParticipantIdentity{Room: channel, Identity: replacement.Identity}); err != nil {
			t.Fatal("cleanup removed the replacement participant", err)
		}
	})
	t.Run("leaving right after joining is prompt", func(t *testing.T) {
		invitation, err := store.Invite(ctx, owner.ID, community.InvitationOptions{MaxUses: 1})
		if err != nil {
			t.Fatal(err)
		}
		hasty, _, err := store.Guest(ctx, "hasty", invitation, netip.Addr{})
		if err != nil {
			t.Fatal(err)
		}
		if err := store.SaveChannel(ctx, owner.ID, "", "Short visits", "voice", ""); err != nil {
			t.Fatal(err)
		}
		channels, err := store.Channels(ctx)
		if err != nil {
			t.Fatal(err)
		}
		voice := channels[slices.IndexFunc(channels, func(c community.Channel) bool { return c.Name == "Short visits" })].ID
		// LiveKit loses the race between its own cleanup and the removal only in some rounds.
		for round := range 40 {
			grant, err := service.Grant(ctx, hasty, voice, "", "", "")
			if err != nil {
				t.Fatal(err)
			}
			address := "ws" + strings.TrimPrefix(proxy.URL, "http") + "/livekit/rtc?protocol=15&access_token=" + url.QueryEscape(grant.Token)
			ws, _, err := websocket.Dial(ctx, address, &websocket.DialOptions{HTTPHeader: header})
			if err != nil {
				t.Fatal(err)
			}
			_, _, err = ws.Read(ctx)
			if err != nil {
				t.Fatal(err)
			}
			start := time.Now()
			err = service.Leave(ctx, hasty.ID, grant.Identity)
			_ = ws.CloseNow()
			if took := time.Since(start); err != nil || took > time.Second {
				t.Fatalf("round %d: leave took %v: %v", round, took, err)
			}
			requireRemoved(t, ctx, service, voice, grant.Identity)
		}
	})
	t.Run("abandoned grant is removed after the recovery window", func(t *testing.T) {
		invitation, err := store.Invite(ctx, owner.ID, community.InvitationOptions{MaxUses: 1})
		if err != nil {
			t.Fatal(err)
		}
		leaver, _, err := store.Guest(ctx, "leaver", invitation, netip.Addr{})
		if err != nil {
			t.Fatal(err)
		}
		channels, err := store.Channels(ctx)
		if err != nil {
			t.Fatal(err)
		}
		var voice string
		for _, candidate := range channels {
			if candidate.Kind == "voice" && !candidate.Archived {
				voice = candidate.ID
			}
		}
		grant, err := service.Grant(ctx, leaver, voice, "", "", "")
		if err != nil {
			t.Fatal(err)
		}
		service.reconcileOnce(ctx)
		if _, err := store.VoiceSession(ctx, grant.Identity); err != nil {
			t.Fatalf("a new grant was removed at once: %v", err)
		}
		service.absent[grant.Identity] = time.Now().Add(-abandonedAfter)
		service.reconcileOnce(ctx)
		if _, err := store.VoiceSession(ctx, grant.Identity); !errors.Is(err, community.ErrDenied) {
			t.Fatalf("abandoned grant kept: %v", err)
		}
		service.reconcileOnce(ctx)
		if _, found := service.absent[grant.Identity]; found {
			t.Fatal("removed session kept in memory")
		}
	})
	t.Log("Real LiveKit accepts a revoked token directly; Yapper ingress rejects it and closes the previous connection.")
}

func requireRemoved(t *testing.T, ctx context.Context, service *Service, room, identity string) {
	t.Helper()
	_, err := service.room.GetParticipant(ctx, &livekit.RoomParticipantIdentity{Room: room, Identity: identity})
	if rpc, ok := errors.AsType[twirp.Error](err); !ok || rpc.Code() != twirp.NotFound {
		t.Fatalf("LiveKit did not confirm participant removal: %v", err)
	}
}

func TestForEachRunsAFewItemsAtOnce(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		var handled atomic.Int32
		start := time.Now()
		forEach(make([]struct{}, 20), func(struct{}) {
			time.Sleep(time.Second)
			handled.Add(1)
		})
		// Twenty one-second calls, eight at a time.
		if took := time.Since(start); handled.Load() != 20 || took != 3*time.Second {
			t.Fatalf("handled %d items in %s", handled.Load(), took)
		}
	})
}
