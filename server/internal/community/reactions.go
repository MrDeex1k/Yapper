package community

import (
	"context"
	"slices"

	"github.com/jackc/pgx/v5"
)

// reactionEmoji mirrors packages/api/reactions.json, which clients show in this order.
var reactionEmoji = []string{
	"👍", "❤️", "😂", "😮", "😢", "🎉",
	"👎", "👌", "👏", "🙌", "🙏", "💪", "👋", "🤞",
	"😅", "🤣", "😉", "😍", "😎", "🤩", "🤔", "🙄", "😴", "😭", "😡", "🤯", "😱", "🤦", "🤷",
	"🔥", "✨", "💯", "✅", "❌", "👀", "🚀", "💔", "☕", "🍕", "🎮",
}

// Reaction is one emoji under a message and who chose it, both in order of appearance.
type Reaction struct {
	Emoji        string    `json:"emoji"`
	Participants []Reactor `json:"participants"`
}

type Reactor struct {
	ID       string `json:"id"`
	Nickname string `json:"nickname"`
}

// messageReactions is a column of a query that calls the message m.
const messageReactions = `COALESCE((SELECT json_agg(
	json_build_object('emoji',e.emoji,'participants',e.participants) ORDER BY e.first)
	FROM (SELECT r.emoji,min(r.sequence) AS first,
		json_agg(json_build_object('id',w.id,'nickname',w.nickname) ORDER BY r.sequence) AS participants
		FROM reactions r JOIN participants w ON w.id=r.participant_id
		WHERE r.message_id=m.id GROUP BY r.emoji) e),'[]')`

// ValidReaction reports whether participants may react with the emoji.
func ValidReaction(emoji string) bool { return slices.Contains(reactionEmoji, emoji) }

// SetReaction adds or withdraws the actor's reaction. It reports false when the message
// already was in the requested state.
func (s *Store) SetReaction(ctx context.Context, actor, channel, id, emoji string, active bool) (bool, error) {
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
		var live bool
		if err := tx.QueryRow(ctx, `SELECT EXISTS(SELECT FROM messages
			WHERE channel_id=$1 AND id=$2 AND body IS NOT NULL)`, channel, id).Scan(&live); err != nil {
			return err
		}
		if !live {
			return ErrMessageGone
		}
		query := "DELETE FROM reactions WHERE message_id=$1 AND participant_id=$2 AND emoji=$3"
		if active {
			query = "INSERT INTO reactions(message_id,participant_id,emoji) VALUES($1,$2,$3) ON CONFLICT DO NOTHING"
		}
		tag, err := tx.Exec(ctx, query, id, actor, emoji)
		if err != nil || tag.RowsAffected() == 0 {
			return err
		}
		_, err = tx.Exec(ctx, "UPDATE messages SET revision=nextval('message_revisions') WHERE id=$1", id)
		changed = err == nil
		return err
	})
	return changed, err
}
