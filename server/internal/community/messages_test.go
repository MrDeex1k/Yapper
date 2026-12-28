package community

import (
	"context"
	"errors"
	"net/netip"
	"slices"
	"testing"
	"uuid"
)

func TestMessageLifecycle(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	channels, err := s.Channels(ctx)
	if err != nil {
		t.Fatal(err)
	}
	channel := channels[slices.IndexFunc(channels, func(c Channel) bool { return c.Kind == "text" })].ID
	if err := s.SetOpenAdmission(ctx, owner.ID, true); err != nil {
		t.Fatal(err)
	}
	author, _, err := s.Guest(ctx, "author", "", netip.Addr{})
	if err != nil {
		t.Fatal(err)
	}
	guest, _, err := s.Guest(ctx, "guest", "", netip.Addr{})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.ProvisionModerator(ctx, owner.ID, "moderator", func(context.Context) (string, error) {
		return "moderator-message-test", nil
	}); err != nil {
		t.Fatal(err)
	}
	mod, err := s.AccountIdentity(ctx, "moderator-message-test")
	if err != nil {
		t.Fatal(err)
	}
	legacyID, requestID := uuid.New().String(), uuid.New().String()
	// Upgrade a populated Stage 2 table with all existing message identifiers.
	if _, err := s.Pool.Exec(ctx, `ALTER TABLE messages DROP COLUMN original_body_hash,DROP COLUMN edited_at,DROP COLUMN revision;
		ALTER TABLE messages ALTER COLUMN body SET NOT NULL`); err != nil {
		t.Fatal(err)
	}
	if _, err := s.Pool.Exec(ctx, "INSERT INTO messages(id,channel_id,author_id,request_id,body) VALUES($1,$2,$3,$4,'original')",
		legacyID, channel, author.ID, requestID); err != nil {
		t.Fatal(err)
	}
	if err := upgradeUnversioned(t, s); err != nil {
		t.Fatal(err)
	}
	initial, err := s.HistoryPage(ctx, channel, HistoryCursor{})
	if err != nil || len(initial.Messages) != 1 || initial.Revision != 0 || initial.Messages[0].ID != legacyID {
		t.Fatalf("legacy page: %+v, %v", initial, err)
	}
	if _, err := s.EditMessage(ctx, mod.ID, channel, legacyID, "moderator edit", 0); !errors.Is(err, ErrDenied) {
		t.Fatalf("moderator edit: %v", err)
	}
	if _, err := s.DeleteMessage(ctx, guest.ID, channel, legacyID); !errors.Is(err, ErrDenied) {
		t.Fatalf("guest deletion: %v", err)
	}
	if changed, err := s.EditMessage(ctx, author.ID, channel, legacyID, "edited", 0); err != nil || !changed {
		t.Fatalf("author edit=%v: %v", changed, err)
	}
	if _, err := s.EditMessage(ctx, author.ID, channel, legacyID, "stale edit", 0); !errors.Is(err, ErrConflict) {
		t.Fatalf("stale edit: %v", err)
	}
	current, created, err := s.Send(ctx, author.ID, channel, requestID, "original", nil)
	if err != nil || created != nil || current.ID != legacyID || current.Body != "edited" || current.EditedAt == nil {
		t.Fatalf("retry original send after edit: %+v %v %v", current, created, err)
	}
	if _, _, err := s.Send(ctx, author.ID, channel, requestID, "edited", nil); !errors.Is(err, ErrConflict) {
		t.Fatalf("changed delivery retry accepted: %v", err)
	}
	delta, err := s.MessageChanges(ctx, channel, initial.Revision)
	if err != nil || len(delta) != 1 || delta[0].Message == nil || delta[0].Message.Body != "edited" {
		t.Fatalf("edit reconciliation: %+v, %v", delta, err)
	}
	if changed, err := s.DeleteMessage(ctx, mod.ID, channel, legacyID); err != nil || !changed {
		t.Fatalf("moderator deletion: %v %v", changed, err)
	}
	if changed, err := s.DeleteMessage(ctx, mod.ID, channel, legacyID); err != nil || changed {
		t.Fatalf("deletion retry: %v %v", changed, err)
	}
	if _, _, err := s.Send(ctx, author.ID, channel, requestID, "original", nil); !errors.Is(err, ErrMessageGone) {
		t.Fatalf("deleted send was resurrected: %v", err)
	}
	delta, err = s.MessageChanges(ctx, channel, current.Revision)
	if err != nil || len(delta) != 1 || delta[0].ID != legacyID || delta[0].Message != nil {
		t.Fatalf("deletion reconciliation: %+v, %v", delta, err)
	}
	var redacted bool
	if err := s.Pool.QueryRow(ctx, "SELECT body IS NULL AND original_body_hash IS NULL AND edited_at IS NULL FROM messages WHERE id=$1", legacyID).Scan(&redacted); err != nil || !redacted {
		t.Fatalf("body or edit metadata survived erasure: %v %v", redacted, err)
	}
	audit, err := s.Audit(ctx, mod.ID)
	if err != nil || len(audit) != 2 || audit[0].Action != "delete_message" || audit[0].MessageID == nil || *audit[0].MessageID != legacyID {
		t.Fatalf("deletion audit: %+v %v", audit, err)
	}

	for range pageSize + 7 {
		if _, _, err := s.Send(ctx, author.ID, channel, uuid.New().String(), "history", nil); err != nil {
			t.Fatal(err)
		}
	}
	newest, err := s.HistoryPage(ctx, channel, HistoryCursor{})
	if err != nil || len(newest.Messages) != pageSize || newest.Before == 0 {
		t.Fatalf("initial history page: %d %d %v", len(newest.Messages), newest.Before, err)
	}
	if _, _, err := s.Send(ctx, author.ID, channel, uuid.New().String(), "new arrival", nil); err != nil {
		t.Fatal(err)
	}
	older, err := s.HistoryPage(ctx, channel, HistoryCursor{Before: newest.Before})
	if err != nil || len(older.Messages) != 7 || older.Before != 0 || older.Messages[6].Sequence >= newest.Before {
		t.Fatalf("older page while send committed: %+v %v", older, err)
	}
	changes, err := s.MessageChanges(ctx, channel, newest.Revision)
	if err != nil || len(changes) != 1 || changes[0].Message == nil || changes[0].Message.Body != "new arrival" {
		t.Fatalf("new arrival reconciliation: %+v %v", changes, err)
	}

	if _, err := s.Pool.Exec(ctx, "UPDATE messages SET created_at=now()-interval '2 days' WHERE id=$1", older.Messages[0].ID); err != nil {
		t.Fatal(err)
	}
	if _, err := s.Moderate(ctx, owner.ID, author.ID, Ban, false); err != nil {
		t.Fatal(err)
	}
	if _, _, err := s.Send(ctx, author.ID, channel, older.Messages[0].RequestID, older.Messages[0].Body, nil); !errors.Is(err, ErrDenied) {
		t.Fatalf("banned author replay: %v", err)
	}
	if _, err := s.Moderate(ctx, owner.ID, author.ID, Unban, false); err != nil {
		t.Fatal(err)
	}
	if _, err := s.ArchiveChannel(ctx, owner.ID, channel); err != nil {
		t.Fatal(err)
	}
	if _, _, err := s.Send(ctx, author.ID, channel, older.Messages[0].RequestID, older.Messages[0].Body, nil); !errors.Is(err, ErrArchived) {
		t.Fatalf("archived message replay: %v", err)
	}
	if _, err := s.EditMessage(ctx, author.ID, channel, older.Messages[0].ID, "archive edit", older.Messages[0].BodyRevision); !errors.Is(err, ErrArchived) {
		t.Fatalf("archive edit: %v", err)
	}
	if _, err := s.DeleteMessage(ctx, guest.ID, channel, newest.Messages[0].ID); !errors.Is(err, ErrDenied) {
		t.Fatalf("unauthorized archive deletion: %v", err)
	}
	if changed, err := s.DeleteMessage(ctx, mod.ID, channel, newest.Messages[0].ID); err != nil || !changed {
		t.Fatalf("authorized archive deletion: %v %v", changed, err)
	}
	if expired, err := s.ExpireMessages(ctx); err != nil || expired != "" {
		t.Fatalf("default retention erased history: %s %v", expired, err)
	}
	if err := s.SetMessageRetention(ctx, mod.ID, 1); !errors.Is(err, ErrDenied) {
		t.Fatalf("moderator changed installation retention: %v", err)
	}
	if err := s.SetMessageRetention(ctx, owner.ID, 1); err != nil {
		t.Fatal(err)
	}
	if expired, err := s.ExpireMessages(ctx); err != nil || expired != channel {
		t.Fatalf("retained archive cleanup: %s %v", expired, err)
	}
	history, err := s.History(ctx, channel, 0)
	if err != nil || len(history) != pageSize+6 || history[0].ID == older.Messages[0].ID {
		t.Fatalf("history after retention: %d %v", len(history), err)
	}
}

