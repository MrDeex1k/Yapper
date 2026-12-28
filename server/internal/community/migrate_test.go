package community

import (
	"bytes"
	"errors"
	"log/slog"
	"net/netip"
	"strings"
	"testing"
	"testing/fstest"
	"time"

	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"
)

// upgradeUnversioned migrates a database as a release without numbered migrations left it.
func upgradeUnversioned(t *testing.T, s *Store) error {
	t.Helper()
	if _, err := s.Pool.Exec(t.Context(), `DROP INDEX messages_search; DROP FUNCTION search_text(text) CASCADE;
 DROP TABLE schema_migrations,channel_purges,channel_reads,attachments,reactions;
		DROP FUNCTION track_attachment_usage();
		DROP TABLE attachment_usage;
		ALTER TABLE messages DROP COLUMN body_revision;
		ALTER TABLE installation DROP COLUMN attachment_limit_bytes;
		ALTER TABLE participants DROP COLUMN reads_from;
		DROP INDEX messages_channel_live;
		ALTER TABLE messages ADD CONSTRAINT messages_channel_id_fkey FOREIGN KEY(channel_id) REFERENCES channels(id)`); err != nil {
		t.Fatal(err)
	}
	return s.Migrate(t.Context())
}

func TestMigrateRunsOnceAndRefusesNewerSchema(t *testing.T) {
	s := testStore(t)
	ctx := t.Context()
	migrations, err := loadMigrations(migrationFiles)
	if err != nil {
		t.Fatal(err)
	}
	if err := s.Migrate(ctx); err != nil {
		t.Fatalf("repeated migration: %v", err)
	}
	var applied int
	if err := s.Pool.QueryRow(ctx, "SELECT count(*) FROM schema_migrations").Scan(&applied); err != nil || applied != len(migrations) {
		t.Fatalf("applied %d of %d: %v", applied, len(migrations), err)
	}
	if _, err := s.Pool.Exec(ctx, "INSERT INTO schema_migrations(version) VALUES($1)", len(migrations)+1); err != nil {
		t.Fatal(err)
	}
	if err := s.Migrate(ctx); !errors.Is(err, ErrNewerSchema) {
		t.Fatalf("newer schema: %v", err)
	}
}

func TestUsageMigrationCountsExistingAttachments(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	reserve(t, s, owner.ID, "first", 40)
	removed := reserve(t, s, owner.ID, "second", 2).ID
	if err := s.DiscardAttachment(ctx, owner.ID, removed); err != nil {
		t.Fatal(err)
	}
	// Return to the schema of version 5, which had attachments but no counter.
	if _, err := s.Pool.Exec(ctx, `DROP INDEX messages_search,attachments_search; DROP FUNCTION search_text(text);
 DROP TRIGGER attachment_usage_change ON attachments;
		DROP FUNCTION track_attachment_usage();
		DROP TABLE attachment_usage;
		DROP INDEX attachments_pending_cleanup;
		DELETE FROM schema_migrations WHERE version>=6`); err != nil {
		t.Fatal(err)
	}
	if err := s.Migrate(ctx); err != nil {
		t.Fatal(err)
	}
	used := func(want int64) {
		t.Helper()
		if usage, err := s.AttachmentStorage(ctx, owner.ID); err != nil || usage.UsedBytes != want {
			t.Fatalf("usage %+v, want %d bytes: %v", usage, want, err)
		}
	}
	// An object that waits for removal still takes space.
	used(42)
	reserve(t, s, owner.ID, "third", 100)
	used(142)
	if err := s.ForgetAttachments(ctx, []string{removed}); err != nil {
		t.Fatal(err)
	}
	used(140)
}

func TestLoadMigrationsRejectsGaps(t *testing.T) {
	for _, names := range [][]string{{"0002_second.sql"}, {"0001_first.sql", "0003_third.sql"}, {"0001_first.sql", "0001_again.sql"}, {"first.sql"}} {
		files := fstest.MapFS{}
		for _, name := range names {
			files["migrations/"+name] = &fstest.MapFile{}
		}
		if _, err := loadMigrations(files); err == nil {
			t.Errorf("accepted %v", names)
		}
	}
}

func TestPoolLimitsStatementsAndLogsSlowOnes(t *testing.T) {
	config := testStore(t).Pool.Config()
	config.ConnConfig.RuntimeParams["statement_timeout"] = "150ms"
	ConfigurePool(config)
	if got := config.ConnConfig.RuntimeParams; got["statement_timeout"] != "150ms" || got["lock_timeout"] == "" || got["idle_in_transaction_session_timeout"] == "" {
		t.Fatalf("limits: %v", got)
	}
	var log bytes.Buffer
	config.ConnConfig.Tracer = slowQueries{threshold: 100 * time.Millisecond, log: slog.New(slog.NewTextHandler(&log, nil))}
	pool, err := pgxpool.NewWithConfig(t.Context(), config)
	if err != nil {
		t.Fatal(err)
	}
	defer pool.Close()
	if _, err := pool.Exec(t.Context(), "SELECT 1"); err != nil || log.Len() != 0 {
		t.Fatalf("fast query: %v, log %q", err, log.String())
	}
	_, err = pool.Exec(t.Context(), "SELECT pg_sleep(5),\n $1::text", "secret argument")
	if problem, ok := errors.AsType[*pgconn.PgError](err); !ok || problem.Code != "57014" {
		t.Fatalf("unbounded statement: %v", err)
	}
	if text := log.String(); !strings.Contains(text, "SELECT pg_sleep(5), $1::text") || !strings.Contains(text, "failed=true") || strings.Contains(text, "secret") {
		t.Fatalf("slow query log: %q", text)
	}
}

func TestGuestIdentityWritesOnlyNewObservations(t *testing.T) {
	s, owner := configuredStore(t)
	ctx := t.Context()
	if err := s.SetOpenAdmission(ctx, owner.ID, true); err != nil {
		t.Fatal(err)
	}
	home, away := netip.MustParseAddr("192.0.2.1"), netip.MustParseAddr("192.0.2.2")
	guest, secret, err := s.Guest(ctx, "guest", "", home)
	if err != nil {
		t.Fatal(err)
	}
	type row struct {
		version string
		address netip.Addr
	}
	recognize := func(address netip.Addr) row {
		t.Helper()
		if p, err := s.GuestIdentity(ctx, secret, address); err != nil || p != guest {
			t.Fatalf("guest at %v: %+v, %v", address, p, err)
		}
		var r row
		if err := s.Pool.QueryRow(ctx, "SELECT xmin::text,last_ip FROM participants WHERE id=$1", guest.ID).Scan(&r.version, &r.address); err != nil {
			t.Fatal(err)
		}
		return r
	}
	first := recognize(home)
	if again := recognize(home); again != first {
		t.Fatalf("a repeated request wrote the participant: %v, %v", first, again)
	}
	if moved := recognize(away); moved.address != away {
		t.Fatalf("new address not recorded: %v", moved)
	}
	if _, err := s.Pool.Exec(ctx, "UPDATE participants SET last_ip_observed_at=now()-interval '1 hour' WHERE id=$1", guest.ID); err != nil {
		t.Fatal(err)
	}
	stale := recognize(away)
	if fresh := recognize(away); fresh != stale {
		t.Fatal("the refreshed observation was written twice")
	}
	var age time.Duration
	if err := s.Pool.QueryRow(ctx, "SELECT now()-last_ip_observed_at FROM participants WHERE id=$1", guest.ID).Scan(&age); err != nil || age > time.Minute {
		t.Fatalf("old observation kept: %v, %v", age, err)
	}
}
