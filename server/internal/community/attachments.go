package community

import (
	"context"
	"errors"
	"uuid"

	"github.com/jackc/pgx/v5"
)

const (
	MaxAttachmentSize       = 100 << 20
	MaxMessageAttachments   = 4
	MaxAttachmentLimitBytes = 1 << 50
	maxUnsentAttachments    = 8
	unsentLifetime          = "24 hours"
	attachmentRemovalBatch  = 100
)

var (
	ErrAttachmentGone = errors.New("attachment unavailable")
	ErrStorageFull    = errors.New("attachment storage full")
	ErrEmptyMessage   = errors.New("message without text or files")
)

// Attachment is what clients know about a file. Image is set for a file to preview.
type Attachment struct {
	ID    string           `json:"id"`
	Name  string           `json:"name"`
	Size  int64            `json:"size"`
	Image *AttachmentImage `json:"image,omitempty"`
}

type AttachmentImage struct {
	Type   string `json:"type"`
	Width  int    `json:"width"`
	Height int    `json:"height"`
}

// StoredFile describes the content that an upload left in the file store.
type StoredFile struct {
	Size      int64
	SHA256    []byte
	MediaType string
	// Image is set only if clients should preview the file.
	Image *AttachmentImage
}

const attachmentJSON = `json_build_object('id',a.id,'name',a.name,'size',a.size,'image',
	CASE WHEN a.width IS NOT NULL THEN json_build_object('type',a.media_type,'width',a.width,'height',a.height) END)`

// messageAttachments is a column of a query that calls the message m.
const messageAttachments = `COALESCE((SELECT json_agg(` + attachmentJSON + ` ORDER BY a.position)
	FROM attachments a WHERE a.message_id=m.id),'[]')`

// lockAttachmentSpace makes concurrent uploads count each other's reservations.
func lockAttachmentSpace(ctx context.Context, tx pgx.Tx) error {
	_, err := tx.Exec(ctx, "SELECT pg_advisory_xact_lock(743214)")
	return err
}

// ReserveAttachment records a file before its content arrives and counts its space.
// It gives up the oldest unsent files of an uploader who holds too many. The second
// result reports whether that left files to remove.
func (s *Store) ReserveAttachment(ctx context.Context, actor, name string, size int64) (Attachment, bool, error) {
	file := Attachment{ID: uuid.New().String(), Name: name, Size: size}
	var replaced, full bool
	err := pgx.BeginFunc(ctx, s.Pool, func(tx pgx.Tx) error {
		if _, err := chatActor(ctx, tx, actor); err != nil {
			return err
		}
		if err := lockAttachmentSpace(ctx, tx); err != nil {
			return err
		}
		var limit, used int64
		if err := tx.QueryRow(ctx, `SELECT attachment_limit_bytes,used_bytes
			FROM installation CROSS JOIN attachment_usage`).Scan(&limit, &used); err != nil {
			return err
		}
		if limit == 0 || size > limit {
			return ErrStorageFull
		}
		tag, err := tx.Exec(ctx, `UPDATE attachments SET deleted_at=now() WHERE message_id IS NULL AND id IN (
			SELECT id FROM attachments WHERE uploader_id=$1 AND message_id IS NULL AND deleted_at IS NULL
			ORDER BY created_at DESC OFFSET $2)`, actor, maxUnsentAttachments-1)
		if err != nil {
			return err
		}
		replaced = tag.RowsAffected() > 0
		if used+size > limit {
			// Commit any eviction even when the new reservation must wait for cleanup.
			full = true
			return nil
		}
		_, err = tx.Exec(ctx, "INSERT INTO attachments(id,uploader_id,name,size) VALUES($1,$2,$3,$4)", file.ID, actor, name, size)
		return err
	})
	if err == nil && full {
		return file, replaced, ErrStorageFull
	}
	return file, replaced && err == nil, err
}

