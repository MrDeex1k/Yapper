package main

import (
	"archive/tar"
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/json/v2"
	"errors"
	"io"
	"log/slog"
	"net/netip"
	"os"
	"slices"
	"strings"
	"testing"
	"uuid"

	"github.com/MrDeex1k/Yapper/server/internal/community"
	"github.com/MrDeex1k/Yapper/server/internal/objects"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

func archiveStore(t *testing.T) *community.Store {
	t.Helper()
	dsn := os.Getenv("TEST_DATABASE_URL")
	if dsn == "" || os.Getenv("TEST_S3_URL") == "" {
		t.Skip("TEST_DATABASE_URL and TEST_S3_URL are required")
	}
	config, err := pgxpool.ParseConfig(dsn)
	if err != nil {
		t.Fatal(err)
	}
	name := "archive_" + uuid.New().String()
	config.ConnConfig.RuntimeParams["search_path"] = pgx.Identifier{name}.Sanitize()
	pool, err := pgxpool.NewWithConfig(t.Context(), config)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(pool.Close)
	if _, err := pool.Exec(t.Context(), "CREATE SCHEMA "+pgx.Identifier{name}.Sanitize()); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		_, _ = pool.Exec(context.Background(), "DROP SCHEMA "+pgx.Identifier{name}.Sanitize()+" CASCADE")
	})
	store := &community.Store{Pool: pool}
	if err := store.Migrate(t.Context()); err != nil {
		t.Fatal(err)
	}
	return store
}

func archiveBucket(t *testing.T) *objects.Store {
	t.Helper()
	files, err := objects.New(objects.Config{
		Endpoint: os.Getenv("TEST_S3_URL"), Region: "us-east-1", Bucket: "archive-" + uuid.New().String(),
		AccessKey: os.Getenv("TEST_S3_ACCESS_KEY"), SecretKey: os.Getenv("TEST_S3_SECRET_KEY"),
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(files.Close)
	return files
}

func runArchive(t *testing.T, command string, in []byte, store *community.Store, files *objects.Store) ([]byte, error) {
	t.Helper()
	var out bytes.Buffer
	err := attachmentArchive(t.Context(), []string{command}, bytes.NewReader(in), &out, store, files)
	return out.Bytes(), err
}

func TestAttachmentArchive(t *testing.T) {
	store, source, target := archiveStore(t), archiveBucket(t), archiveBucket(t)
	ctx := t.Context()
	if err := store.Setup(ctx, "Test", "owner", func(context.Context) (string, error) { return "subject", nil }); err != nil {
		t.Fatal(err)
	}
	owner, err := store.AccountIdentity(ctx, "subject")
	if err != nil {
		t.Fatal(err)
	}
	invite, err := store.Invite(ctx, owner.ID, community.InvitationOptions{MaxUses: 1})
	if err != nil {
		t.Fatal(err)
	}
	guest, _, err := store.Guest(ctx, "friend", invite, netip.Addr{})
	if err != nil {
		t.Fatal(err)
	}
	upload := func(content string) string {
		file, _, err := store.ReserveAttachment(ctx, guest.ID, "notes.txt", int64(len(content)))
		if err != nil {
			t.Fatal(err)
		}
		if err := source.Put(ctx, file.ID, strings.NewReader(content), file.Size); err != nil {
			t.Fatal(err)
		}
		sum := sha256.Sum256([]byte(content))
		if _, err := store.FinishAttachment(ctx, file.ID, community.StoredFile{Size: file.Size, SHA256: sum[:], MediaType: "application/octet-stream"}); err != nil {
			t.Fatal(err)
		}
		return file.ID
	}
	notes, empty, lost, later := upload("notes"), upload(""), upload("lost"), upload("later")
	if err := source.Remove(ctx, lost); err != nil {
		t.Fatal(err)
	}
	list, err := runArchive(t, "list", nil, store, source)
	if err != nil {
		t.Fatal(err)
	}
	var listed []community.ArchivedAttachment
	if err := json.Unmarshal(list, &listed); err != nil || len(listed) != 4 {
		t.Fatalf("list: %s, %v", list, err)
	}
	var log bytes.Buffer
	previous := slog.Default()
	slog.SetDefault(slog.New(slog.NewTextHandler(&log, nil)))
	archive, err := runArchive(t, "export", list, store, source)
	slog.SetDefault(previous)
	if err != nil {
		t.Fatal(err)
	}
	if want := "count=1 first=" + lost + "\n"; !strings.HasSuffix(log.String(), want) {
		t.Fatalf("export log %q, want %q", log.String(), want)
	}
	var names []string
	for reader := tar.NewReader(bytes.NewReader(archive)); ; {
		entry, err := reader.Next()
		if errors.Is(err, io.EOF) {
			break
		}
		if err != nil {
			t.Fatal(err)
		}
		names = append(names, entry.Name)
	}
	want := []string{notes, empty, lost + missingSuffix, later}
	slices.Sort(want)
	if !slices.Equal(names, want) {
		t.Fatalf("archive holds %v, want %v", names, want)
	}

	// The database of an older dump does not know the last file.
	if _, err := runArchive(t, "import", nil, store, archiveBucket(t)); err == nil {
		t.Fatal("accepted an archive without any of the required files")
	}
	if err := store.DiscardAttachment(ctx, guest.ID, later); err != nil {
		t.Fatal(err)
	}
	if _, err := runArchive(t, "import", archive, store, target); err != nil {
		t.Fatal(err)
	}
	for id, content := range map[string]string{notes: "notes", empty: ""} {
		object, err := target.Open(ctx, id)
		if err != nil {
			t.Fatal(err)
		}
		got, err := io.ReadAll(object)
		_ = object.Close()
		if err != nil || string(got) != content {
			t.Fatalf("restored %q, %v", got, err)
		}
	}
	for _, id := range []string{lost, later} {
		if _, err := target.Open(ctx, id); !errors.Is(err, objects.ErrMissing) {
			t.Fatalf("unexpected restored file: %v", err)
		}
	}
	if _, err := runArchive(t, "import", archive, store, target); err == nil {
		t.Fatal("imported into a bucket that is in use")
	}
	if err := source.Put(ctx, notes, strings.NewReader("other"), 5); err != nil {
		t.Fatal(err)
	}
	if _, err := runArchive(t, "export", list, store, source); err == nil {
		t.Fatal("exported a changed file")
	}
	damaged := bytes.Replace(archive, []byte("notes"), []byte("other"), 1)
	if _, err := runArchive(t, "import", damaged, store, archiveBucket(t)); err == nil {
		t.Fatal("imported a damaged file")
	}
}
