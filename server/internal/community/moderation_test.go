package community

import (
	"context"
	"errors"
	"fmt"
	"net/netip"
	"slices"
	"testing"
	"time"
)

func TestModerationRolesAndSharedIP(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	ip := netip.MustParseAddr("192.0.2.9")
	otherIP := netip.MustParseAddr("2001:db8::1")
	if err := s.SetOpenAdmission(ctx, owner.ID, true); err != nil {
		t.Fatal(err)
	}
	target, targetKey, err := s.Guest(ctx, "target", "", ip)
	if err != nil {
		t.Fatal(err)
	}
	neighbor, neighborKey, err := s.Guest(ctx, "neighbor", "", ip)
	if err != nil {
		t.Fatal(err)
	}
	// Upgrade a database with existing account and guest identities.
	if _, err := s.Pool.Exec(ctx, `DROP TABLE moderation_audit,ip_blocks;
		ALTER TABLE participants DROP COLUMN kick_generation, DROP COLUMN mic_muted, DROP COLUMN last_ip;
		ALTER TABLE media_sessions DROP COLUMN client_ip`); err != nil {
		t.Fatal(err)
	}
	if err := upgradeUnversioned(t, s); err != nil {
		t.Fatal(err)
	}
	restored, err := s.GuestIdentity(ctx, targetKey, ip)
	if err != nil || restored.ID != target.ID || restored.MicMuted || restored.KickGeneration != 0 {
		t.Fatalf("guest after migration: %+v %v", restored, err)
	}
	provision := func(context.Context) (string, error) { return "staff-subject", nil }
	if _, err := s.ProvisionModerator(ctx, target.ID, "staff", func(context.Context) (string, error) {
		t.Fatal("unauthorized actor reached AUTH")
		return "", nil
	}); !errors.Is(err, ErrDenied) {
		t.Fatalf("guest provision: %v", err)
	}
	if account, err := s.ProvisionModerator(ctx, owner.ID, "staff", provision); err != nil || account.Role != "moderator" || account.Banned {
		t.Fatalf("new moderator: %+v %v", account, err)
	}
	mod, err := s.AccountIdentity(ctx, "staff-subject")
	if err != nil || mod.Role != "moderator" {
		t.Fatalf("moderator binding: %+v %v", mod, err)
	}
	if _, err := s.Moderate(ctx, mod.ID, owner.ID, Ban, false); !errors.Is(err, ErrDenied) {
		t.Fatalf("moderator targeted owner: %v", err)
	}
	if _, err := s.Moderate(ctx, mod.ID, target.ID, GrantModerator, false); !errors.Is(err, ErrDenied) {
		t.Fatalf("moderator assigned a role: %v", err)
	}
	replaced := []string{}
	replace := func(_ context.Context, subject string) error { replaced = append(replaced, subject); return nil }
	for name, attempt := range map[string][2]string{
		"moderator actor": {mod.ID, mod.ID}, "guest target": {owner.ID, target.ID}, "owner target": {owner.ID, owner.ID},
	} {
		if err := s.ResetPassword(ctx, attempt[0], attempt[1], replace); !errors.Is(err, ErrDenied) || len(replaced) != 0 {
			t.Fatalf("%s: %v %v", name, err, replaced)
		}
	}
	resets := func() []string {
		t.Helper()
		events, err := s.Audit(ctx, owner.ID)
		if err != nil {
			t.Fatal(err)
		}
		outcomes := []string{}
		for _, event := range events {
			if event.Action == "reset_password" && event.TargetID == mod.ID && event.ActorID == owner.ID {
				outcomes = append(outcomes, event.Outcome)
			}
		}
		return outcomes
	}
	lost := errors.New("AUTH answer lost")
	refused := fmt.Errorf("%w: AUTH refused", ErrNotApplied)
	for _, failure := range []error{lost, refused} {
		if err := s.ResetPassword(ctx, owner.ID, mod.ID, func(context.Context, string) error { return failure }); !errors.Is(err, failure) {
			t.Fatalf("failed reset: %v", err)
		}
	}
	leaving, leave := context.WithCancel(ctx)
	if err := s.ResetPassword(leaving, owner.ID, mod.ID, func(ctx context.Context, subject string) error {
		if got := resets(); len(got) != 3 || got[0] != "unknown" {
			t.Errorf("AUTH was asked before the attempt was recorded: %v", got)
		}
		// A disconnecting owner must not interrupt the reset or its record.
		leave()
		if err := ctx.Err(); err != nil {
			t.Errorf("reset canceled with its request: %v", err)
		}
		return replace(ctx, subject)
	}); err != nil || len(replaced) != 1 || replaced[0] != "staff-subject" {
		t.Fatalf("reset: %v %v", err, replaced)
	}
	if got := resets(); !slices.Equal(got, []string{"", "failed", "unknown"}) {
		t.Fatalf("audited resets: %q", got)
	}
	observed := time.Now().Add(time.Minute)
	if err := s.RecordGuestAddress(ctx, target, ip, observed); err != nil {
		t.Fatal(err)
	}
	if err := s.RecordGuestAddress(ctx, target, otherIP, observed.Add(-time.Second)); err != nil {
		t.Fatal(err)
	}
	var lastIP netip.Addr
	if err := s.Pool.QueryRow(ctx, "SELECT last_ip FROM participants WHERE id=$1", target.ID).Scan(&lastIP); err != nil || lastIP != ip {
		t.Fatalf("older request replaced the most recently verified address: %v %v", lastIP, err)
	}
	if _, err := s.Moderate(ctx, owner.ID, target.ID, GrantModerator, false); !errors.Is(err, ErrDenied) {
		t.Fatalf("guest promoted without account: %v", err)
	}
	catalog, err := s.Catalog(ctx)
	if err != nil {
		t.Fatal(err)
	}
	var voice string
	for _, channel := range catalog.Channels {
		if channel.Kind == "voice" {
			voice = channel.ID
		}
	}
	remove := func(context.Context, MediaSession) error { return nil }
	session, err := s.StartVoice(ctx, neighbor, voice, "", "", "", ip, remove)
	if err != nil {
		t.Fatal(err)
	}
	revoked, err := s.Moderate(ctx, mod.ID, target.ID, Ban, true)
	if err != nil || len(revoked) != 1 || revoked[0].Identity != session.Identity {
		t.Fatalf("shared IP voice revocation: %+v %v", revoked, err)
	}
	if _, err := s.VoiceSession(ctx, session.Identity); !errors.Is(err, ErrDenied) {
		t.Fatalf("blocked IP could retain its grant: %v", err)
	}
	if _, err := s.GuestIdentity(ctx, neighborKey, ip); !errors.Is(err, ErrIPBlocked) {
		t.Fatalf("shared IP accepted credential: %v", err)
	}
	if err := s.RecordGuestAddress(ctx, neighbor, ip, observed.Add(time.Second)); !errors.Is(err, ErrIPBlocked) {
		t.Fatalf("existing guest recorded a blocked address: %v", err)
	}
	if err := s.CheckEventAccess(ctx, neighbor, ip); !errors.Is(err, ErrIPBlocked) {
		t.Fatalf("existing event stream at a blocked address stayed authorized: %v", err)
	}
	if err := s.CheckEventAccess(ctx, target, ip); !errors.Is(err, ErrBanned) {
		t.Fatalf("event stream lost participant ban precedence: %v", err)
	}
	if _, _, err := s.Guest(ctx, "new", "", ip); !errors.Is(err, ErrIPBlocked) {
		t.Fatalf("shared IP admitted fresh guest: %v", err)
	}
	if still, err := s.GuestIdentity(ctx, neighborKey, otherIP); err != nil || still.ID != neighbor.ID {
		t.Fatalf("unbanned identity at another address: %v", err)
	}
	if _, err := s.GuestIdentity(ctx, targetKey, otherIP); !errors.Is(err, ErrBanned) {
		t.Fatalf("identity ban did not follow guest: %v", err)
	}
	if _, err := s.Moderate(ctx, owner.ID, mod.ID, RevokeModerator, false); err != nil {
		t.Fatal(err)
	}
	if account, err := s.ProvisionModerator(ctx, owner.ID, "staff", provision); err != nil || account.Role != "participant" || account.Banned {
		t.Fatalf("demoted account retry: %+v %v", account, err)
	}
	after, err := s.AccountIdentity(ctx, "staff-subject")
	if err != nil || after.ID != mod.ID || after.Role != "participant" {
		t.Fatalf("retry granted revoked role: %+v %v", after, err)
	}
	if _, err := s.Moderate(ctx, mod.ID, target.ID, Unban, false); !errors.Is(err, ErrDenied) {
		t.Fatalf("demoted account moderated using an existing identity: %v", err)
	}
	if _, err := s.Moderate(ctx, owner.ID, target.ID, Unban, false); err != nil {
		t.Fatal(err)
	}
	if _, err := s.GuestIdentity(ctx, targetKey, ip); err != nil {
		t.Fatalf("unban did not remove associated IP block: %v", err)
	}
	audit, err := s.Audit(ctx, owner.ID)
	if err != nil || len(audit) != 7 || audit[2].Action != "ban" || !audit[2].IPBlocked || audit[2].TargetID != target.ID || audit[2].ActorID != mod.ID {
		t.Fatalf("audit trail: %+v %v", audit, err)
	}
	if _, err := s.Moderate(ctx, owner.ID, mod.ID, Ban, false); err != nil {
		t.Fatal(err)
	}
	if account, err := s.ProvisionModerator(ctx, owner.ID, "staff", provision); err != nil || account.Role != "participant" || !account.Banned {
		t.Fatalf("banned account retry: %+v %v", account, err)
	}
}