// UnsentAttachment returns a file that its uploader has not sent yet, and whether its
// content is already stored.
func (s *Store) UnsentAttachment(ctx context.Context, actor, id string) (file Attachment, stored bool, err error) {
	err = s.Pool.QueryRow(ctx, "SELECT "+attachmentJSON+`,a.uploaded_at IS NOT NULL FROM attachments a
		WHERE a.id=$1 AND a.uploader_id=$2 AND a.message_id IS NULL AND a.deleted_at IS NULL`, id, actor).Scan(&file, &stored)
	if errors.Is(err, pgx.ErrNoRows) {
		err = ErrAttachmentGone
	}
	return file, stored, err
}

// FinishAttachment records the stored content. It fails if the file was discarded
// during the upload.
func (s *Store) FinishAttachment(ctx context.Context, id string, content StoredFile) (Attachment, error) {
	var width, height *int
	if content.Image != nil {
		width, height = &content.Image.Width, &content.Image.Height
	}
	var file Attachment
	err := s.Pool.QueryRow(ctx, `UPDATE attachments a SET size=$2,sha256=$3,media_type=$4,width=$5,height=$6,uploaded_at=now()
		WHERE a.id=$1 AND a.uploaded_at IS NULL AND a.deleted_at IS NULL RETURNING `+attachmentJSON,
		id, content.Size, content.SHA256, content.MediaType, width, height).Scan(&file)
	if errors.Is(err, pgx.ErrNoRows) {
		err = ErrAttachmentGone
	}
	return file, err
}

// DiscardAttachment gives up a file that was not sent. Repeating it is not an error.
func (s *Store) DiscardAttachment(ctx context.Context, actor, id string) error {
	_, err := s.Pool.Exec(ctx, `UPDATE attachments SET deleted_at=now()
		WHERE id=$1 AND uploader_id=$2 AND message_id IS NULL AND deleted_at IS NULL`, id, actor)
	return err
}

// ReadableAttachment returns a file of a live message, or an unsent file of the actor,
// with its media type.
func (s *Store) ReadableAttachment(ctx context.Context, actor, id string) (file Attachment, mediaType string, err error) {
	err = s.Pool.QueryRow(ctx, "SELECT "+attachmentJSON+`,a.media_type FROM attachments a
		LEFT JOIN messages m ON m.id=a.message_id LEFT JOIN channels c ON c.id=m.channel_id
		WHERE a.id=$1 AND a.uploaded_at IS NOT NULL AND a.deleted_at IS NULL
			AND (m.body IS NOT NULL AND c.id IS NOT NULL OR a.message_id IS NULL AND a.uploader_id=$2)`, id, actor).
		Scan(&file, &mediaType)
	if errors.Is(err, pgx.ErrNoRows) {
		err = ErrAttachmentGone
	}
	return file, mediaType, err
}

// claimAttachments moves unsent files of the author into a new message, in order.
func claimAttachments(ctx context.Context, tx pgx.Tx, author, message string, ids []string) ([]Attachment, error) {
	tag, err := tx.Exec(ctx, `UPDATE attachments a SET message_id=$1,position=r.position
		FROM unnest($2::uuid[]) WITH ORDINALITY r(id,position) WHERE a.id=r.id AND a.uploader_id=$3
			AND a.message_id IS NULL AND a.uploaded_at IS NOT NULL AND a.deleted_at IS NULL`, message, ids, author)
	if err != nil {
		return nil, err
	}
	if tag.RowsAffected() != int64(len(ids)) {
		return nil, ErrAttachmentGone
	}
	var files []Attachment
	err = tx.QueryRow(ctx, "SELECT "+messageAttachments+" FROM messages m WHERE m.id=$1", message).Scan(&files)
	return files, err
}

type AttachmentStorage struct {
	LimitBytes int64 `json:"limitBytes"`
	UsedBytes  int64 `json:"usedBytes"`
}

func (s *Store) AttachmentStorage(ctx context.Context, actor string) (AttachmentStorage, error) {
	return s.attachmentStorage(ctx, actor, nil)
}

// SetAttachmentLimit changes the space for files. Zero turns uploads off. Existing
// files stay even if they take more.
func (s *Store) SetAttachmentLimit(ctx context.Context, actor string, limit int64) (AttachmentStorage, error) {
	return s.attachmentStorage(ctx, actor, &limit)
}

