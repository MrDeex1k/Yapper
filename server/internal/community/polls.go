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
	Voters   []Voter      `json:"voters"`
	Options  []PollOption `json:"options"`
}

// PollOption lists zero-based indices into Poll.Voters in voting order.
// An option without votes has an empty list.
type PollOption struct {
	Text   string `json:"text"`
	Voters []int  `json:"voters"`
}

type Voter struct {
	ID       string `json:"id"`
	Nickname string `json:"nickname"`
}

// messagePoll is a column of a query that calls the message m. It is NULL without a poll.
// Assign each participant one index per poll. Only ordered indices repeat across answers.
const messagePoll = `(SELECT (
 WITH people AS (
   SELECT participant_id, row_number() OVER (ORDER BY participant_id)-1 AS idx
   FROM (SELECT DISTINCT participant_id FROM poll_votes WHERE message_id=l.message_id) ids
 ), answers AS (
   SELECT v.position,json_agg(p.idx ORDER BY v.sequence) AS voters
   FROM poll_votes v JOIN people p USING(participant_id)
   WHERE v.message_id=l.message_id GROUP BY v.position
 )
 SELECT json_build_object('closedAt',l.closed_at,'voters',COALESCE((
   SELECT json_agg(json_build_object('id',w.id,'nickname',w.nickname) ORDER BY p.idx)
   FROM people p JOIN participants w ON w.id=p.participant_id
 ),'[]'),'options',json_agg(json_build_object('text',o.text,'voters',COALESCE(a.voters,'[]')) ORDER BY o.position))
 FROM poll_options o LEFT JOIN answers a USING(position) WHERE o.message_id=l.message_id)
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
	poll := &Poll{Voters: []Voter{}, Options: make([]PollOption, len(options))}
	for i, text := range options {
		poll.Options[i] = PollOption{Text: text, Voters: []int{}}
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

// PollChange carries the committed revision even for an idempotent retry.
type PollChange struct {
	Changed  bool
	Revision int64
}

// SetVote casts or withdraws the actor's vote. A repeated request leaves the revision alone.
func (s *Store) SetVote(ctx context.Context, actor, channel, id string, option int, active bool) (PollChange, error) {
	return s.changePoll(ctx, actor, channel, id, &pollVote{option, active})
}

// ClosePoll ends voting in the actor's poll. Closing it twice has no further effect.
func (s *Store) ClosePoll(ctx context.Context, actor, channel, id string) (bool, error) {
	result, err := s.changePoll(ctx, actor, channel, id, nil)
	return result.Changed, err
}

type pollVote struct {
	option int
	active bool
}

// A nil vote requests closing. Hold the channel lock through the revision update so
// readers never skip a change and a vote cannot race with closing.
func (s *Store) changePoll(ctx context.Context, actor, channel, id string, vote *pollVote) (PollChange, error) {
	var result PollChange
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
		var option *int
		if vote != nil {
			option = &vote.option
		}
		var author string
		var exists, closed, offered bool
		err = tx.QueryRow(ctx, `SELECT m.author_id::text,m.revision,p.message_id IS NOT NULL,p.closed_at IS NOT NULL,
			EXISTS(SELECT FROM poll_options o WHERE o.message_id=m.id AND o.position=$3)
			FROM messages m LEFT JOIN polls p ON p.message_id=m.id
			WHERE m.channel_id=$1 AND m.id=$2 AND m.body IS NOT NULL`, channel, id, option).Scan(&author, &result.Revision, &exists, &closed, &offered)
		if errors.Is(err, pgx.ErrNoRows) {
			return ErrMessageGone
		}
		if err != nil {
			return err
		}
		if !exists {
			return ErrNoPoll
		}
		// Only a row returned by the mutation consumes a revision.
		const revise = ") UPDATE messages SET revision=nextval('message_revisions') FROM changed WHERE messages.id=changed.message_id RETURNING messages.revision"
		if vote == nil {
			if author != actor {
				return ErrDenied
			}
			if closed {
				return nil
			}
			err = tx.QueryRow(ctx, "WITH changed AS (UPDATE polls SET closed_at=clock_timestamp() WHERE message_id=$1 RETURNING message_id"+revise, id).Scan(&result.Revision)
			result.Changed = err == nil
			return err
		}
		if closed {
			return ErrPollClosed
		}
		if !offered {
			return ErrNoPoll
		}
		query := "DELETE FROM poll_votes WHERE message_id=$1 AND position=$2 AND participant_id=$3"
		if vote.active {
			query = "INSERT INTO poll_votes(message_id,position,participant_id) VALUES($1,$2,$3) ON CONFLICT DO NOTHING"
		}
		var revision int64
		err = tx.QueryRow(ctx, "WITH changed AS ("+query+" RETURNING message_id"+revise, id, vote.option, actor).Scan(&revision)
		if errors.Is(err, pgx.ErrNoRows) {
			return nil
		}
		if err == nil {
			result = PollChange{Changed: true, Revision: revision}
		}
		return err
	})
	if err != nil {
		return PollChange{}, err
	}
	return result, nil
}
