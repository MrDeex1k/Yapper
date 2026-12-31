package community

import (
	"bytes"
	"context"
	"errors"
	"slices"
	"uuid"

	"github.com/jackc/pgx/v5"
)

const messageFields = `m.id::text,m.sequence,m.channel_id::text,m.author_id::text,p.nickname,
	m.request_id::text,m.body,m.created_at,m.edited_at,m.revision,m.body_revision,m.original_body_hash,` +
	messageAttachments + "," + messageReactions + "," + messagePoll
const messageRows = ` FROM messages m JOIN participants p ON p.id=m.author_id `

// A deleted channel is gone for readers before its messages are purged.
const channelExists = " AND EXISTS(SELECT FROM channels WHERE id=$1)"
const pageSize = 50
const changeBatch = 100

type messageRecord struct {
	Message
	deleted      bool
	originalHash []byte
}

type HistoryPage struct {
	Messages []Message `json:"messages"`
	Before   int64     `json:"before"`
	After    int64     `json:"after"`
	Revision int64     `json:"revision"`
}

// CreatedMessage is a stored message and the revision its channel had before it.
type CreatedMessage struct {
	Message
	PreviousRevision int64 `json:"previousRevision"`
}

type MessageChange struct {
	ID       string   `json:"id"`
	Revision int64    `json:"revision"`
	Message  *Message `json:"message"`
}

func readMessage(row pgx.Row, extra ...any) (messageRecord, error) {
	var r messageRecord
	var body *string
	fields := []any{
		&r.ID, &r.Sequence, &r.ChannelID, &r.AuthorID, &r.Nickname, &r.RequestID, &body,
		&r.CreatedAt, &r.EditedAt, &r.Revision, &r.BodyRevision, &r.originalHash,
		&r.Attachments, &r.Reactions, &r.Poll,
	}
	err := row.Scan(append(fields, extra...)...)
	r.deleted = body == nil
	if body != nil {
		r.Body = *body
	}
	return r, err
}

func collectMessages(rows pgx.Rows) ([]Message, error) {
	return pgx.AppendRows([]Message{}, rows, func(row pgx.CollectableRow) (Message, error) {
		m, err := readMessage(row)
		return m.Message, err
	})
}

func chatActor(ctx context.Context, tx pgx.Tx, id string) (string, error) {
	var role string
	err := tx.QueryRow(ctx, "SELECT role FROM participants WHERE id=$1 AND NOT banned FOR SHARE", id).Scan(&role)
	if errors.Is(err, pgx.ErrNoRows) {
		err = ErrDenied
	}
	return role, err
}

// Every channel write takes this lock before allocating either cursor. Readers
// will never miss a later commit with a lower cursor within the same channel.
func lockMessageChannel(ctx context.Context, tx pgx.Tx, channel string) (bool, error) {
	var archived bool
	err := tx.QueryRow(ctx, "SELECT archived FROM channels WHERE id=$1 AND kind='text' FOR UPDATE", channel).Scan(&archived)
	if errors.Is(err, pgx.ErrNoRows) {
		err = ErrDenied
	}
	return archived, err
}

// channelDenial explains why a write or a join found no usable channel.
func channelDenial(ctx context.Context, db rowQuerier, channel, kind string) error {
	rows, err := db.Query(ctx, "SELECT archived FROM channels WHERE id=$1 AND kind=$2", channel, kind)
	if err != nil {
		return err
	}
	archived, err := pgx.CollectExactlyOneRow(rows, pgx.RowTo[bool])
	switch {
	case errors.Is(err, pgx.ErrNoRows):
		return ErrDenied
	case err != nil:
		return err
	case archived:
		return ErrArchived
	}
	return ErrDenied
}

// Send stores a message with files that its author uploaded, or returns the one that an earlier
// attempt with the same request stored. The second result is set only for a new message, which
// the caller has to announce.
func (s *Store) Send(ctx context.Context, actor, channel, requestID, body string, files []string) (Message, *CreatedMessage, error) {
	return s.send(ctx, actor, channel, requestID, body, files, nil)
}

