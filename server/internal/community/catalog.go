package community

import (
	"context"
	"errors"
	"uuid"

	"github.com/jackc/pgx/v5"
)

type Category struct {
	ID   string `json:"id"`
	Name string `json:"name"`
}
type Catalog struct {
	Categories []Category `json:"categories"`
	Channels   []Channel  `json:"channels"`
}

func (s *Store) Catalog(ctx context.Context) (Catalog, error) {
	tx, err := s.Pool.BeginTx(ctx, pgx.TxOptions{IsoLevel: pgx.RepeatableRead, AccessMode: pgx.ReadOnly})
	if err != nil {
		return Catalog{}, err
	}
	defer tx.Rollback(ctx)
	rows, err := tx.Query(ctx, "SELECT id::text,name FROM categories ORDER BY position,id")
	if err != nil {
		return Catalog{}, err
	}
	categories, err := pgx.AppendRows([]Category{}, rows, pgx.RowToStructByPos[Category])
	if err != nil {
		return Catalog{}, err
	}
	channels, err := channels(ctx, tx)
	return Catalog{Categories: categories, Channels: channels}, err
}

type rowQuerier interface {
	Query(context.Context, string, ...any) (pgx.Rows, error)
}

func (s *Store) Channels(ctx context.Context) ([]Channel, error) {
	return channels(ctx, s.Pool)
}

func channels(ctx context.Context, db rowQuerier) ([]Channel, error) {
	rows, err := db.Query(ctx, `SELECT id::text,name,kind,COALESCE(category_id::text,''),archived
		FROM channels ORDER BY position,id`)
	if err != nil {
		return nil, err
	}
	return pgx.AppendRows([]Channel{}, rows, pgx.RowToStructByPos[Channel])
}

// Catalog writes share the installation lock so relative moves and appends are atomic.
func (s *Store) editCatalog(ctx context.Context, actor string, ownerOnly bool, edit func(pgx.Tx) error) error {
	return pgx.BeginFunc(ctx, s.Pool, func(tx pgx.Tx) error {
		role, err := staff(ctx, tx, actor)
		if err != nil {
			return err
		}
		if ownerOnly && role != "owner" {
			return ErrDenied
		}
		if _, err := tx.Exec(ctx, "SELECT singleton FROM installation WHERE singleton FOR UPDATE"); err != nil {
			return err
		}
		return edit(tx)
	})
}

func (s *Store) SaveCategory(ctx context.Context, actor, id, name string) error {
	return s.editCatalog(ctx, actor, false, func(tx pgx.Tx) error {
		if id == "" {
			_, err := tx.Exec(ctx, "INSERT INTO categories(id,name,position) SELECT $1,$2,COALESCE(max(position)+1,0) FROM categories", uuid.New().String(), name)
			return err
		}
		tag, err := tx.Exec(ctx, "UPDATE categories SET name=$2 WHERE id=$1", id, name)
		if err == nil && tag.RowsAffected() == 0 {
			err = ErrDenied
		}
		return err
	})
}

func (s *Store) SaveChannel(ctx context.Context, actor, id, name, kind, category string) error {
	return s.editCatalog(ctx, actor, false, func(tx pgx.Tx) error {
		return saveChannel(ctx, tx, id, name, kind, category)
	})
}

// PatchChannel applies supplied fields to the catalog state under the write lock.
func (s *Store) PatchChannel(ctx context.Context, actor, id string, name, category *string) error {
	return s.editCatalog(ctx, actor, false, func(tx pgx.Tx) error {
		var currentName, currentCategory string
		err := tx.QueryRow(ctx, "SELECT name,COALESCE(category_id::text,'') FROM channels WHERE id=$1", id).Scan(&currentName, &currentCategory)
		if errors.Is(err, pgx.ErrNoRows) {
			return ErrDenied
		}
		if err != nil {
			return err
		}
		if name != nil {
			currentName = *name
		}
		if category != nil {
			currentCategory = *category
		}
		return saveChannel(ctx, tx, id, currentName, "", currentCategory)
	})
}