func (s *Store) attachmentStorage(ctx context.Context, actor string, limit *int64) (AttachmentStorage, error) {
	var storage AttachmentStorage
	err := pgx.BeginFunc(ctx, s.Pool, func(tx pgx.Tx) error {
		if err := owner(ctx, tx, actor); err != nil {
			return err
		}
		if limit != nil {
			if _, err := tx.Exec(ctx, "UPDATE installation SET attachment_limit_bytes=$1 WHERE singleton", *limit); err != nil {
				return err
			}
		}
		return tx.QueryRow(ctx, `SELECT attachment_limit_bytes,used_bytes
			FROM installation CROSS JOIN attachment_usage`).Scan(&storage.LimitBytes, &storage.UsedBytes)
	})
	return storage, err
}

// RemovableAttachment is a file whose object has to go before its row.
type RemovableAttachment struct {
	ID       string
	Uploaded bool
}

// RemovableAttachments gives up files that were never sent and returns one batch of
// files that nothing refers to any more.
func (s *Store) RemovableAttachments(ctx context.Context) ([]RemovableAttachment, error) {
	if _, err := s.Pool.Exec(ctx, `UPDATE attachments SET deleted_at=now()
		WHERE message_id IS NULL AND deleted_at IS NULL AND created_at<now()-$1::interval`, unsentLifetime); err != nil {
		return nil, err
	}
	rows, err := s.Pool.Query(ctx, `SELECT id::text,uploaded_at IS NOT NULL FROM attachments
		WHERE deleted_at <= now() ORDER BY deleted_at,id LIMIT $1`, attachmentRemovalBatch)
	if err != nil {
		return nil, err
	}
	return pgx.CollectRows(rows, pgx.RowToStructByPos[RemovableAttachment])
}

// RetryAttachment moves a failed deletion behind other work.
func (s *Store) RetryAttachment(ctx context.Context, id string) error {
	_, err := s.Pool.Exec(ctx, "UPDATE attachments SET deleted_at=now()+interval '1 minute' WHERE id=$1 AND deleted_at IS NOT NULL", id)
	return err
}

// RepairAttachmentUsage makes the counter match the reservations and returns how many
// bytes it was off by. It blocks uploads and removals only if the two differ.
func (s *Store) RepairAttachmentUsage(ctx context.Context) (int64, error) {
	var matches bool
	if err := s.Pool.QueryRow(ctx, "SELECT used_bytes=(SELECT COALESCE(sum(size),0) FROM attachments) FROM attachment_usage").Scan(&matches); err != nil || matches {
		return 0, err
	}
	var before, after int64
	err := pgx.BeginFunc(ctx, s.Pool, func(tx pgx.Tx) error {
		// Every reservation updates this row in its own transaction. The next statement
		// therefore sees all changes that the locked counter includes, and no others.
		if err := tx.QueryRow(ctx, "SELECT used_bytes FROM attachment_usage FOR UPDATE").Scan(&before); err != nil {
			return err
		}
		return tx.QueryRow(ctx, `UPDATE attachment_usage
			SET used_bytes=(SELECT COALESCE(sum(size),0) FROM attachments) RETURNING used_bytes`).Scan(&after)
	})
	if err != nil {
		return 0, err
	}
	return before - after, nil
}

// ForgetAttachments deletes the rows of files whose objects are gone.
func (s *Store) ForgetAttachments(ctx context.Context, ids []string) error {
	_, err := s.Pool.Exec(ctx, "DELETE FROM attachments WHERE id=ANY($1::uuid[]) AND deleted_at IS NOT NULL", ids)
	return err
}

// ArchivedAttachment identifies a stored file and its content for a backup.
type ArchivedAttachment struct {
	ID     string `json:"id"`
	Size   int64  `json:"size"`
	SHA256 string `json:"sha256"`
}

// StoredAttachments lists every file whose content belongs in a backup.
func (s *Store) StoredAttachments(ctx context.Context) ([]ArchivedAttachment, error) {
	rows, err := s.Pool.Query(ctx, `SELECT id::text,size,encode(sha256,'hex') FROM attachments
		WHERE uploaded_at IS NOT NULL AND deleted_at IS NULL ORDER BY id`)
	if err != nil {
		return nil, err
	}
	return pgx.CollectRows(rows, pgx.RowToStructByPos[ArchivedAttachment])
}