// send stores a message, or a poll when there are options.
func (s *Store) send(ctx context.Context, actor, channel, requestID, body string, files, options []string) (Message, *CreatedMessage, error) {
	// The batch is one implicit transaction unless files or a poll extend it. Its first statement waits for the channel, so the
	// snapshot of the second one contains every earlier change of that channel.
	batch := &pgx.Batch{}
	batch.Queue(`WITH actor AS (
		SELECT id FROM participants WHERE id=$2 AND NOT banned FOR SHARE
	) SELECT FROM actor CROSS JOIN channels c
		WHERE c.id=$1 AND c.kind='text' AND NOT c.archived FOR UPDATE OF c`, channel, actor)
	var previous int64
	batch.Queue("SELECT COALESCE(max(revision),0) FROM messages WHERE channel_id=$1", channel).
		QueryRow(func(row pgx.Row) error { return row.Scan(&previous) })
	// Feed the locked channel into the insert so both cursors are allocated
	// after admission, and the channel stays locked through the implicit commit.
	// DO SELECT returns a competing insert even if it committed after this
	// statement took its snapshot. Only the inserting caller may broadcast.
	var fresh bool
	var r messageRecord
	batch.Queue(`WITH actor AS (
		SELECT id,nickname FROM participants WHERE id=$3 AND NOT banned FOR SHARE
	), writable AS (
		SELECT c.id,actor.id AS author_id FROM actor CROSS JOIN channels c
		WHERE c.id=$2 AND c.kind='text' AND NOT c.archived FOR UPDATE OF c
	), delivery AS (
		INSERT INTO messages(id,channel_id,author_id,request_id,body,revision)
		SELECT $1,id,author_id,$4,$5,nextval('message_revisions') FROM writable
		ON CONFLICT(author_id,request_id) DO SELECT RETURNING *,OLD.id IS NULL AS fresh
	) SELECT `+messageFields+`,m.fresh FROM delivery m JOIN actor p ON p.id=m.author_id`,
		uuid.New().String(), channel, actor, requestID, body).QueryRow(func(row pgx.Row) error {
		var err error
		r, err = readMessage(row, &fresh)
		return err
	})
	var err error
	if len(files) == 0 && len(options) == 0 {
		err = s.Pool.SendBatch(ctx, batch).Close()
	} else {
		err = pgx.BeginFunc(ctx, s.Pool, func(tx pgx.Tx) error {
			err := tx.SendBatch(ctx, batch).Close()
			if err == nil && fresh && len(files) > 0 {
				r.Attachments, err = claimAttachments(ctx, tx, actor, r.ID, files)
			}
			if err == nil && fresh && len(options) > 0 {
				r.Poll, err = createPoll(ctx, tx, r.ID, options)
			}
			return err
		})
	}
	if err == nil && fresh {
		return r.Message, &CreatedMessage{Message: r.Message, PreviousRevision: previous}, nil
	}
	if errors.Is(err, pgx.ErrNoRows) {
		return Message{}, nil, channelDenial(ctx, s.Pool, channel, "text")
	}
	if err != nil {
		return Message{}, nil, err
	}
	if r.ChannelID != channel {
		return Message{}, nil, ErrConflict
	}
	if r.deleted {
		return Message{}, nil, ErrMessageGone
	}
	hash := r.originalHash
	if hash == nil {
		hash = digest(r.Body)
	}
	sameFiles := slices.EqualFunc(r.Attachments, files, func(a Attachment, id string) bool { return a.ID == id })
	if !sameFiles || !r.Poll.offers(options) || !bytes.Equal(hash, digest(body)) {
		return Message{}, nil, ErrConflict
	}
	return r.Message, nil, nil
}

func (s *Store) History(ctx context.Context, channel string, after int64) ([]Message, error) {
	rows, err := s.Pool.Query(ctx, "SELECT "+messageFields+messageRows+
		" WHERE m.channel_id=$1 AND m.body IS NOT NULL AND m.sequence>$2"+channelExists+" ORDER BY m.sequence LIMIT 100", channel, after)
	if err != nil {
		return nil, err
	}
	return collectMessages(rows)
}

