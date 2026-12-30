package community

import "context"

const (
	// guestLifetime is longer than the 365 days that a guest cookie lasts after the last
	// visit, so nobody can still return to an identity that the cleanup removes.
	guestLifetime = "400 days"
	// invitationLifetime keeps ended invitations visible to the owner for a while.
	invitationLifetime = "30 days"
	cleanupBatch       = 500
)

// RemoveInactiveGuests deletes one batch of guests who cannot return and left nothing
// behind. Authors, guests with a reaction or a vote, banned guests, and guests
// named by moderation records stay.
func (s *Store) RemoveInactiveGuests(ctx context.Context) (removed int64, more bool, err error) {
	tag, err := s.Pool.Exec(ctx, `DELETE FROM participants WHERE id IN (
		SELECT p.id FROM participants p
		WHERE p.credential_hash IS NOT NULL AND p.role='participant' AND NOT p.banned
			AND GREATEST(p.created_at,p.last_ip_observed_at)<now()-$1::interval
			AND NOT EXISTS(SELECT FROM messages WHERE author_id=p.id)
			AND NOT EXISTS(SELECT FROM reactions WHERE participant_id=p.id)
			AND NOT EXISTS(SELECT FROM poll_votes WHERE participant_id=p.id)
			AND NOT EXISTS(SELECT FROM media_sessions WHERE participant_id=p.id)
			AND NOT EXISTS(SELECT FROM ip_blocks WHERE participant_id=p.id)
			AND NOT EXISTS(SELECT FROM moderation_audit WHERE p.id IN (actor_id,target_id))
		LIMIT $2 FOR UPDATE SKIP LOCKED)`, guestLifetime, cleanupBatch)
	return tag.RowsAffected(), tag.RowsAffected() == cleanupBatch, err
}

// RemoveEndedInvitations deletes invitations that stopped working a while ago. The
// database does not record when a code was used up or revoked, so those count from
// their creation.
func (s *Store) RemoveEndedInvitations(ctx context.Context) (int64, error) {
	tag, err := s.Pool.Exec(ctx, `DELETE FROM invitations WHERE expires_at<now()-$1::interval
		OR (revoked OR remaining=0) AND created_at<now()-$1::interval`, invitationLifetime)
	return tag.RowsAffected(), err
}
