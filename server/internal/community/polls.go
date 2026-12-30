package community

import (
	"context"
	"errors"
	"slices"
	"time"

	"github.com/jackc/pgx/v5"
)

var (
	ErrPollClosed = errors.New("poll closed")
	ErrNoPoll     = errors.New("no such poll or option")
	ErrPollEdit   = errors.New("a poll cannot be edited")
)

// Poll holds the answers to the question in the body of its message.
type Poll struct {
	ClosedAt *time.Time   `json:"closedAt,omitempty"`
	Options  []PollOption `json:"options"`
}

// PollOption lists its voters in the order in which they voted. The list is empty, not null,
// for an option without votes.
type PollOption struct {
	Text   string  `json:"text"`
	Voters []Voter `json:"voters"`
}

type Voter struct {
	ID       string `json:"id"`
	Nickname string `json:"nickname"`
}

// messagePoll is a column of a query that calls the message m. It is NULL without a poll.
const messagePoll = `(SELECT json_strip_nulls(json_build_object('closedAt',l.closed_at,'options',(
	SELECT json_agg(json_build_object('text',o.text,'voters',COALESCE((
		SELECT json_agg(json_build_object('id',w.id,'nickname',w.nickname) ORDER BY v.sequence)
		FROM poll_votes v JOIN participants w ON w.id=v.participant_id
		WHERE v.message_id=o.message_id AND v.position=o.position),'[]')) ORDER BY o.position)
	FROM poll_options o WHERE o.message_id=l.message_id)))
	FROM polls l WHERE l.message_id=m.id)`

// SendPoll stores a poll, or returns the one that an earlier attempt with the same request
// stored. The second result is set only for a new poll, which the caller has to announce.
func (s *Store) SendPoll(ctx context.Context, actor, channel, requestID, question string, options []string) (Message, *CreatedMessage, error) {
	return s.send(ctx, actor, channel, requestID, question, nil, options)
}

func createPoll(ctx context.Context, tx pgx.Tx, id string, options []string) (*Poll, error) {
	_, err := tx.Exec(ctx, `WITH poll AS (INSERT INTO polls(message_id) VALUES($1) RETURNING message_id)
		INSERT INTO poll_options(message_id,position,text)
		SELECT poll.message_id,o.number-1,o.text
		FROM poll CROSS JOIN unnest($2::text[]) WITH ORDINALITY o(text,number)`, id, options)
	poll := &Poll{Options: make([]PollOption, len(options))}
	for i, text := range options {
		poll.Options[i] = PollOption{Text: text, Voters: []Voter{}}
	}
	return poll, err
}

// offers reports whether the poll has exactly these options. A nil poll offers none.
func (p *Poll) offers(options []string) bool {
	if p == nil {
		return len(options) == 0
	}
	return slices.EqualFunc(p.Options, options, func(o PollOption, text string) bool { return o.Text == text })
}

// changePoll runs change on a poll while nothing else can write to its channel, and moves the
// revision of the message when change reports a difference.
func (s *Store) changePoll(ctx context.Context, actor, channel, id string, change func(tx pgx.Tx, author string, closed bool) (bool, error)) (bool, error) {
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
		var author string
		var exists, closed bool
		err = tx.QueryRow(ctx, `SELECT m.author_id::text,p.message_id IS NOT NULL,p.closed_at IS NOT NULL
			FROM messages m LEFT JOIN polls p ON p.message_id=m.id
			WHERE m.channel_id=$1 AND m.id=$2 AND m.body IS NOT NULL`, channel, id).Scan(&author, &exists, &closed)
		if errors.Is(err, pgx.ErrNoRows) {
			return ErrMessageGone
		}
		if err != nil {
			return err
		}
		if !exists {
			return ErrNoPoll
		}
		changed, err = change(tx, author, closed)
		if err != nil || !changed {
			return err
		}
		_, err = tx.Exec(ctx, "UPDATE messages SET revision=nextval('message_revisions') WHERE id=$1", id)
		return err
	})
	return changed && err == nil, err
}

// SetVote casts or withdraws the actor's vote for the option with the given index. It reports
// false when the vote already was in the requested state.
func (s *Store) SetVote(ctx context.Context, actor, channel, id string, option int, active bool) (bool, error) {
	return s.changePoll(ctx, actor, channel, id, func(tx pgx.Tx, _ string, closed bool) (bool, error) {
		if closed {
			return false, ErrPollClosed
		}
		var offered bool
		if err := tx.QueryRow(ctx, "SELECT EXISTS(SELECT FROM poll_options WHERE message_id=$1 AND position=$2)", id, option).Scan(&offered); err != nil {
			return false, err
		}
		if !offered {
			return false, ErrNoPoll
		}
		query := "DELETE FROM poll_votes WHERE message_id=$1 AND position=$2 AND participant_id=$3"
		if active {
			query = "INSERT INTO poll_votes(message_id,position,participant_id) VALUES($1,$2,$3) ON CONFLICT DO NOTHING"
		}
		tag, err := tx.Exec(ctx, query, id, option, actor)
		return tag.RowsAffected() > 0, err
	})
}

// ClosePoll ends the voting in a poll of the actor. It reports false when the poll already was closed.
func (s *Store) ClosePoll(ctx context.Context, actor, channel, id string) (bool, error) {
	return s.changePoll(ctx, actor, channel, id, func(tx pgx.Tx, author string, closed bool) (bool, error) {
		if author != actor {
			return false, ErrDenied
		}
		if closed {
			return false, nil
		}
		_, err := tx.Exec(ctx, "UPDATE polls SET closed_at=clock_timestamp() WHERE message_id=$1", id)
		return err == nil, err
	})
}
