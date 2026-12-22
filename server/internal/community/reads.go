package community

import (
	"context"

	"github.com/jackc/pgx/v5"
)

// UnreadChannels lists the text channels whose newest message from another person
// arrived after the participant last read the channel.
func (s *Store) UnreadChannels(ctx context.Context, participant string) ([]string, error) {
	rows, err := s.Pool.Query(ctx, `SELECT c.id::text FROM channels c
		JOIN participants p ON p.id=$1
		LEFT JOIN channel_reads r ON r.participant_id=p.id AND r.channel_id=c.id
		CROSS JOIN LATERAL (
			SELECT m.sequence,m.created_at FROM messages m
			WHERE m.channel_id=c.id AND m.body IS NOT NULL AND m.author_id<>p.id
			ORDER BY m.sequence DESC LIMIT 1
		) newest
		WHERE c.kind='text' AND newest.sequence>COALESCE(r.sequence,0) AND newest.created_at>p.reads_from
		ORDER BY c.position,c.id`, participant)
	if err != nil {
		return nil, err
	}
	return pgx.AppendRows([]string{}, rows, pgx.RowTo[string])
}

// MarkRead moves the participant's position in a channel forward and returns the new
// position. It returns 0 when the participant had already read that far.
func (s *Store) MarkRead(ctx context.Context, participant, channel string, sequence int64) (int64, error) {
	var known bool
	var position int64
	// A position beyond the newest message would hide messages that nobody wrote yet.
	err := s.Pool.QueryRow(ctx, `WITH target AS (
		SELECT id FROM channels WHERE id=$2 AND kind='text'
	), moved AS (
		INSERT INTO channel_reads(participant_id,channel_id,sequence)
		SELECT $1,id,LEAST($3,(SELECT COALESCE(max(sequence),0) FROM messages WHERE channel_id=$2 AND body IS NOT NULL))
		FROM target
		ON CONFLICT(participant_id,channel_id) DO UPDATE SET sequence=EXCLUDED.sequence
			WHERE channel_reads.sequence<EXCLUDED.sequence
		RETURNING sequence
	) SELECT EXISTS(SELECT FROM target),COALESCE((SELECT sequence FROM moved),0)`,
		participant, channel, sequence).Scan(&known, &position)
	if err == nil && !known {
		err = ErrDenied
	}
	return position, err
}
