package community

import (
	"context"
	"errors"
	"net/netip"
	"slices"
	"strings"
	"testing"
	"time"
	"uuid"
)

const pollQuestion = "Gdzie na pizzę?"

var pollOptions = []string{"Da Grasso", "Pizza Hut", "W domu"}

type pollFixture struct {
	*Store
	t                       *testing.T
	owner, moderator, guest Participant
	channel                 string
}

func newPollFixture(t *testing.T) pollFixture {
	t.Helper()
	s, owner := configuredStore(t)
	ctx := t.Context()
	if err := s.SetOpenAdmission(ctx, owner.ID, true); err != nil {
		t.Fatal(err)
	}
	if _, err := s.ProvisionModerator(ctx, owner.ID, "moderator", func(context.Context) (string, error) {
		return "moderator-poll-test", nil
	}); err != nil {
		t.Fatal(err)
	}
	moderator, err := s.AccountIdentity(ctx, "moderator-poll-test")
	if err != nil {
		t.Fatal(err)
	}
	f := pollFixture{Store: s, t: t, owner: owner, moderator: moderator, channel: channelNamed(t, s, "general").ID}
	f.guest = f.join("guest")
	return f
}

func (f pollFixture) join(name string) Participant {
	f.t.Helper()
	p, _, err := f.Guest(f.t.Context(), name, "", netip.Addr{})
	if err != nil {
		f.t.Fatal(err)
	}
	return p
}

// poll creates a poll of the guest.
func (f pollFixture) poll(channel string) Message {
	f.t.Helper()
	m, created, err := f.SendPoll(f.t.Context(), f.guest.ID, channel, uuid.New().String(), pollQuestion, pollOptions)
	if err != nil || created == nil {
		f.t.Fatalf("poll: %+v, %v", created, err)
	}
	return m
}

func (f pollFixture) vote(p Participant, m Message, option int, active, changes bool) int64 {
	f.t.Helper()
	result, err := f.SetVote(f.t.Context(), p.ID, m.ChannelID, m.ID, option, active)
	if err != nil || result.Changed != changes || result.Revision <= 0 {
		f.t.Fatalf("%s option=%d active=%v: changed=%v, %v", p.Nickname, option, active, result, err)
	}
	return result.Revision
}

func (f pollFixture) latest() Message {
	f.t.Helper()
	page, err := f.HistoryPage(f.t.Context(), f.channel, HistoryCursor{})
	if err != nil || len(page.Messages) == 0 {
		f.t.Fatalf("history: %+v, %v", page, err)
	}
	return page.Messages[len(page.Messages)-1]
}

func (f pollFixture) rows(want int) {
	f.t.Helper()
	var count int
	if err := f.Pool.QueryRow(f.t.Context(), `SELECT (SELECT count(*) FROM polls)
		+(SELECT count(*) FROM poll_options)+(SELECT count(*) FROM poll_votes)`).Scan(&count); err != nil || count != want {
		f.t.Fatalf("%d poll rows left, want %d, %v", count, want, err)
	}
}

// pollSummary writes a poll as "Da Grasso: owner guest | Pizza Hut:".
func pollSummary(m Message) string {
	if m.Poll == nil {
		return "no poll"
	}
	var parts []string
	for _, option := range m.Poll.Options {
		text := option.Text + ":"
		for _, voter := range option.Voters {
			text += " " + m.Poll.Voters[voter].Nickname
		}
		parts = append(parts, text)
	}
	return strings.Join(parts, " | ")
}

func TestPoll(t *testing.T) {
	f := newPollFixture(t)
	ctx := t.Context()
	m, created, err := f.SendPoll(ctx, f.guest.ID, f.channel, uuid.New().String(), pollQuestion, pollOptions)
	if err != nil || created == nil || created.Poll == nil || m.Body != pollQuestion || m.Poll.ClosedAt != nil {
		t.Fatalf("new poll: %+v, %+v, %v", m, created, err)
	}
	if got := pollSummary(created.Message); got != "Da Grasso: | Pizza Hut: | W domu:" {
		t.Fatal(got)
	}
	for _, m := range []Message{m, f.latest()} {
		if m.Poll.Voters == nil || slices.ContainsFunc(m.Poll.Options, func(o PollOption) bool { return o.Voters == nil }) {
			t.Fatalf("voters are null: %+v", m.Poll)
		}
	}

	f.vote(f.guest, m, 0, true, true)
	f.vote(f.guest, m, 2, true, true)
	f.vote(f.owner, m, 2, true, true)
	if got := f.latest().Poll; len(got.Voters) != 2 || got.Options[0].Voters[0] != got.Options[2].Voters[0] {
		t.Fatalf("duplicate voter: %+v", got)
	}
	revision := f.vote(f.guest, m, 0, false, true)
	voted := f.latest()
	if voted.Revision != revision {
		t.Fatalf("withdrawal acknowledged at %d, stored at %d", revision, voted.Revision)
	}
	if got := pollSummary(voted); got != "Da Grasso: | Pizza Hut: | W domu: guest owner" {
		t.Fatal(got)
	}
	if voted.Revision <= m.Revision || voted.BodyRevision != m.BodyRevision || voted.EditedAt != nil {
		t.Fatalf("a vote changed the wrong fields: %+v", voted)
	}
	if f.vote(f.guest, m, 2, true, false) != revision || f.vote(f.guest, m, 0, false, false) != revision {
		t.Fatal("retry did not acknowledge the current revision")
	}
	if again := f.latest(); again.Revision != voted.Revision {
		t.Fatalf("a repeated vote moved the revision to %d", again.Revision)
	}
	if changes, err := f.MessageChanges(ctx, f.channel, m.Revision); err != nil || len(changes) != 1 || pollSummary(*changes[0].Message) != pollSummary(voted) {
		t.Fatalf("changes=%+v, %v", changes, err)
	}
	if plain, _, err := f.Send(ctx, f.guest.ID, f.channel, uuid.New().String(), "hello", nil); err != nil || plain.Poll != nil || f.latest().Poll != nil {
		t.Fatalf("plain message: %+v, %v", plain, err)
	}
}

