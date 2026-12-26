package community

import (
	"context"
	"errors"
	"net/netip"
	"os"
	"reflect"
	"slices"
	"sync"
	"sync/atomic"
	"testing"
	"uuid"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

func testStore(t *testing.T) *Store {
	t.Helper()
	dsn := os.Getenv("TEST_DATABASE_URL")
	if dsn == "" {
		t.Skip("TEST_DATABASE_URL is required for PostgreSQL integration")
	}
	admin, err := pgxpool.New(t.Context(), dsn)
	if err != nil {
		t.Fatal(err)
	}
	schema := "test_" + uuid.New().String()
	identifier := pgx.Identifier{schema}.Sanitize()
	if _, err = admin.Exec(t.Context(), "CREATE SCHEMA "+identifier); err != nil {
		admin.Close()
		t.Fatal(err)
	}
	config, err := pgxpool.ParseConfig(dsn)
	if err != nil {
		t.Fatal(err)
	}
	config.ConnConfig.RuntimeParams["search_path"] = identifier
	pool, err := pgxpool.NewWithConfig(t.Context(), config)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		pool.Close()
		_, _ = admin.Exec(context.Background(), "DROP SCHEMA "+identifier+" CASCADE")
		admin.Close()
	})
	store := &Store{Pool: pool}
	if err = store.Migrate(t.Context()); err != nil {
		t.Fatal(err)
	}
	return store
}
func configuredStore(t *testing.T) (*Store, Participant) {
	t.Helper()
	s := testStore(t)
	if err := s.Setup(t.Context(), "Test", "owner", func(context.Context) (string, error) { return "owner-subject", nil }); err != nil {
		t.Fatal(err)
	}
	p, err := s.AccountIdentity(t.Context(), "owner-subject")
	if err != nil {
		t.Fatal(err)
	}
	return s, p
}
func TestConcurrentSetupCreatesOneOwner(t *testing.T) {
	s := testStore(t)
	var calls, success atomic.Int32
	var wg sync.WaitGroup
	for range 8 {
		wg.Go(func() {
			err := s.Setup(t.Context(), "Test", "owner", func(context.Context) (string, error) { calls.Add(1); return "owner-subject", nil })
			if err == nil {
				success.Add(1)
			} else if !errors.Is(err, ErrConflict) {
				t.Error(err)
			}
		})
	}
	wg.Wait()
	if calls.Load() != 1 || success.Load() != 1 {
		t.Fatalf("provisions=%d success=%d", calls.Load(), success.Load())
	}
}