func saveChannel(ctx context.Context, tx pgx.Tx, id, name, kind, category string) error {
	if category != "" {
		var exists bool
		if err := tx.QueryRow(ctx, "SELECT EXISTS(SELECT FROM categories WHERE id=$1)", category).Scan(&exists); err != nil {
			return err
		}
		if !exists {
			return ErrDenied
		}
	}
	if id == "" {
		_, err := tx.Exec(ctx, `INSERT INTO channels(id,name,kind,category_id,position)
			SELECT $1,$2,$3,NULLIF($4,'')::uuid,COALESCE(max(position)+1,0) FROM channels
			WHERE kind=$3 AND category_id IS NOT DISTINCT FROM NULLIF($4,'')::uuid`, uuid.New().String(), name, kind, category)
		return err
	}
	tag, err := tx.Exec(ctx, `UPDATE channels c SET name=$2,category_id=NULLIF($3,'')::uuid,
		position=CASE WHEN category_id IS NOT DISTINCT FROM NULLIF($3,'')::uuid THEN position ELSE
		 (SELECT COALESCE(max(peer.position)+1,0) FROM channels peer WHERE peer.kind=c.kind
		  AND peer.category_id IS NOT DISTINCT FROM NULLIF($3,'')::uuid) END WHERE id=$1`, id, name, category)
	if err == nil && tag.RowsAffected() == 0 {
		err = ErrDenied
	}
	return err
}

func (s *Store) MoveCategory(ctx context.Context, actor, id string, direction int) error {
	return s.editCatalog(ctx, actor, false, func(tx pgx.Tx) error {
		var exists bool
		if err := tx.QueryRow(ctx, "SELECT EXISTS(SELECT FROM categories WHERE id=$1)", id).Scan(&exists); err != nil {
			return err
		}
		if !exists {
			return ErrDenied
		}

		_, err := tx.Exec(ctx, `WITH ordered AS (
			SELECT id, row_number() OVER (ORDER BY position,id) AS rank FROM categories
		), selected AS (SELECT rank FROM ordered WHERE id=$1)
		UPDATE categories c SET position=CASE WHEN o.rank=selected.rank THEN peer.position ELSE target.position END
		FROM ordered o,selected,categories target,categories peer
		 WHERE c.id=o.id AND target.id=$1 AND o.rank IN (selected.rank,selected.rank+$2)
		 AND peer.id=(SELECT id FROM ordered WHERE rank=selected.rank+$2)`, id, direction)
		return err
	})
}

func (s *Store) MoveChannel(ctx context.Context, actor, id string, direction int) error {
	return s.editCatalog(ctx, actor, false, func(tx pgx.Tx) error {
		var exists bool
		if err := tx.QueryRow(ctx, "SELECT EXISTS(SELECT FROM channels WHERE id=$1)", id).Scan(&exists); err != nil {
			return err
		}
		if !exists {
			return ErrDenied
		}

		_, err := tx.Exec(ctx, `WITH ordered AS (
			SELECT c.id, row_number() OVER (ORDER BY c.position,c.id) AS rank FROM channels c JOIN channels target
			 ON target.id=$1 AND c.kind=target.kind AND c.category_id IS NOT DISTINCT FROM target.category_id
		), selected AS (SELECT rank FROM ordered WHERE id=$1)
		UPDATE channels c SET position=CASE WHEN o.rank=selected.rank THEN peer.position ELSE target.position END
		FROM ordered o,selected,channels target,channels peer
		 WHERE c.id=o.id AND target.id=$1 AND o.rank IN (selected.rank,selected.rank+$2)
		 AND peer.id=(SELECT id FROM ordered WHERE rank=selected.rank+$2)`, id, direction)
		return err
	})
}

