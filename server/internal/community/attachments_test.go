package community

import (
	"errors"
	"net/netip"
	"reflect"
	"slices"
	"sync"
	"sync/atomic"
	"testing"
	"time"
	"uuid"
)

var storedPhoto = StoredFile{Size: 900, SHA256: digest("photo"), MediaType: "image/jpeg", Image: &AttachmentImage{Type: "image/jpeg", Width: 40, Height: 30}}

func member(t *testing.T, s *Store, owner Participant) Participant {
	t.Helper()
	token, err := s.Invite(t.Context(), owner.ID, InvitationOptions{MaxUses: 1})
	if err != nil {
		t.Fatal(err)
	}
	guest, _, err := s.Guest(t.Context(), "friend", token, netip.Addr{})
	if err != nil {
		t.Fatal(err)
	}
	return guest
}

func reserve(t *testing.T, s *Store, actor, name string, size int64) Attachment {
	t.Helper()
	file, _, err := s.ReserveAttachment(t.Context(), actor, name, size)
	if err != nil {
		t.Fatal(err)
	}
	return file
}

func upload(t *testing.T, s *Store, actor, name string) Attachment {
	t.Helper()
	file, err := s.FinishAttachment(t.Context(), reserve(t, s, actor, name, 1000).ID, storedPhoto)
	if err != nil {
		t.Fatal(err)
	}
	return file
}