// HistoryCursor selects one exclusive direction or a window around a sequence.
// Its zero value reads the newest page.
type HistoryCursor struct{ Before, After, Around int64 }

var ErrInvalidCursor = errors.New("invalid history cursor")

func (s *Store) HistoryPage(ctx context.Context, channel string, cursor HistoryCursor) (HistoryPage, error) {
	page := HistoryPage{Messages: []Message{}}
	count := 0
	for _, value := range []int64{cursor.Before, cursor.After, cursor.Around} {
		if value < 0 {
			return page, ErrInvalidCursor
		}
		if value != 0 {
			count++
		}
	}
	if count > 1 {
		return page, ErrInvalidCursor
	}
	err := pgx.BeginTxFunc(ctx, s.Pool, pgx.TxOptions{IsoLevel: pgx.RepeatableRead, AccessMode: pgx.ReadOnly}, func(tx pgx.Tx) error {
		err := tx.QueryRow(ctx, "SELECT COALESCE(max(revision),0) FROM messages WHERE channel_id=$1"+channelExists, channel).Scan(&page.Revision)
		if err != nil {
			return err
		}
		read := func(bound string, sequence int64, ascending bool, limit int) ([]Message, error) {
			query := "SELECT " + messageFields + messageRows + " WHERE m.channel_id=$1 AND m.body IS NOT NULL" + channelExists
			args := []any{channel, limit}
			if bound != "" {
				query += " AND m.sequence" + bound + "$3"
				args = append(args, sequence)
			}
			order := " DESC"
			if ascending {
				order = ""
			}
			rows, err := tx.Query(ctx, query+" ORDER BY m.sequence"+order+" LIMIT $2", args...)
			if err != nil {
				return nil, err
			}
			messages, err := collectMessages(rows)
			if !ascending {
				slices.Reverse(messages)
			}
			return messages, err
		}
		switch {
		case cursor.Around != 0:
			page.Messages, err = read("<", cursor.Around, false, pageSize/2)
			if err != nil {
				return err
			}
			var newer []Message
			newer, err = read(">=", cursor.Around, true, pageSize/2)
			page.Messages = append(page.Messages, newer...)
		case cursor.After != 0:
			page.Messages, err = read(">", cursor.After, true, pageSize)
		case cursor.Before != 0:
			page.Messages, err = read("<", cursor.Before, false, pageSize)
		default:
			page.Messages, err = read("", 0, false, pageSize+1)
			if err == nil && len(page.Messages) > pageSize {
				// read returns ascending order, so the extra row is first.
				page.Messages = page.Messages[1:]
				page.Before = page.Messages[0].Sequence
			}
			return err
		}
		if err != nil || len(page.Messages) == 0 {
			return err
		}
		oldest, newest := page.Messages[0].Sequence, page.Messages[len(page.Messages)-1].Sequence
		var older, newer bool
		err = tx.QueryRow(ctx, `SELECT
			EXISTS(SELECT FROM messages WHERE channel_id=$1 AND body IS NOT NULL AND sequence<$2),
			EXISTS(SELECT FROM messages WHERE channel_id=$1 AND body IS NOT NULL AND sequence>$3)`, channel, oldest, newest).Scan(&older, &newer)
		if older {
			page.Before = oldest
		}
		if newer {
			page.After = newest
		}
		return err
	})
	return page, err
}

func (s *Store) MessageChanges(ctx context.Context, channel string, after int64) ([]MessageChange, error) {
	rows, err := s.Pool.Query(ctx, "SELECT "+messageFields+messageRows+
		" WHERE m.channel_id=$1 AND m.revision>$2"+channelExists+" ORDER BY m.revision LIMIT $3", channel, after, changeBatch)
	if err != nil {
		return nil, err
	}
	return pgx.AppendRows([]MessageChange{}, rows, func(row pgx.CollectableRow) (MessageChange, error) {
		r, err := readMessage(row)
		change := MessageChange{ID: r.ID, Revision: r.Revision}
		if !r.deleted {
			change.Message = &r.Message
		}
		return change, err
	})
}

