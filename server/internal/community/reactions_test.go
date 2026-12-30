package community

import (
	"encoding/json/v2"
	"errors"
	"net/netip"
	"os"
	"slices"
	"strings"
	"testing"
	"uuid"
)

func TestReactionsMatchTheSharedList(t *testing.T) {
	data, err := os.ReadFile("../../../packages/api/reactions.json")
	if err != nil {
		t.Fatal(err)
	}
	var shared []struct {
		Emoji string `json:"emoji"`
	}
	if err := json.Unmarshal(data, &shared); err != nil {
		t.Fatal(err)
	}
	if !slices.EqualFunc(shared, reactionEmoji, func(s struct {
		Emoji string `json:"emoji"`
	}, emoji string) bool {
		return s.Emoji == emoji
	}) {
		t.Fatalf("shared list %v, server list %v", shared, reactionEmoji)
	}
}

// reactionSummary writes the reactions of a message as "👍 owner guest, 🎉 guest".
func reactionSummary(m Message) string {
	var parts []string
	for _, reaction := range m.Reactions {
		text := reaction.Emoji
		for _, who := range reaction.Participants {
			text += " " + who.Nickname
		}
		parts = append(parts, text)
	}
	return strings.Join(parts, ", ")
}

func TestReactions(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	if err := s.SetOpenAdmission(ctx, owner.ID, true); err != nil {
		t.Fatal(err)
	}
	guest, _, err := s.Guest(ctx, "guest", "", netip.Addr{})
	if err != nil {
		t.Fatal(err)
	}
	channel := channelNamed(t, s, "general").ID
	request := uuid.New().String()
	message, created, err := s.Send(ctx, owner.ID, channel, request, "hello", nil)
	if err != nil || created == nil || created.Reactions == nil || len(created.Reactions) != 0 {
		t.Fatalf("new message: %+v, %v", created, err)
	}
	set := func(actor, emoji string, active, changes bool) {
		t.Helper()
		changed, err := s.SetReaction(ctx, actor, channel, message.ID, emoji, active)
		if err != nil || changed != changes {
			t.Fatalf("%s active=%v: changed=%v, %v", emoji, active, changed, err)
		}
	}
	latest := func(after int64) []MessageChange {
		t.Helper()
		changes, err := s.MessageChanges(ctx, channel, after)
		if err != nil {
			t.Fatal(err)
		}
		return changes
	}
	set(guest.ID, "🎉", true, true)
	set(owner.ID, "👍", true, true)
	set(guest.ID, "👍", true, true)
	changes := latest(message.Revision)
	if len(changes) != 1 || reactionSummary(*changes[0].Message) != "🎉 guest, 👍 owner guest" {
		t.Fatalf("changes=%+v", changes)
	}
	set(guest.ID, "👍", true, false)
	set(owner.ID, "🎉", false, false)
	if again := latest(changes[0].Revision); len(again) != 0 {
		t.Fatalf("a repeated request changed %+v", again)
	}
	retry, created, err := s.Send(ctx, owner.ID, channel, request, "hello", nil)
	if err != nil || created != nil || len(retry.Reactions) != 2 {
		t.Fatalf("retried send: %+v, %v", retry, err)
	}

	// Reactions of other people do not get in the way of an edit that is under way.
	if changed, err := s.EditMessage(ctx, owner.ID, channel, message.ID, "edited", message.BodyRevision); err != nil || !changed {
		t.Fatalf("edit after reactions: %v, %v", changed, err)
	}
	if _, err := s.EditMessage(ctx, owner.ID, channel, message.ID, "late", message.BodyRevision); !errors.Is(err, ErrConflict) {
		t.Fatalf("stale edit: %v", err)
	}
	set(guest.ID, "🎉", false, true)
	page, err := s.HistoryPage(ctx, channel, HistoryCursor{})
	if err != nil || len(page.Messages) != 1 || page.Messages[0].BodyRevision != 1 || reactionSummary(page.Messages[0]) != "👍 owner guest" {
		t.Fatalf("page=%+v, %v", page, err)
	}

	if _, err := s.SetReaction(ctx, guest.ID, channel, uuid.New().String(), "👍", true); !errors.Is(err, ErrMessageGone) {
		t.Fatalf("unknown message: %v", err)
	}
	if _, err := s.Moderate(ctx, owner.ID, guest.ID, Ban, false); err != nil {
		t.Fatal(err)
	}
	if _, err := s.SetReaction(ctx, guest.ID, channel, message.ID, "👍", false); !errors.Is(err, ErrDenied) {
		t.Fatalf("banned participant: %v", err)
	}
	if _, err := s.ArchiveChannel(ctx, owner.ID, channel); err != nil {
		t.Fatal(err)
	}
	if _, err := s.SetReaction(ctx, owner.ID, channel, message.ID, "👍", false); !errors.Is(err, ErrArchived) {
		t.Fatalf("archived channel: %v", err)
	}
	if page, err = s.HistoryPage(ctx, channel, HistoryCursor{}); err != nil || reactionSummary(page.Messages[0]) != "👍 owner guest" {
		t.Fatalf("archived page=%+v, %v", page, err)
	}
	if _, err := s.DeleteMessage(ctx, owner.ID, channel, message.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := s.SetReaction(ctx, owner.ID, channel, message.ID, "👍", true); !errors.Is(err, ErrArchived) {
		t.Fatalf("deleted message in an archived channel: %v", err)
	}
	reactionCount(t, s, 0)
}

func reactionCount(t *testing.T, s *Store, want int) {
	t.Helper()
	var count int
	if err := s.Pool.QueryRow(t.Context(), "SELECT count(*) FROM reactions").Scan(&count); err != nil || count != want {
		t.Fatalf("%d reactions left, want %d, %v", count, want, err)
	}
}

func TestReactionsEndWithTheirMessage(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	general := channelNamed(t, s, "general").ID
	if err := s.SaveChannel(ctx, owner.ID, "", "extra", "text", ""); err != nil {
		t.Fatal(err)
	}
	extra := channelNamed(t, s, "extra").ID
	for _, channel := range []string{general, extra} {
		m, _, err := s.Send(ctx, owner.ID, channel, uuid.New().String(), "hello", nil)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := s.SetReaction(ctx, owner.ID, channel, m.ID, "❤️", true); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := s.DeleteChannel(ctx, owner.ID, extra); err != nil {
		t.Fatal(err)
	}
	for more := true; more; {
		var err error
		if more, err = s.PurgeDeletedChannels(ctx); err != nil {
			t.Fatal(err)
		}
	}
	reactionCount(t, s, 1)
	if err := s.SetMessageRetention(ctx, owner.ID, 1); err != nil {
		t.Fatal(err)
	}
	if _, err := s.Pool.Exec(ctx, "UPDATE messages SET created_at=now()-interval '2 days'"); err != nil {
		t.Fatal(err)
	}
	if expired, err := s.ExpireMessages(ctx); err != nil || expired != general {
		t.Fatalf("expired %q, %v", expired, err)
	}
	reactionCount(t, s, 0)
}