func TestPollRetry(t *testing.T) {
	f := newPollFixture(t)
	ctx := t.Context()
	request, plain := uuid.New().String(), uuid.New().String()
	m, _, err := f.SendPoll(ctx, f.guest.ID, f.channel, request, pollQuestion, pollOptions)
	if err != nil {
		t.Fatal(err)
	}
	if _, _, err := f.Send(ctx, f.guest.ID, f.channel, plain, pollQuestion, nil); err != nil {
		t.Fatal(err)
	}
	retry := func(want string) {
		t.Helper()
		again, created, err := f.SendPoll(ctx, f.guest.ID, f.channel, request, pollQuestion, pollOptions)
		if err != nil || created != nil || again.ID != m.ID || pollSummary(again) != want {
			t.Fatalf("retry: %+v, %+v, %v", again, created, err)
		}
	}
	retry("Da Grasso: | Pizza Hut: | W domu:")
	f.vote(f.owner, m, 1, true, true)
	retry("Da Grasso: | Pizza Hut: owner | W domu:")
	if _, err := f.ClosePoll(ctx, f.guest.ID, f.channel, m.ID); err != nil {
		t.Fatal(err)
	}
	retry("Da Grasso: | Pizza Hut: owner | W domu:")

	for name, send := range map[string]func() error{
		"question": func() error {
			_, _, err := f.SendPoll(ctx, f.guest.ID, f.channel, request, "Inne?", pollOptions)
			return err
		},
		"option": func() error {
			_, _, err := f.SendPoll(ctx, f.guest.ID, f.channel, request, pollQuestion, []string{"Da Grasso", "Pizza Hut", "Nigdzie"})
			return err
		},
		"order": func() error {
			_, _, err := f.SendPoll(ctx, f.guest.ID, f.channel, request, pollQuestion, []string{"Pizza Hut", "Da Grasso", "W domu"})
			return err
		},
		"plain message": func() error {
			_, _, err := f.Send(ctx, f.guest.ID, f.channel, request, pollQuestion, nil)
			return err
		},
		"poll after a plain message": func() error {
			_, _, err := f.SendPoll(ctx, f.guest.ID, f.channel, plain, pollQuestion, pollOptions)
			return err
		},
	} {
		if err := send(); !errors.Is(err, ErrConflict) {
			t.Errorf("another %s: %v", name, err)
		}
	}
}

func TestClosePoll(t *testing.T) {
	f := newPollFixture(t)
	ctx := t.Context()
	m := f.poll(f.channel)
	f.vote(f.owner, m, 0, true, true)
	for _, p := range []Participant{f.join("other"), f.moderator, f.owner} {
		if _, err := f.ClosePoll(ctx, p.ID, f.channel, m.ID); !errors.Is(err, ErrDenied) {
			t.Fatalf("%s closed a poll of another person: %v", p.Nickname, err)
		}
	}
	for _, changes := range []bool{true, false} {
		if changed, err := f.ClosePoll(ctx, f.guest.ID, f.channel, m.ID); err != nil || changed != changes {
			t.Fatalf("closing: %v, %v", changed, err)
		}
	}
	for _, active := range []bool{true, false} {
		if _, err := f.SetVote(ctx, f.owner.ID, f.channel, m.ID, 0, active); !errors.Is(err, ErrPollClosed) {
			t.Fatalf("vote after closing: %v", err)
		}
	}
	closed := f.latest()
	if closed.Poll.ClosedAt == nil || closed.Revision <= m.Revision || pollSummary(closed) != "Da Grasso: owner | Pizza Hut: | W domu:" {
		t.Fatalf("closed poll: %+v", closed)
	}
}