type mutationTarget struct {
	authorID     string
	body         string
	deleted      bool
	bodyRevision int64
	hasFiles     bool
	hasPoll      bool
}

func editTarget(ctx context.Context, tx pgx.Tx, channel, id string) (mutationTarget, error) {
	var m mutationTarget
	var body *string
	err := tx.QueryRow(ctx, `SELECT m.author_id::text,m.body,m.body_revision,
		EXISTS(SELECT FROM attachments WHERE message_id=m.id),
		EXISTS(SELECT FROM polls WHERE message_id=m.id)
		FROM messages m WHERE m.channel_id=$1 AND m.id=$2`, channel, id).Scan(
		&m.authorID, &body, &m.bodyRevision, &m.hasFiles, &m.hasPoll)
	if errors.Is(err, pgx.ErrNoRows) {
		return m, ErrMessageGone
	}
	m.deleted = body == nil
	if body != nil {
		m.body = *body
	}
	return m, err
}

func (s *Store) EditMessage(ctx context.Context, actor, channel, id, body string, bodyRevision int64) (bool, error) {
	var changed bool
	err := pgx.BeginFunc(ctx, s.Pool, func(tx pgx.Tx) error {
		if _, err := chatActor(ctx, tx, actor); err != nil {
			return err
		}
		archived, err := lockMessageChannel(ctx, tx, channel)
		if err != nil {
			return err
		}
		if archived {
			return ErrArchived
		}
		m, err := editTarget(ctx, tx, channel, id)
		if err != nil {
			return err
		}
		if m.authorID != actor {
			return ErrDenied
		}
		if m.deleted {
			return ErrMessageGone
		}
		if m.hasPoll {
			return ErrPollEdit
		}
		if m.body == body {
			return nil
		}
		if body == "" && !m.hasFiles {
			return ErrEmptyMessage
		}
		if m.bodyRevision != bodyRevision {
			return ErrConflict
		}
		_, err = tx.Exec(ctx, `UPDATE messages SET body=$2,original_body_hash=COALESCE(original_body_hash,$3),
			edited_at=clock_timestamp(),body_revision=body_revision+1,revision=nextval('message_revisions') WHERE id=$1`, id, body, digest(m.body))
		changed = err == nil
		return err
	})
	return changed, err
}

// redactMessages erases the content of the selected messages, drops their reactions and
// polls, and gives up their files.
func redactMessages(ctx context.Context, tx pgx.Tx, where string, args ...any) error {
	_, err := tx.Exec(ctx, `WITH redacted AS (
		UPDATE messages SET body=NULL,original_body_hash=NULL,edited_at=NULL,revision=nextval('message_revisions')
		WHERE `+where+` RETURNING id
	), reacted AS (
		DELETE FROM reactions r USING redacted WHERE r.message_id=redacted.id
	), polled AS (
		DELETE FROM polls p USING redacted WHERE p.message_id=redacted.id
	) UPDATE attachments a SET message_id=NULL,deleted_at=now() FROM redacted WHERE a.message_id=redacted.id`, args...)
	return err
}

func (s *Store) DeleteMessage(ctx context.Context, actor, channel, id string) (bool, error) {
	var changed bool
	err := pgx.BeginFunc(ctx, s.Pool, func(tx pgx.Tx) error {
		role, err := chatActor(ctx, tx, actor)
		if err != nil {
			return err
		}
		if _, err := lockMessageChannel(ctx, tx, channel); err != nil {
			return err
		}
		m, err := editTarget(ctx, tx, channel, id)
		if err != nil {
			return err
		}
		if m.authorID != actor && role != "owner" && role != "moderator" {
			return ErrDenied
		}
		if m.deleted {
			return nil
		}
		if err := redactMessages(ctx, tx, "id=$1", id); err != nil {
			return err
		}
		if m.authorID != actor {
			if _, err := tx.Exec(ctx, `INSERT INTO moderation_audit(actor_id,target_id,action,message_id)
				VALUES($1,$2,'delete_message',$3)`, actor, m.authorID, id); err != nil {
				return err
			}
		}
		changed = true
		return nil
	})
	return changed, err
}