func (s *Store) ArchiveChannel(ctx context.Context, actor, id string) ([]MediaSession, error) {
	var sessions []MediaSession
	err := s.editCatalog(ctx, actor, false, func(tx pgx.Tx) error {
		var kind string
		err := tx.QueryRow(ctx, "UPDATE channels SET archived=true WHERE id=$1 RETURNING kind", id).Scan(&kind)
		if errors.Is(err, pgx.ErrNoRows) {
			return ErrDenied
		}
		if err != nil || kind != "voice" {
			return err
		}
		rows, err := tx.Query(ctx, `UPDATE media_sessions SET revoked=true WHERE channel_id=$1
			RETURNING participant_id::text,identity,channel_id::text`, id)
		if err != nil {
			return err
		}
		sessions, err = collectChannelSessions(rows)
		return err
	})
	return sessions, err
}

// DeleteChannel hides the channel at once. It durably queues the purge of its messages
// and any remaining voice removals.
func (s *Store) DeleteChannel(ctx context.Context, actor, id string) ([]MediaSession, error) {
	var removals []MediaSession
	err := s.editCatalog(ctx, actor, true, func(tx pgx.Tx) error {
		var kind string
		err := tx.QueryRow(ctx, "SELECT kind FROM channels WHERE id=$1 FOR UPDATE", id).Scan(&kind)
		if errors.Is(err, pgx.ErrNoRows) {
			return nil // An owner can retry after an uncertain response.
		}
		if err != nil {
			return err
		}
		if kind == "text" {
			if _, err := tx.Exec(ctx, "INSERT INTO channel_purges(channel_id) VALUES($1)", id); err != nil {
				return err
			}
		} else {
			rows, err := tx.Query(ctx, `WITH removed AS (
				DELETE FROM media_sessions WHERE channel_id=$1 RETURNING participant_id,identity,channel_id
			) INSERT INTO media_removals(participant_id,identity,channel_id)
			SELECT participant_id,identity,channel_id FROM removed ON CONFLICT(identity) DO NOTHING
			RETURNING participant_id::text,identity,channel_id::text`, id)
			if err != nil {
				return err
			}
			removals, err = collectChannelSessions(rows)
			if err != nil {
				return err
			}
		}
		_, err = tx.Exec(ctx, "DELETE FROM channels WHERE id=$1", id)
		return err
	})
	return removals, err
}

// purgeBatch keeps each purge transaction short.
const purgeBatch = 1000

// PurgeDeletedChannels erases one batch of messages of a deleted channel. It reports
// whether more work may remain.
func (s *Store) PurgeDeletedChannels(ctx context.Context) (bool, error) {
	more := true
	err := pgx.BeginFunc(ctx, s.Pool, func(tx pgx.Tx) error {
		var channel string
		err := tx.QueryRow(ctx, `SELECT channel_id::text FROM channel_purges
			ORDER BY requested_at LIMIT 1 FOR UPDATE SKIP LOCKED`).Scan(&channel)
		if errors.Is(err, pgx.ErrNoRows) {
			more = false
			return nil
		}
		if err != nil {
			return err
		}
		// Moderation records stay, without a reference to the erased message.
		var erased int
		err = tx.QueryRow(ctx, `WITH batch AS MATERIALIZED (
			SELECT id FROM messages WHERE channel_id=$1 ORDER BY revision LIMIT $2
		), detached AS (
			UPDATE moderation_audit a SET message_id=NULL FROM batch WHERE a.message_id=batch.id
		), released AS (
			UPDATE attachments a SET message_id=NULL,deleted_at=now() FROM batch WHERE a.message_id=batch.id
		), erased AS (
			DELETE FROM messages m USING batch WHERE m.id=batch.id RETURNING 1
		) SELECT count(*) FROM erased`, channel, purgeBatch).Scan(&erased)
		if err != nil || erased == purgeBatch {
			return err
		}
		_, err = tx.Exec(ctx, "DELETE FROM channel_purges WHERE channel_id=$1", channel)
		return err
	})
	return more && err == nil, err
}

func collectChannelSessions(rows pgx.Rows) ([]MediaSession, error) {
	return pgx.CollectRows(rows, func(row pgx.CollectableRow) (MediaSession, error) {
		var session MediaSession
		err := row.Scan(&session.ParticipantID, &session.Identity, &session.ChannelID)
		return session, err
	})
}