func TestVoteWaitsForClosing(t *testing.T) {
	f := newPollFixture(t)
	ctx := t.Context()
	m := f.poll(f.channel)
	tx, err := f.Pool.Begin(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback(context.WithoutCancel(ctx))
	if _, err := lockMessageChannel(ctx, tx, f.channel); err != nil {
		t.Fatal(err)
	}
	if _, err := tx.Exec(ctx, "UPDATE polls SET closed_at=now() WHERE message_id=$1", m.ID); err != nil {
		t.Fatal(err)
	}
	result := make(chan error, 1)
	go func() {
		_, err := f.SetVote(ctx, f.owner.ID, f.channel, m.ID, 0, true)
		result <- err
	}()
	select {
	case err := <-result:
		t.Fatalf("the vote did not wait: %v", err)
	case <-time.After(300 * time.Millisecond):
	}
	if err := tx.Commit(ctx); err != nil {
		t.Fatal(err)
	}
	if err := <-result; !errors.Is(err, ErrPollClosed) {
		t.Fatalf("vote during closing: %v", err)
	}
	f.rows(1 + len(pollOptions))
}

func TestPollRefusals(t *testing.T) {
	f := newPollFixture(t)
	ctx := t.Context()
	m, gone := f.poll(f.channel), f.poll(f.channel)
	plain, _, err := f.Send(ctx, f.guest.ID, f.channel, uuid.New().String(), "hello", nil)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := f.DeleteMessage(ctx, f.guest.ID, f.channel, gone.ID); err != nil {
		t.Fatal(err)
	}
	vote := func(id string, option int, active bool, want error) {
		t.Helper()
		if _, err := f.SetVote(ctx, f.guest.ID, f.channel, id, option, active); !errors.Is(err, want) {
			t.Errorf("vote: %v, want %v", err, want)
		}
	}
	closing := func(id string, want error) {
		t.Helper()
		if _, err := f.ClosePoll(ctx, f.guest.ID, f.channel, id); !errors.Is(err, want) {
			t.Errorf("closing: %v, want %v", err, want)
		}
	}
	vote(m.ID, len(pollOptions), true, ErrNoPoll)
	vote(m.ID, len(pollOptions), false, ErrNoPoll)
	vote(plain.ID, 0, true, ErrNoPoll)
	closing(plain.ID, ErrNoPoll)
	vote(gone.ID, 0, true, ErrMessageGone)
	closing(gone.ID, ErrMessageGone)
	vote(uuid.New().String(), 0, true, ErrMessageGone)
	if _, err := f.EditMessage(ctx, f.guest.ID, f.channel, m.ID, "Inne?", 0); !errors.Is(err, ErrPollEdit) {
		t.Errorf("edit: %v", err)
	}
	if _, err := f.ArchiveChannel(ctx, f.owner.ID, f.channel); err != nil {
		t.Fatal(err)
	}
	vote(m.ID, 0, true, ErrArchived)
	closing(m.ID, ErrArchived)
	if _, _, err := f.SendPoll(ctx, f.guest.ID, f.channel, uuid.New().String(), pollQuestion, pollOptions); !errors.Is(err, ErrArchived) {
		t.Errorf("poll in an archived channel: %v", err)
	}
}

func TestPollsEndWithTheirMessage(t *testing.T) {
	f := newPollFixture(t)
	ctx := t.Context()
	if err := f.SaveChannel(ctx, f.owner.ID, "", "extra", "text", ""); err != nil {
		t.Fatal(err)
	}
	extra := channelNamed(t, f.Store, "extra").ID
	perPoll := 1 + len(pollOptions) + 1
	deleted, expired, purged := f.poll(f.channel), f.poll(f.channel), f.poll(extra)
	for _, m := range []Message{deleted, expired, purged} {
		f.vote(f.owner, m, 1, true, true)
	}
	f.rows(3 * perPoll)
	if _, err := f.DeleteMessage(ctx, f.moderator.ID, f.channel, deleted.ID); err != nil {
		t.Fatal(err)
	}
	f.rows(2 * perPoll)
	if _, err := f.DeleteChannel(ctx, f.owner.ID, extra); err != nil {
		t.Fatal(err)
	}
	for more := true; more; {
		var err error
		if more, err = f.PurgeDeletedChannels(ctx); err != nil {
			t.Fatal(err)
		}
	}
	f.rows(perPoll)
	if err := f.SetMessageRetention(ctx, f.owner.ID, 1); err != nil {
		t.Fatal(err)
	}
	if _, err := f.Pool.Exec(ctx, "UPDATE messages SET created_at=now()-interval '2 days'"); err != nil {
		t.Fatal(err)
	}
	if channel, err := f.ExpireMessages(ctx); err != nil || channel != f.channel {
		t.Fatalf("expired %q, %v", channel, err)
	}
	f.rows(0)
}

func TestPollUnread(t *testing.T) {
	f := newPollFixture(t)
	ctx := t.Context()
	expect := func(want ...string) {
		t.Helper()
		if got, err := f.UnreadChannels(ctx, f.owner.ID); err != nil || !slices.Equal(got, want) {
			t.Fatalf("unread %v, %v, want %v", got, err, want)
		}
	}
	m := f.poll(f.channel)
	expect(f.channel)
	if _, err := f.MarkRead(ctx, f.owner.ID, f.channel, m.Sequence); err != nil {
		t.Fatal(err)
	}
	f.vote(f.join("other"), m, 0, true, true)
	expect()
	if _, err := f.ClosePoll(ctx, f.guest.ID, f.channel, m.ID); err != nil {
		t.Fatal(err)
	}
	expect()
}
