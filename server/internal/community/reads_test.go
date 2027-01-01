package community

import (
	"errors"
	"net/netip"
	"slices"
	"testing"
	"uuid"
)

func TestReadPositionIsSharedByAllDevices(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	if err := s.SetOpenAdmission(ctx, owner.ID, true); err != nil {
		t.Fatal(err)
	}
	channels, err := s.Channels(ctx)
	if err != nil {
		t.Fatal(err)
	}
	channel := channels[slices.IndexFunc(channels, func(c Channel) bool { return c.Kind == "text" })].ID
	send := func(author string) Message {
		t.Helper()
		message, _, err := s.Send(ctx, author, channel, uuid.New().String(), "hello", nil)
		if err != nil {
			t.Fatal(err)
		}
		return message
	}
	expect := func(participant string, want ...string) {
		t.Helper()
		if got, err := s.UnreadChannels(ctx, participant); err != nil || !slices.Equal(got, want) {
			t.Fatalf("unread %v, %v, want %v", got, err, want)
		}
	}
	old := send(owner.ID)
	guest, _, err := s.Guest(ctx, "reader", "", netip.Addr{})
	if err != nil {
		t.Fatal(err)
	}
	expect(guest.ID) // The history from before joining counts as read.
	first := send(owner.ID)
	expect(guest.ID, channel)
	expect(owner.ID)
	second := send(owner.ID)

	for _, step := range []struct{ sequence, position int64 }{
		{first.Sequence, first.Sequence},
		{old.Sequence, 0},
		{first.Sequence, 0},
		{second.Sequence + 1000, second.Sequence},
	} {
		if position, err := s.MarkRead(ctx, guest.ID, channel, step.sequence); err != nil || position != step.position {
			t.Fatalf("read to %d: %d, %v, want %d", step.sequence, position, err, step.position)
		}
	}
	expect(guest.ID)
	send(guest.ID)
	expect(guest.ID)
	expect(owner.ID, channel)
	send(owner.ID)
	expect(guest.ID, channel)

	if _, err := s.MarkRead(ctx, guest.ID, uuid.New().String(), 1); !errors.Is(err, ErrDenied) {
		t.Fatalf("unknown channel: %v", err)
	}
	// A deleted channel takes its positions with it.
	if _, err := s.DeleteChannel(ctx, owner.ID, channel); err != nil {
		t.Fatal(err)
	}
	expect(guest.ID)
}

func TestIdentityCleanupKeepsEveryoneWhoMayReturnOrLeftTraces(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	if err := s.SetOpenAdmission(ctx, owner.ID, true); err != nil {
		t.Fatal(err)
	}
	guest := func(name string, days int) Participant {
		t.Helper()
		p, _, err := s.Guest(ctx, name, "", netip.Addr{})
		if err != nil {
			t.Fatal(err)
		}
		if _, err := s.Pool.Exec(ctx, `UPDATE participants SET created_at=now()-interval '900 days',
			last_ip_observed_at=now()-make_interval(days => $2) WHERE id=$1`, p.ID, days); err != nil {
			t.Fatal(err)
		}
		return p
	}
	gone := guest("gone", 401)
	recent := guest("recent", 399)
	author := guest("author", 800)
	banned := guest("banned", 800)
	reactor := guest("reactor", 800)
	voter := guest("voter", 800)
	channels, err := s.Channels(ctx)
	if err != nil {
		t.Fatal(err)
	}
	text := channels[slices.IndexFunc(channels, func(c Channel) bool { return c.Kind == "text" })].ID
	hello, _, err := s.Send(ctx, author.ID, text, uuid.New().String(), "hello", nil)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.SetReaction(ctx, reactor.ID, text, hello.ID, "👍", true); err != nil {
		t.Fatal(err)
	}
	poll, _, err := s.SendPoll(ctx, author.ID, text, uuid.New().String(), "Question", []string{"yes", "no"})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.SetVote(ctx, voter.ID, text, poll.ID, 1, true); err != nil {
		t.Fatal(err)
	}
	if _, err := s.Pool.Exec(ctx, "UPDATE participants SET banned=true WHERE id=$1", banned.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := s.Pool.Exec(ctx, "UPDATE participants SET created_at=now()-interval '900 days' WHERE id=$1", owner.ID); err != nil {
		t.Fatal(err)
	}
	if removed, more, err := s.RemoveInactiveGuests(ctx); err != nil || removed != 1 || more {
		t.Fatalf("removed %d, more %v, %v", removed, more, err)
	}
	for _, p := range []Participant{owner, recent, author, reactor, voter, banned, gone} {
		var exists bool
		if err := s.Pool.QueryRow(ctx, "SELECT EXISTS(SELECT FROM participants WHERE id=$1)", p.ID).Scan(&exists); err != nil {
			t.Fatal(err)
		}
		if exists != (p.ID != gone.ID) {
			t.Errorf("%s exists=%v", p.Nickname, exists)
		}
	}

	invite := func(change string) string {
		t.Helper()
		invitation, err := s.CreateInvitation(ctx, owner.ID, InvitationOptions{MaxUses: 1})
		if err != nil {
			t.Fatal(err)
		}
		if _, err := s.Pool.Exec(ctx, "UPDATE invitations SET "+change+" WHERE id=$1", invitation.ID); err != nil {
			t.Fatal(err)
		}
		return invitation.ID
	}
	kept := []string{
		invite("created_at=now()-interval '90 days'"),
		invite("created_at=now()-interval '90 days', expires_at=now()-interval '29 days'"),
		invite("remaining=0"),
		invite("revoked=true"),
	}
	invite("expires_at=now()-interval '31 days'")
	invite("remaining=0, created_at=now()-interval '31 days'")
	invite("revoked=true, created_at=now()-interval '31 days'")
	if removed, err := s.RemoveEndedInvitations(ctx); err != nil || removed != 3 {
		t.Fatalf("removed %d invitations, %v", removed, err)
	}
	left, err := s.Invitations(ctx, owner.ID)
	if err != nil || len(left) != len(kept) {
		t.Fatalf("left %v, %v", left, err)
	}
	for _, invitation := range left {
		if !slices.Contains(kept, invitation.ID) {
			t.Errorf("unexpected invitation %s", invitation.ID)
		}
	}
}