func TestAdmissionControls(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	if _, _, err := s.Guest(ctx, "uninvited", "", netip.Addr{}); !errors.Is(err, ErrInvitation) {
		t.Fatalf("closed admission: %v", err)
	}
	if err := s.SetOpenAdmission(ctx, owner.ID, true); err != nil {
		t.Fatal(err)
	}
	guest, credential, err := s.Guest(ctx, "walk in", "", netip.Addr{})
	if err != nil {
		t.Fatal(err)
	}
	if err := s.SetOpenAdmission(ctx, guest.ID, false); !errors.Is(err, ErrDenied) {
		t.Fatalf("guest changed admission: %v", err)
	}
	if err := s.SetOpenAdmission(ctx, owner.ID, false); err != nil {
		t.Fatal(err)
	}
	if restored, err := s.GuestIdentity(ctx, credential, netip.Addr{}); err != nil || restored.ID != guest.ID {
		t.Fatalf("closing admission removed membership: %v", err)
	}
	if _, _, err = s.Guest(ctx, "new guest", "", netip.Addr{}); !errors.Is(err, ErrInvitation) {
		t.Fatalf("closed admission allowed new guest: %v", err)
	}

	token, err := s.Invite(ctx, owner.ID, InvitationOptions{MaxUses: 3})
	if err != nil {
		t.Fatal(err)
	}
	var wins atomic.Int32
	var wg sync.WaitGroup
	for range 12 {
		wg.Go(func() {
			if _, _, err := s.Guest(ctx, "friend", token, netip.Addr{}); err == nil {
				wins.Add(1)
			} else if !errors.Is(err, ErrDenied) {
				t.Error(err)
			}
		})
	}
	wg.Wait()
	if wins.Load() != 3 {
		t.Fatalf("admissions=%d, want 3", wins.Load())
	}
	token, err = s.Invite(ctx, owner.ID, InvitationOptions{})
	if err != nil {
		t.Fatal(err)
	}
	for range 2 {
		if _, _, err := s.Guest(ctx, "invited", token, netip.Addr{}); err != nil {
			t.Fatal("unlimited invitation failed", err)
		}
	}
	items, err := s.Invitations(ctx, owner.ID)
	if err != nil || len(items) != 2 {
		t.Fatalf("invitation list: %v, %v", items, err)
	}
	unlimited, exhausted := items[0], items[1]
	if unlimited.Remaining != nil || unlimited.ExpiresAt != nil ||
		exhausted.Remaining == nil || *exhausted.Remaining != 0 || exhausted.ExpiresAt != nil {
		t.Fatalf("unexpected invitation settings: %+v", items)
	}
	if _, err := s.Invitations(ctx, guest.ID); !errors.Is(err, ErrDenied) {
		t.Fatalf("guest listed invitations: %v", err)
	}
	if err := s.RevokeInvitation(ctx, guest.ID, unlimited.ID); !errors.Is(err, ErrDenied) {
		t.Fatalf("guest revoked invitation: %v", err)
	}
	for range 2 {
		if err := s.RevokeInvitation(ctx, owner.ID, unlimited.ID); err != nil {
			t.Fatal(err)
		}
	}
	if _, _, err := s.Guest(ctx, "late guest", token, netip.Addr{}); !errors.Is(err, ErrInvitation) {
		t.Fatalf("revoked invitation allowed admission: %v", err)
	}
}

