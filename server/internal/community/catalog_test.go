package community

import (
	"context"
	"errors"
	"net/netip"
	"slices"
	"testing"
	"uuid"
)

func TestCatalogPreservesHistoryAndRevokesArchivedVoice(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	before, err := s.Catalog(ctx)
	if err != nil {
		t.Fatal(err)
	}
	var text, voice Channel
	for _, ch := range before.Channels {
		switch ch.Kind {
		case "text":
			text = ch
		case "voice":
			voice = ch
		}
	}
	message, _, err := s.Send(ctx, owner.ID, text.ID, uuid.New().String(), "before migration", nil)
	if err != nil {
		t.Fatal(err)
	}
	// Put the populated channels into their previous schema shape before reapplying.
	if _, err := s.Pool.Exec(ctx, "ALTER TABLE channels DROP COLUMN category_id, DROP COLUMN archived; DROP TABLE categories"); err != nil {
		t.Fatal(err)
	}
	if err := upgradeUnversioned(t, s); err != nil {
		t.Fatal(err)
	}
	after, err := s.Catalog(ctx)
	if err != nil || len(after.Categories) != 0 || len(after.Channels) != 2 || after.Channels[0] != before.Channels[0] || after.Channels[1] != before.Channels[1] {
		t.Fatalf("catalog after migration: %+v, %v", after, err)
	}
	if err := s.SetOpenAdmission(ctx, owner.ID, true); err != nil {
		t.Fatal(err)
	}
	guest, _, err := s.Guest(ctx, "friend", "", netip.Addr{})
	if err != nil {
		t.Fatal(err)
	}
	if err := s.SaveChannel(ctx, guest.ID, "", "denied", "text", ""); !errors.Is(err, ErrDenied) {
		t.Fatalf("guest create: %v", err)
	}
	for _, name := range []string{"Social", "Games", "Work"} {
		if err := s.SaveCategory(ctx, owner.ID, "", name); err != nil {
			t.Fatal(err)
		}
	}
	after, err = s.Catalog(ctx)
	if err != nil || len(after.Categories) != 3 {
		t.Fatalf("categories: %+v, %v", after.Categories, err)
	}
	missing := uuid.New().String()
	if err := s.MoveCategory(ctx, owner.ID, missing, -1); !errors.Is(err, ErrDenied) {
		t.Fatalf("missing category move: %v", err)
	}
	if err := s.MoveChannel(ctx, owner.ID, missing, -1); !errors.Is(err, ErrDenied) {
		t.Fatalf("missing channel move: %v", err)
	}
	category := after.Categories[2].ID
	if err := s.MoveCategory(ctx, owner.ID, category, -1); err != nil {
		t.Fatal(err)
	}
	if err := s.SaveCategory(ctx, owner.ID, category, "Projects"); err != nil {
		t.Fatal(err)
	}
	if err := s.SaveChannel(ctx, owner.ID, text.ID, text.Name, "", category); err != nil {
		t.Fatal(err)
	}
	name := "updates"
	if err := s.PatchChannel(ctx, owner.ID, text.ID, &name, nil); err != nil {
		t.Fatal(err)
	}
	if err := s.SaveChannel(ctx, owner.ID, "", "lobby", "text", category); err != nil {
		t.Fatal(err)
	}
	if err := s.MoveChannel(ctx, owner.ID, text.ID, 1); err != nil {
		t.Fatal(err)
	}
	after, err = s.Catalog(ctx)
	if err != nil || len(after.Channels) != 3 || after.Categories[1].Name != "Projects" {
		t.Fatalf("updated catalog: %+v, %v", after, err)
	}
	var categorized []Channel
	for _, ch := range after.Channels {
		if ch.CategoryID == category {
			categorized = append(categorized, ch)
		}
	}
	if len(categorized) != 2 || categorized[0].Name != "lobby" || categorized[1].ID != text.ID || categorized[1].Name != "updates" {
		t.Fatalf("moved channels: %+v", categorized)
	}
	removal := func(context.Context, MediaSession) error { return nil }
	session, err := s.StartVoice(ctx, guest, voice.ID, "", "", "", netip.Addr{}, removal)
	if err != nil {
		t.Fatal(err)
	}
	for _, channel := range []Channel{text, voice} {
		if _, err := s.ArchiveChannel(ctx, owner.ID, channel.ID); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := s.VoiceSession(ctx, session.Identity); !errors.Is(err, ErrDenied) {
		t.Fatalf("archived session: %v", err)
	}
	if _, err := s.StartVoice(ctx, guest, voice.ID, "", "", "", netip.Addr{}, removal); !errors.Is(err, ErrArchived) {
		t.Fatalf("archived grant: %v", err)
	}
	if _, _, err := s.Send(ctx, owner.ID, text.ID, uuid.New().String(), "denied", nil); !errors.Is(err, ErrArchived) {
		t.Fatalf("archived send: %v", err)
	}
	history, err := s.History(ctx, text.ID, 0)
	if err != nil || len(history) != 1 || history[0].ID != message.ID {
		t.Fatalf("archived history: %+v, %v", history, err)
	}
}

func TestDeleteChannelPurgesHistoryAndRetainsPendingVoiceCleanup(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	channels, err := s.Channels(ctx)
	if err != nil || len(channels) != 2 {
		t.Fatalf("default channels: %+v, %v", channels, err)
	}
	text, voice := channels[0], channels[1]
	if text.Kind != "text" {
		text, voice = voice, text
	}
	if _, err := s.ProvisionModerator(ctx, owner.ID, "staff", func(context.Context) (string, error) {
		if held := s.Pool.Stat().AcquiredConns(); held != 0 {
			t.Errorf("%d database connections wait for AUTH", held)
		}
		return "moderator-subject", nil
	}); err != nil {
		t.Fatal(err)
	}
	moderator, err := s.AccountIdentity(ctx, "moderator-subject")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.DeleteChannel(ctx, moderator.ID, text.ID); !errors.Is(err, ErrDenied) {
		t.Fatalf("moderator channel deletion: %v", err)
	}
	message, _, err := s.Send(ctx, moderator.ID, text.ID, uuid.New().String(), "redacted message", nil)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.DeleteMessage(ctx, owner.ID, text.ID, message.ID); err != nil {
		t.Fatal(err)
	}
	if _, _, err := s.Send(ctx, owner.ID, text.ID, uuid.New().String(), "live message", nil); err != nil {
		t.Fatal(err)
	}
	if _, err := s.ArchiveChannel(ctx, owner.ID, text.ID); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		if _, err := s.DeleteChannel(ctx, owner.ID, text.ID); err != nil {
			t.Fatal(err)
		}
	}
	// Readers lose the channel at once, although its messages still wait for the purge.
	history, err := s.MessageChanges(ctx, text.ID, 0)
	if err != nil || len(history) != 0 {
		t.Fatalf("deleted channel changes: %+v, %v", history, err)
	}
	if page, err := s.HistoryPage(ctx, text.ID, HistoryCursor{}); err != nil || len(page.Messages) != 0 || page.Revision != 0 {
		t.Fatalf("deleted channel page: %+v, %v", page, err)
	}
	// One full batch and a remainder, next to a channel that must stay.
	if _, err := s.Pool.Exec(ctx, `INSERT INTO messages(id,channel_id,author_id,request_id,body,created_at)
		SELECT gen_random_uuid(),$1,$2,gen_random_uuid(),'old',now()-interval '10 days' FROM generate_series(1,$3)`,
		text.ID, owner.ID, purgeBatch); err != nil {
		t.Fatal(err)
	}
	if err := s.SaveChannel(ctx, owner.ID, "", "kept", "text", ""); err != nil {
		t.Fatal(err)
	}
	kept := channelNamed(t, s, "kept")
	if _, _, err := s.Send(ctx, owner.ID, kept.ID, uuid.New().String(), "kept message", nil); err != nil {
		t.Fatal(err)
	}
	if err := s.SetMessageRetention(ctx, owner.ID, 1); err != nil {
		t.Fatal(err)
	}
	if channel, err := s.ExpireMessages(ctx); err != nil || channel != "" {
		t.Fatalf("retention touched a deleted channel: %q, %v", channel, err)
	}
	for _, want := range []bool{true, true, false} {
		if more, err := s.PurgeDeletedChannels(ctx); err != nil || more != want {
			t.Fatalf("purge more=%v, want %v: %v", more, want, err)
		}
	}
	var left int
	if err := s.Pool.QueryRow(ctx, "SELECT count(*) FROM messages").Scan(&left); err != nil || left != 1 {
		t.Fatalf("messages after purge: %d, %v", left, err)
	}
	audit, err := s.Audit(ctx, owner.ID)
	if err != nil || len(audit) != 2 || audit[0].Action != "delete_message" || audit[0].MessageID != nil {
		t.Fatalf("retained moderation record: %+v, %v", audit, err)
	}
	if _, _, err := s.Send(ctx, owner.ID, text.ID, uuid.New().String(), "denied", nil); !errors.Is(err, ErrDenied) {
		t.Fatalf("deleted channel send: %v", err)
	}

	remove := func(context.Context, MediaSession) error { return nil }
	session, err := s.StartVoice(ctx, moderator, voice.ID, "", "", "", netip.Addr{}, remove)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.Pool.Exec(ctx, `ALTER TABLE media_removals
		ADD FOREIGN KEY (channel_id) REFERENCES channels(id),
		ADD FOREIGN KEY (participant_id) REFERENCES participants(id)`); err != nil {
		t.Fatal(err)
	}
	if _, err := s.Pool.Exec(ctx, "INSERT INTO media_removals VALUES('pending',$1,$2)", moderator.ID, voice.ID); err != nil {
		t.Fatal(err)
	}
	if err := upgradeUnversioned(t, s); err != nil {
		t.Fatal(err)
	}
	removals, err := s.DeleteChannel(ctx, owner.ID, voice.ID)
	if err != nil || len(removals) != 1 || removals[0].Identity != session.Identity {
		t.Fatalf("deleted voice grants: %+v, %v", removals, err)
	}
	pending, err := s.PendingVoiceRemovals(ctx)
	if err != nil || len(pending) != 2 || !slices.ContainsFunc(pending, func(removal MediaSession) bool {
		return removal.Identity == "pending" && removal.ChannelID == voice.ID
	}) {
		t.Fatalf("durable voice cleanup: %+v, %v", pending, err)
	}
	if _, err := s.VoiceSession(ctx, session.Identity); !errors.Is(err, ErrDenied) {
		t.Fatalf("deleted voice session: %v", err)
	}
	if channels, err := s.Channels(ctx); err != nil || len(channels) != 1 || channels[0].ID != kept.ID {
		t.Fatalf("catalog after deletions: %+v, %v", channels, err)
	}
}

func channelNamed(t *testing.T, s *Store, name string) Channel {
	t.Helper()
	channels, err := s.Channels(t.Context())
	index := slices.IndexFunc(channels, func(c Channel) bool { return c.Name == name })
	if err != nil || index < 0 {
		t.Fatalf("channel %q: %+v, %v", name, channels, err)
	}
	return channels[index]
}