func TestVoiceRemovalIsScopedAndRoleDirectoryIsOwnerOnly(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	if err := s.SetOpenAdmission(ctx, owner.ID, true); err != nil {
		t.Fatal(err)
	}
	guest, key, err := s.Guest(ctx, "duplicate", "", netip.Addr{})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.ProvisionModerator(ctx, owner.ID, "duplicate", func(context.Context) (string, error) {
		return "staff-for-voice-removal", nil
	}); err != nil {
		t.Fatal(err)
	}
	mod, err := s.AccountIdentity(ctx, "staff-for-voice-removal")
	if err != nil {
		t.Fatal(err)
	}
	filter := MemberFilter{RoleCandidates: true, Search: "dup", Role: "moderator"}
	if _, err := s.Members(ctx, mod.ID, filter); !errors.Is(err, ErrDenied) {
		t.Fatalf("moderator queried role candidates: %v", err)
	}
	if page, err := s.Members(ctx, owner.ID, filter); err != nil || len(page.Members) != 1 || page.Members[0].ID != mod.ID {
		t.Fatalf("role candidates: %+v, %v", page, err)
	}
	if err := s.SaveChannel(ctx, mod.ID, "", "Second voice", "voice", ""); err != nil {
		t.Fatal(err)
	}
	catalog, err := s.Catalog(ctx)
	if err != nil {
		t.Fatal(err)
	}
	var rooms []string
	for _, channel := range catalog.Channels {
		if channel.Kind == "voice" {
			rooms = append(rooms, channel.ID)
		}
	}
	if len(rooms) != 2 {
		t.Fatalf("voice rooms: %v", rooms)
	}
	clean := func(context.Context, MediaSession) error { return nil }
	original, err := s.StartVoice(ctx, guest, rooms[0], "", "", "", netip.Addr{}, clean)
	if err != nil {
		t.Fatal(err)
	}
	removed, err := s.RemoveFromVoice(ctx, mod.ID, guest.ID, rooms[0], original.Identity)
	if err != nil || len(removed) != 1 || removed[0].Identity != original.Identity {
		t.Fatalf("removed grants: %+v, %v", removed, err)
	}
	if _, err := s.VoiceSession(ctx, original.Identity); !errors.Is(err, ErrDenied) {
		t.Fatalf("removed grant was still valid: %v", err)
	}
	if current, err := s.GuestIdentity(ctx, key, netip.Addr{}); err != nil || current.KickGeneration != guest.KickGeneration {
		t.Fatalf("voice removal changed the chat session: %+v, %v", current, err)
	}
	next, err := s.StartVoice(ctx, guest, rooms[1], "", "", "", netip.Addr{}, clean)
	if err != nil {
		t.Fatal(err)
	}
	if removed, err := s.RemoveFromVoice(ctx, mod.ID, guest.ID, rooms[0], original.Identity); err != nil || len(removed) != 0 {
		t.Fatalf("stale removal: %+v, %v", removed, err)
	}
	if _, err := s.VoiceSession(ctx, next.Identity); err != nil {
		t.Fatalf("replacement grant was removed: %v", err)
	}
	// Losing to a removal after the join committed is a conflict, because clients repeat denials.
	_, err = s.StartVoice(ctx, guest, rooms[0], "", "", "", netip.Addr{}, func(ctx context.Context, _ MediaSession) error {
		sessions, err := s.AllVoiceSessions(ctx)
		if err != nil || len(sessions) != 1 {
			t.Fatalf("committed join: %+v, %v", sessions, err)
		}
		_, err = s.RemoveFromVoice(ctx, mod.ID, guest.ID, rooms[0], sessions[0].Identity)
		return err
	})
	if !errors.Is(err, ErrConflict) {
		t.Fatalf("join overtaken by a removal: %v", err)
	}
	if _, err := s.Moderate(ctx, owner.ID, mod.ID, RevokeModerator, false); err != nil {
		t.Fatal(err)
	}
	if err := s.SaveChannel(ctx, mod.ID, "", "Denied", "voice", ""); !errors.Is(err, ErrDenied) {
		t.Fatalf("demoted moderator retained catalog access: %v", err)
	}
}