func historyFixture(t *testing.T) (*Store, Participant, string, []Message) {
	t.Helper()
	s, p, c := searchFixture(t)
	messages := make([]Message, 0, 120)
	for range 120 {
		messages = append(messages, searchSend(t, s, p, c, "history"))
	}
	return s, p, c, messages
}
func TestHistoryAround(t *testing.T) {
	s, p, c, m := historyFixture(t)
	for _, tc := range []struct {
		target, start, end int
		older, newer       bool
	}{{60, 35, 85, true, true}, {0, 0, 25, false, true}, {119, 94, 120, true, false}} {
		page, err := s.HistoryPage(t.Context(), c, HistoryCursor{Around: m[tc.target].Sequence})
		if err != nil {
			t.Fatal(err)
		}
		if !slices.EqualFunc(page.Messages, m[tc.start:tc.end], func(a, b Message) bool { return a.ID == b.ID }) {
			t.Fatalf("around target=%d got=%d", tc.target, len(page.Messages))
		}
		if (page.Before != 0) != tc.older || (page.After != 0) != tc.newer || page.Before != 0 && page.Before != page.Messages[0].Sequence || page.After != 0 && page.After != page.Messages[len(page.Messages)-1].Sequence {
			t.Fatalf("wrong cursors: %+v", page)
		}
	}
	if _, err := s.DeleteMessage(t.Context(), p.ID, c, m[60].ID); err != nil {
		t.Fatal(err)
	}
	page, err := s.HistoryPage(t.Context(), c, HistoryCursor{Around: m[60].Sequence})
	if err != nil {
		t.Fatal(err)
	}
	want := append(slices.Clone(m[35:60]), m[61:86]...)
	if !slices.EqualFunc(page.Messages, want, func(a, b Message) bool { return a.ID == b.ID }) {
		t.Fatal("deleted target lost neighbours")
	}
	if _, err := s.Pool.Exec(t.Context(), "DELETE FROM channels WHERE id=$1", c); err != nil {
		t.Fatal(err)
	}
	for _, cursor := range []HistoryCursor{{Around: m[60].Sequence}, {After: m[60].Sequence}, {Before: m[60].Sequence}} {
		page, err := s.HistoryPage(t.Context(), c, cursor)
		if err != nil || len(page.Messages) != 0 || page.Before != 0 || page.After != 0 || page.Revision != 0 {
			t.Fatalf("deleted channel: %+v %v", page, err)
		}
	}
}
func TestHistoryAfter(t *testing.T) {
	s, _, c, m := historyFixture(t)
	newest, err := s.HistoryPage(t.Context(), c, HistoryCursor{})
	if err != nil || newest.After != 0 || len(newest.Messages) != 50 {
		t.Fatalf("newest: %+v %v", newest, err)
	}
	var got []Message
	cursor := m[0].Sequence
	for {
		page, err := s.HistoryPage(t.Context(), c, HistoryCursor{After: cursor})
		if err != nil {
			t.Fatal(err)
		}
		got = append(got, page.Messages...)
		if page.After == 0 {
			break
		}
		if page.After <= cursor {
			t.Fatal("cursor did not progress")
		}
		cursor = page.After
	}
	if !slices.EqualFunc(got, m[1:], func(a, b Message) bool { return a.ID == b.ID }) {
		t.Fatalf("gaps or repeats: %d", len(got))
	}
	older, err := s.HistoryPage(t.Context(), c, HistoryCursor{Before: m[60].Sequence})
	if err != nil || older.After != m[59].Sequence || older.Before != m[10].Sequence {
		t.Fatalf("older page: %+v %v", older, err)
	}
}

func TestHistoryRejectsInvalidCursorBeforeDatabase(t *testing.T) {
	s := &Store{}
	for _, cursor := range []HistoryCursor{{Before: 1, After: 2}, {Around: 1, After: 2}, {Around: 1, Before: 2}, {Before: -1}, {After: -1}, {Around: -1}} {
		if _, err := s.HistoryPage(t.Context(), "", cursor); !errors.Is(err, ErrInvalidCursor) {
			t.Fatalf("invalid cursor accepted: %v", err)
		}
	}
}
