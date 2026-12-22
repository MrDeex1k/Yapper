package community

import (
	"context"
	"embed"
	"errors"
	"fmt"
	"io/fs"
	"strconv"
	"strings"

	"github.com/jackc/pgx/v5"
)

//go:embed migrations/*.sql
var migrationFiles embed.FS

// ErrNewerSchema protects a database that a later release already changed.
var ErrNewerSchema = errors.New("database schema is newer than this release")

type migration struct {
	version int
	name    string
	sql     string
}

// loadMigrations returns the numbered files in order. Versions start at 1 and have no gaps.
func loadMigrations(files fs.FS) ([]migration, error) {
	entries, err := fs.ReadDir(files, "migrations")
	if err != nil {
		return nil, err
	}
	result := make([]migration, 0, len(entries))
	for i, entry := range entries {
		number, _, found := strings.Cut(entry.Name(), "_")
		version, err := strconv.Atoi(number)
		if !found || err != nil || version != i+1 {
			return nil, fmt.Errorf("unexpected migration %q at position %d", entry.Name(), i+1)
		}
		content, err := fs.ReadFile(files, "migrations/"+entry.Name())
		if err != nil {
			return nil, err
		}
		result = append(result, migration{version, entry.Name(), string(content)})
	}
	return result, nil
}

// Migrate applies the missing migrations in one transaction, so a failed update
// leaves the previous schema in place. A database from before numbered migrations
// starts with the idempotent baseline.
func (s *Store) Migrate(ctx context.Context) error {
	migrations, err := loadMigrations(migrationFiles)
	if err != nil {
		return err
	}
	return pgx.BeginFunc(ctx, s.Pool, func(tx pgx.Tx) error {
		// Building an index may take longer than any request is allowed to.
		if _, err := tx.Exec(ctx, "SET LOCAL statement_timeout=0; SET LOCAL lock_timeout='1min'"); err != nil {
			return err
		}
		if _, err := tx.Exec(ctx, "SELECT pg_advisory_xact_lock(743212)"); err != nil {
			return err
		}
		if _, err := tx.Exec(ctx, `CREATE TABLE IF NOT EXISTS schema_migrations(
			version integer PRIMARY KEY,
			applied_at timestamptz NOT NULL DEFAULT now()
		)`); err != nil {
			return err
		}
		var current int
		if err := tx.QueryRow(ctx, "SELECT COALESCE(max(version),0) FROM schema_migrations").Scan(&current); err != nil {
			return err
		}
		if current > len(migrations) {
			return fmt.Errorf("%w: version %d, supported %d", ErrNewerSchema, current, len(migrations))
		}
		for _, m := range migrations[current:] {
			if _, err := tx.Exec(ctx, m.sql); err != nil {
				return fmt.Errorf("migration %s: %w", m.name, err)
			}
			if _, err := tx.Exec(ctx, "INSERT INTO schema_migrations(version) VALUES($1)", m.version); err != nil {
				return err
			}
		}
		return nil
	})
}