func TestInvitationMigrationRetainsLegacyCodes(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	if _, err := s.Pool.Exec(ctx, `ALTER TABLE invitations ALTER COLUMN remaining SET NOT NULL,
		ALTER COLUMN expires_at SET NOT NULL, DROP COLUMN created_at`); err != nil {
		t.Fatal(err)
	}
	token := newSecret()
	if _, err := s.Pool.Exec(ctx, `INSERT INTO invitations(id,token_hash,remaining,expires_at)
		VALUES($1,$2,1,now()+interval '24 hours')`, uuid.New().String(), digest(token)); err != nil {
		t.Fatal(err)
	}
	if err := upgradeUnversioned(t, s); err != nil {
		t.Fatal(err)
	}
	items, err := s.Invitations(ctx, owner.ID)
	if err != nil || len(items) != 1 || items[0].CreatedAt.IsZero() || items[0].ExpiresAt == nil {
		t.Fatalf("legacy invitation metadata: %v, %v", items, err)
	}
	if _, _, err := s.Guest(ctx, "legacy invite", token, netip.Addr{}); err != nil {
		t.Fatal(err)
	}
	expired, err := s.Invite(ctx, owner.ID, InvitationOptions{ExpiresInHours: 2})
	if err != nil {
		t.Fatal(err)
	}
	if _, err = s.Pool.Exec(ctx, "UPDATE invitations SET expires_at=now() WHERE token_hash=$1", digest(expired)); err != nil {
		t.Fatal(err)
	}
	if _, _, err = s.Guest(ctx, "expired invite", expired, netip.Addr{}); !errors.Is(err, ErrInvitation) {
		t.Fatalf("expired invitation allowed admission: %v", err)
	}
}
func TestInviteConcurrencyIdentityAndBan(t *testing.T) {
	s, owner := configuredStore(t)
	token, err := s.Invite(t.Context(), owner.ID, InvitationOptions{ExpiresInHours: 24, MaxUses: 1})
	if err != nil {
		t.Fatal(err)
	}
	var successes atomic.Int32
	var winner Participant
	var secret string
	var mu sync.Mutex
	var wg sync.WaitGroup
	for range 12 {
		wg.Go(func() {
			p, key, err := s.Guest(t.Context(), "friend", token, netip.Addr{})
			if err == nil {
				successes.Add(1)
				mu.Lock()
				winner = p
				secret = key
				mu.Unlock()
			} else if !errors.Is(err, ErrDenied) {
				t.Error(err)
			}
		})
	}
	wg.Wait()
	if successes.Load() != 1 {
		t.Fatalf("admissions=%d", successes.Load())
	}
	restored, err := s.GuestIdentity(t.Context(), secret, netip.Addr{})
	if err != nil || restored.ID != winner.ID {
		t.Fatal("identity not preserved", err)
	}
	if _, err = s.Invite(t.Context(), winner.ID, InvitationOptions{ExpiresInHours: 24, MaxUses: 1}); !errors.Is(err, ErrDenied) {
		t.Fatal("guest created invitation", err)
	}
	if _, err = s.Moderate(t.Context(), winner.ID, owner.ID, Ban, false); !errors.Is(err, ErrDenied) {
		t.Fatal("guest banned owner", err)
	}
	if _, err = s.Moderate(t.Context(), owner.ID, winner.ID, Ban, false); err != nil {
		t.Fatal(err)
	}
	if _, err = s.GuestIdentity(t.Context(), secret, netip.Addr{}); !errors.Is(err, ErrDenied) {
		t.Fatal("banned credential accepted", err)
	}
}
func TestMessageRetryAndHistory(t *testing.T) {
	s, owner := configuredStore(t)
	channels, err := s.Channels(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	var channel string
	for _, c := range channels {
		if c.Kind == "text" {
			channel = c.ID
		}
	}
	request := uuid.New().String()
	var created atomic.Int32
	var wg sync.WaitGroup
	for range 10 {
		wg.Go(func() {
			_, message, err := s.Send(t.Context(), owner.ID, channel, request, "hello", nil)
			if err != nil {
				t.Error(err)
			}
			if message != nil {
				created.Add(1)
			}
		})
	}
	wg.Wait()
	if created.Load() != 1 {
		t.Fatalf("committed copies=%d", created.Load())
	}
	if _, _, err = s.Send(t.Context(), owner.ID, channel, request, "different", nil); !errors.Is(err, ErrConflict) {
		t.Fatal("request ID reused with different body", err)
	}
	history, err := s.History(t.Context(), channel, 0)
	if err != nil || len(history) != 1 || history[0].Body != "hello" {
		t.Fatal("incorrect history", history, err)
	}
	next, _, err := s.Send(t.Context(), owner.ID, channel, uuid.New().String(), "next", nil)
	if err != nil {
		t.Fatal(err)
	}
	tail, err := s.History(t.Context(), channel, history[0].Sequence)
	if err != nil || len(tail) != 1 || tail[0].ID != next.ID {
		t.Fatal("cursor did not reconcile", tail, err)
	}
}

func TestConcurrentMessageRetryAcrossChannels(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	first, second := uuid.New().String(), uuid.New().String()
	if _, err := s.Pool.Exec(ctx, `INSERT INTO channels(id,name,kind)
		VALUES($1,'first','text'),($2,'second','text')`, first, second); err != nil {
		t.Fatal(err)
	}

	request := uuid.New().String()
	type result struct {
		message Message
		created *CreatedMessage
		err     error
	}
	results := make(chan result, 2)
	start := make(chan struct{})
	var wg sync.WaitGroup
	for _, channel := range []string{first, second} {
		wg.Go(func() {
			<-start
			message, created, err := s.Send(ctx, owner.ID, channel, request, "hello", nil)
			results <- result{message, created, err}
		})
	}
	close(start)
	wg.Wait()
	close(results)

	var winner Message
	conflicts := 0
	for result := range results {
		switch {
		case result.err == nil && result.created != nil:
			winner = result.message
		case errors.Is(result.err, ErrConflict) && result.created == nil:
			conflicts++
		default:
			t.Fatalf("unexpected send: %+v", result)
		}
	}
	if winner.ID == "" || winner.Nickname != owner.Nickname || conflicts != 1 {
		t.Fatalf("winner=%+v conflicts=%d", winner, conflicts)
	}
	retry, created, err := s.Send(ctx, owner.ID, winner.ChannelID, request, "hello", nil)
	if err != nil || created != nil || !reflect.DeepEqual(retry, winner) {
		t.Fatalf("retry=%+v created=%v err=%v", retry, created, err)
	}
}

// A client applies a message without a read when it knows the previous revision, so a wrong one
// would hide the message that a concurrent sender stored in between.
func TestConcurrentSendsFormOneChainOfRevisions(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	channel := uuid.New().String()
	if _, err := s.Pool.Exec(ctx, "INSERT INTO channels(id,name,kind) VALUES($1,'busy','text')", channel); err != nil {
		t.Fatal(err)
	}
	const senders, each = 8, 10
	created := make(chan *CreatedMessage, senders*each)
	var wg sync.WaitGroup
	for range senders {
		wg.Go(func() {
			for range each {
				_, message, err := s.Send(ctx, owner.ID, channel, uuid.New().String(), "hello", nil)
				if err != nil {
					t.Error(err)
					return
				}
				created <- message
			}
		})
	}
	wg.Wait()
	close(created)
	next := map[int64]int64{}
	for message := range created {
		next[message.PreviousRevision] = message.Revision
	}
	revision, length := int64(0), 0
	for ; next[revision] != 0; length++ {
		revision = next[revision]
	}
	if length != senders*each {
		t.Fatalf("chain of %d messages, want %d", length, senders*each)
	}
}

func TestVoiceReplacementCommitsBeforeRemovalAndPreservesRetry(t *testing.T) {
	s, owner := configuredStore(t)
	channels, err := s.Channels(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	var channel string
	for _, c := range channels {
		if c.Kind == "voice" {
			channel = c.ID
		}
	}
	old, err := s.StartVoice(t.Context(), owner, channel, "owner-subject", "session", "", netip.Addr{}, func(context.Context, MediaSession) error { return nil })
	if err != nil {
		t.Fatal(err)
	}
	removalFailure := errors.New("LiveKit unavailable")
	_, err = s.StartVoice(t.Context(), owner, channel, "owner-subject", "session", "", netip.Addr{}, func(ctx context.Context, stale MediaSession) error {
		if stale.Identity != old.Identity {
			t.Fatal("wrong identity removed")
		}
		if _, err := s.VoiceSession(ctx, stale.Identity); !errors.Is(err, ErrDenied) {
			t.Fatal("old grant still accepted while removal is in progress")
		}
		return removalFailure
	})
	if !errors.Is(err, removalFailure) {
		t.Fatalf("removal failure not reported: %v", err)
	}
	pending, err := s.PendingVoiceRemovals(t.Context())
	if err != nil || len(pending) != 1 || pending[0].Identity != old.Identity {
		t.Fatalf("failed removal lost: %v %v", pending, err)
	}
	sessions, err := s.AllVoiceSessions(t.Context())
	if err != nil || len(sessions) != 1 || sessions[0].Identity == old.Identity {
		t.Fatal("replacement did not commit")
	}
	// A delayed leave and reconciliation snapshot may only revoke their exact epoch.
	if _, err := s.RevokeOwnedVoice(t.Context(), owner.ID, old.Identity); !errors.Is(err, pgx.ErrNoRows) {
		t.Fatal("stale leave touched replacement")
	}
	if _, err := s.RevokeVoiceIdentity(t.Context(), old.Identity); !errors.Is(err, pgx.ErrNoRows) {
		t.Fatal("stale reconciliation touched replacement")
	}
	if _, err := s.VoiceSession(t.Context(), sessions[0].Identity); err != nil {
		t.Fatal("replacement revoked by stale operation")
	}
	removed := map[string]bool{}
	if _, err := s.StartVoice(t.Context(), owner, channel, "owner-subject", "session", "", netip.Addr{}, func(_ context.Context, stale MediaSession) error {
		removed[stale.Identity] = true
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	if !removed[old.Identity] || !removed[sessions[0].Identity] || len(removed) != 2 {
		t.Fatalf("new grant skipped outstanding removals: %v", removed)
	}
	pending, err = s.PendingVoiceRemovals(t.Context())
	if err != nil || len(pending) != 0 {
		t.Fatal("acknowledged removal not cleared")
	}
}

func TestVoiceResumeRetriesSameReplacementAfterRemovalFailure(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	channels, err := s.Channels(ctx)
	if err != nil {
		t.Fatal(err)
	}
	var voice string
	for _, channel := range channels {
		if channel.Kind == "voice" {
			voice = channel.ID
		}
	}
	var removed []string
	remove := func(_ context.Context, session MediaSession) error {
		removed = append(removed, session.Identity)
		return nil
	}
	start := func(resume string, cleanup func(context.Context, MediaSession) error) (MediaSession, error) {
		return s.StartVoice(ctx, owner, voice, "owner-subject", "session", resume, netip.Addr{}, cleanup)
	}
	previous, err := start("", remove)
	if err != nil {
		t.Fatal(err)
	}
	failed := errors.New("transient media removal failure")
	if _, err := start(previous.Identity, func(context.Context, MediaSession) error { return failed }); !errors.Is(err, failed) {
		t.Fatalf("expected transient cleanup error: %v", err)
	}
	pending, err := s.AllVoiceSessions(ctx)
	if err != nil || len(pending) != 1 {
		t.Fatalf("pending replacement: %v %v", pending, err)
	}
	if _, err := s.VoiceSession(ctx, pending[0].Identity); !errors.Is(err, ErrDenied) {
		t.Fatalf("replacement usable before cleanup: %v", err)
	}
	grant, err := start(previous.Identity, remove)
	if err != nil || grant.Identity != pending[0].Identity || len(removed) != 1 || removed[0] != previous.Identity {
		t.Fatalf("resume did not reuse the pending replacement: %v %v %v", grant, removed, err)
	}
	if _, err := start(previous.Identity, remove); !errors.Is(err, ErrDenied) {
		t.Fatalf("completed predecessor was reusable: %v", err)
	}
}

func TestEventAccessBatchKeepsOrderAndPrecedence(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	invitation, err := s.Invite(ctx, owner.ID, InvitationOptions{})
	if err != nil {
		t.Fatal(err)
	}
	guest := func(name string, address netip.Addr) Participant {
		t.Helper()
		p, _, err := s.Guest(ctx, name, invitation, address)
		if err != nil {
			t.Fatal(err)
		}
		return p
	}
	blocked := netip.MustParseAddr("192.0.2.9")
	kept, kicked, banned := guest("kept", netip.Addr{}), guest("kicked", netip.Addr{}), guest("banned", blocked)
	if _, err := s.Moderate(ctx, owner.ID, kicked.ID, Kick, false); err != nil {
		t.Fatal(err)
	}
	if _, err := s.Moderate(ctx, owner.ID, banned.ID, Ban, true); err != nil {
		t.Fatal(err)
	}
	results, err := s.CheckEventAccesses(ctx, []EventAccess{
		{kicked, netip.Addr{}},
		{kept, netip.MustParseAddr("2001:db8::1")},
		{banned, blocked},
		{Participant{ID: uuid.New().String()}, netip.Addr{}},
		{kept, blocked},
		{owner, netip.Addr{}},
		{kept, netip.Addr{}},
	})
	if err != nil {
		t.Fatal(err)
	}
	want := []error{ErrKicked, nil, ErrBanned, ErrDenied, ErrIPBlocked, nil, nil}
	if !slices.Equal(results, want) {
		t.Fatalf("results = %v, want %v", results, want)
	}
}