func removable(t *testing.T, s *Store) []string {
	t.Helper()
	files, err := s.RemovableAttachments(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	var ids []string
	for _, file := range files {
		ids = append(ids, file.ID)
	}
	return ids
}

func usedSpace(t *testing.T, s *Store, owner Participant) int64 {
	t.Helper()
	storage, err := s.AttachmentStorage(t.Context(), owner.ID)
	if err != nil {
		t.Fatal(err)
	}
	return storage.UsedBytes
}

func TestAttachmentBelongsToItsMessage(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	guest, channel := member(t, s, owner), channelNamed(t, s, "general").ID
	photo, notes := upload(t, s, guest.ID, "photo.jpg"), upload(t, s, guest.ID, "notes.txt")
	if photo.Size != 900 || !reflect.DeepEqual(photo.Image, storedPhoto.Image) || usedSpace(t, s, owner) != 1800 {
		t.Fatalf("finished file: %+v", photo)
	}
	if _, _, err := s.ReadableAttachment(ctx, owner.ID, photo.ID); !errors.Is(err, ErrAttachmentGone) {
		t.Fatalf("an unsent file is visible to others: %v", err)
	}
	if _, _, err := s.ReadableAttachment(ctx, guest.ID, photo.ID); err != nil {
		t.Fatal(err)
	}
	if _, _, err := s.Send(ctx, owner.ID, channel, uuid.New().String(), "", []string{photo.ID}); !errors.Is(err, ErrAttachmentGone) {
		t.Fatalf("someone else's file sent: %v", err)
	}

	request, order := uuid.New().String(), []string{notes.ID, photo.ID}
	message, created, err := s.Send(ctx, guest.ID, channel, request, "", order)
	if err != nil || created == nil {
		t.Fatal(created, err)
	}
	if !slices.EqualFunc(created.Attachments, order, func(a Attachment, id string) bool { return a.ID == id }) {
		t.Fatalf("order: %+v", created.Attachments)
	}
	retry, created, err := s.Send(ctx, guest.ID, channel, request, "", order)
	if err != nil || created != nil || !reflect.DeepEqual(retry, message) {
		t.Fatalf("retry: %+v, %v, %v", retry, created, err)
	}
	for _, files := range [][]string{nil, {photo.ID, notes.ID}, {notes.ID}} {
		if _, _, err := s.Send(ctx, guest.ID, channel, request, "", files); !errors.Is(err, ErrConflict) {
			t.Errorf("same request with files %v: %v", files, err)
		}
	}
	if _, _, err := s.Send(ctx, guest.ID, channel, uuid.New().String(), "again", []string{photo.ID}); !errors.Is(err, ErrAttachmentGone) {
		t.Fatalf("a sent file was reused: %v", err)
	}
	history, err := s.History(ctx, channel, 0)
	if err != nil || len(history) != 1 || !reflect.DeepEqual(history[0].Attachments, message.Attachments) {
		t.Fatalf("a failed send left a message: %+v, %v", history, err)
	}

	if _, mediaType, err := s.ReadableAttachment(ctx, owner.ID, photo.ID); err != nil || mediaType != "image/jpeg" {
		t.Fatalf("sent file: %q, %v", mediaType, err)
	}
	if err := s.DiscardAttachment(ctx, guest.ID, photo.ID); err != nil {
		t.Fatal(err)
	}
	if ids := removable(t, s); len(ids) != 0 {
		t.Fatalf("a sent file was discarded: %v", ids)
	}
	if _, err := s.DeleteMessage(ctx, guest.ID, channel, message.ID); err != nil {
		t.Fatal(err)
	}
	if _, _, err := s.ReadableAttachment(ctx, guest.ID, photo.ID); !errors.Is(err, ErrAttachmentGone) {
		t.Fatalf("file of a deleted message: %v", err)
	}
	ids := removable(t, s)
	if len(ids) != 2 || usedSpace(t, s, owner) != 1800 {
		t.Fatalf("removable=%v: space is free only after the objects are gone", ids)
	}
	if err := s.ForgetAttachments(ctx, ids); err != nil {
		t.Fatal(err)
	}
	if used := usedSpace(t, s, owner); used != 0 || len(removable(t, s)) != 0 {
		t.Fatalf("used=%d after cleanup", used)
	}
}

func TestEditKeepsMessageWithFiles(t *testing.T) {
	s, owner := configuredStore(t)
	channel := channelNamed(t, s, "general").ID
	plain, _, err := s.Send(t.Context(), owner.ID, channel, uuid.New().String(), "text", nil)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.EditMessage(t.Context(), owner.ID, channel, plain.ID, "", plain.BodyRevision); !errors.Is(err, ErrEmptyMessage) {
		t.Fatalf("empty message: %v", err)
	}
	file := upload(t, s, owner.ID, "photo.jpg")
	captioned, _, err := s.Send(t.Context(), owner.ID, channel, uuid.New().String(), "caption", []string{file.ID})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.EditMessage(t.Context(), owner.ID, channel, captioned.ID, "", captioned.BodyRevision); err != nil {
		t.Fatal(err)
	}
	history, err := s.History(t.Context(), channel, 0)
	if err != nil || len(history) != 2 || history[1].Body != "" || len(history[1].Attachments) != 1 {
		t.Fatalf("history=%+v, %v", history, err)
	}
}

func TestAttachmentsLeaveWithRetentionAndChannel(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	if err := s.SaveChannel(ctx, owner.ID, "", "photos", "text", ""); err != nil {
		t.Fatal(err)
	}
	general, photos := channelNamed(t, s, "general").ID, channelNamed(t, s, "photos").ID
	expiring, dropped := upload(t, s, owner.ID, "old.jpg"), upload(t, s, owner.ID, "dropped.jpg")
	old, _, err := s.Send(ctx, owner.ID, general, uuid.New().String(), "", []string{expiring.ID})
	if err != nil {
		t.Fatal(err)
	}
	if _, _, err := s.Send(ctx, owner.ID, photos, uuid.New().String(), "", []string{dropped.ID}); err != nil {
		t.Fatal(err)
	}
	if _, err := s.Pool.Exec(ctx, "UPDATE messages SET created_at=now()-interval '3 days' WHERE id=$1", old.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := s.Pool.Exec(ctx, "UPDATE installation SET message_retention_days=1"); err != nil {
		t.Fatal(err)
	}
	if _, err := s.ExpireMessages(ctx); err != nil {
		t.Fatal(err)
	}
	if ids := removable(t, s); !slices.Equal(ids, []string{expiring.ID}) {
		t.Fatalf("after retention: %v", ids)
	}
	if _, err := s.DeleteChannel(ctx, owner.ID, photos); err != nil {
		t.Fatal(err)
	}
	if _, _, err := s.ReadableAttachment(ctx, owner.ID, dropped.ID); !errors.Is(err, ErrAttachmentGone) {
		t.Fatalf("file of a deleted channel: %v", err)
	}
	for more := true; more; {
		var err error
		if more, err = s.PurgeDeletedChannels(ctx); err != nil {
			t.Fatal(err)
		}
	}
	if ids := removable(t, s); len(ids) != 2 || !slices.Contains(ids, dropped.ID) {
		t.Fatalf("after the channel purge: %v", ids)
	}
}

func TestUnsentAttachmentsAreGivenUp(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	first := reserve(t, s, owner.ID, "0", 1)
	for range maxUnsentAttachments - 1 {
		reserve(t, s, owner.ID, "file", 1)
	}
	if ids := removable(t, s); len(ids) != 0 {
		t.Fatalf("given up too early: %v", ids)
	}
	if _, replaced, err := s.ReserveAttachment(ctx, owner.ID, "file", 1); err != nil || !replaced {
		t.Fatalf("replaced=%t, %v", replaced, err)
	}
	if ids := removable(t, s); !slices.Equal(ids, []string{first.ID}) {
		t.Fatalf("given up: %v, want %s", ids, first.ID)
	}
	if _, err := s.FinishAttachment(ctx, first.ID, storedPhoto); !errors.Is(err, ErrAttachmentGone) {
		t.Fatalf("a discarded file finished: %v", err)
	}
	if _, err := s.Pool.Exec(ctx, "UPDATE attachments SET created_at=now()-interval '25 hours'"); err != nil {
		t.Fatal(err)
	}
	if ids := removable(t, s); len(ids) != maxUnsentAttachments+1 {
		t.Fatalf("abandoned files kept: %v", ids)
	}
}

func TestFullStorageCommitsEvictionAndCountsPendingRemoval(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	if _, err := s.SetAttachmentLimit(ctx, owner.ID, maxUnsentAttachments); err != nil {
		t.Fatal(err)
	}
	for range maxUnsentAttachments {
		reserve(t, s, owner.ID, "file", 1)
	}
	if _, replaced, err := s.ReserveAttachment(ctx, owner.ID, "new", 1); !replaced || !errors.Is(err, ErrStorageFull) {
		t.Fatalf("replaced=%t, %v", replaced, err)
	}
	ids := removable(t, s)
	if len(ids) != 1 {
		t.Fatalf("pending removals: %v", ids)
	}
	if err := s.RetryAttachment(ctx, ids[0]); err != nil || len(removable(t, s)) != 0 {
		t.Fatalf("failed deletion not deferred: %v", err)
	}
	if usage, err := s.AttachmentStorage(ctx, owner.ID); err != nil || usage.UsedBytes != maxUnsentAttachments {
		t.Fatalf("pending object uncharged: %+v, %v", usage, err)
	}
	if err := s.ForgetAttachments(ctx, ids); err != nil {
		t.Fatal(err)
	}
	reserve(t, s, owner.ID, "new", 1)
	if drift, err := s.RepairAttachmentUsage(ctx); err != nil || drift != 0 {
		t.Fatalf("drift %d, %v", drift, err)
	}
}

func TestAttachmentUsageIsRepaired(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	reserve(t, s, owner.ID, "kept", 100)
	for _, drift := range []int64{-60, 7} {
		if _, err := s.Pool.Exec(ctx, "UPDATE attachment_usage SET used_bytes=used_bytes+$1", drift); err != nil {
			t.Fatal(err)
		}
		// A reservation that has not been committed must be neither lost nor counted twice.
		tx, err := s.Pool.Begin(ctx)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := tx.Exec(ctx, "INSERT INTO attachments(id,uploader_id,name,size) VALUES($1,$2,'open',10)", uuid.New().String(), owner.ID); err != nil {
			t.Fatal(err)
		}
		var repaired int64
		var repairErr error
		var group sync.WaitGroup
		group.Go(func() { repaired, repairErr = s.RepairAttachmentUsage(ctx) })
		for waiting := false; !waiting; time.Sleep(10 * time.Millisecond) {
			if err := s.Pool.QueryRow(ctx, `SELECT EXISTS(SELECT FROM pg_stat_activity
				WHERE wait_event_type='Lock' AND $1=ANY(pg_blocking_pids(pid)))`, tx.Conn().PgConn().PID()).Scan(&waiting); err != nil {
				t.Fatal(err)
			}
		}
		if err := tx.Commit(ctx); err != nil {
			t.Fatal(err)
		}
		group.Wait()
		if repairErr != nil || repaired != drift {
			t.Fatalf("repaired %d, want %d: %v", repaired, drift, repairErr)
		}
		if again, err := s.RepairAttachmentUsage(ctx); err != nil || again != 0 {
			t.Fatalf("still off by %d, %v", again, err)
		}
	}
	if usage, err := s.AttachmentStorage(ctx, owner.ID); err != nil || usage.UsedBytes != 120 {
		t.Fatalf("usage %+v, %v", usage, err)
	}
}

func TestAttachmentSpaceIsBounded(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	guest := member(t, s, owner)
	if _, err := s.SetAttachmentLimit(ctx, guest.ID, 1); !errors.Is(err, ErrDenied) {
		t.Fatalf("guest changed the limit: %v", err)
	}
	if storage, err := s.AttachmentStorage(ctx, owner.ID); err != nil || storage != (AttachmentStorage{LimitBytes: 5 << 30}) {
		t.Fatalf("default storage: %+v, %v", storage, err)
	}
	if _, err := s.SetAttachmentLimit(ctx, owner.ID, 3000); err != nil {
		t.Fatal(err)
	}
	var accepted atomic.Int32
	var group sync.WaitGroup
	for i := range 8 {
		group.Go(func() {
			actor := []string{owner.ID, guest.ID}[i%2]
			if _, _, err := s.ReserveAttachment(ctx, actor, "file", 1000); err == nil {
				accepted.Add(1)
			} else if !errors.Is(err, ErrStorageFull) {
				t.Error(err)
			}
		})
	}
	group.Wait()
	if accepted.Load() != 3 {
		t.Fatalf("accepted %d files, want 3", accepted.Load())
	}
	if _, _, err := s.Send(ctx, guest.ID, channelNamed(t, s, "general").ID, uuid.New().String(), "chat works", nil); err != nil {
		t.Fatal(err)
	}
	if storage, err := s.SetAttachmentLimit(ctx, owner.ID, 0); err != nil || storage != (AttachmentStorage{UsedBytes: 3000}) {
		t.Fatalf("storage: %+v, %v", storage, err)
	}
	if _, _, err := s.ReserveAttachment(ctx, owner.ID, "empty", 0); !errors.Is(err, ErrStorageFull) {
		t.Fatalf("uploads are off: %v", err)
	}
}
