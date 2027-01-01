// Package community owns persistent community identities and conversation state.
package community

import (
	"cmp"
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"net/netip"
	"time"
	"uuid"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

var (
	ErrMessageGone   = errors.New("message unavailable")
	ErrDenied        = errors.New("access denied")
	ErrConflict      = errors.New("conflict")
	ErrNotConfigured = errors.New("not configured")
	ErrKicked        = errors.New("participant kicked")
	ErrArchived      = fmt.Errorf("channel archived: %w", ErrDenied)
	ErrInvitation    = fmt.Errorf("invitation not usable: %w", ErrDenied)
)

type Store struct{ Pool *pgxpool.Pool }
type Participant struct {
	ID             string `json:"id"`
	Nickname       string `json:"nickname"`
	Role           string `json:"role"`
	MicMuted       bool   `json:"micMuted"`
	KickGeneration int64  `json:"-"`
}
type Channel struct {
	ID         string `json:"id"`
	Name       string `json:"name"`
	Kind       string `json:"kind"`
	CategoryID string `json:"categoryId"`
	Archived   bool   `json:"archived"`
}
type Message struct {
	ID        string     `json:"id"`
	Sequence  int64      `json:"sequence"`
	ChannelID string     `json:"channelId"`
	AuthorID  string     `json:"authorId"`
	Nickname  string     `json:"nickname"`
	RequestID string     `json:"requestId"`
	Body      string     `json:"body"`
	CreatedAt time.Time  `json:"createdAt"`
	EditedAt  *time.Time `json:"editedAt,omitempty"`
	Revision  int64      `json:"revision"`
	// BodyRevision counts edits. An author passes it back with the next edit.
	BodyRevision int64 `json:"bodyRevision"`
	// Attachments is empty, not null, for a message without files.
	Attachments []Attachment `json:"attachments"`
	// Reactions is empty, not null, for a message without reactions.
	Reactions []Reaction `json:"reactions"`
	// Poll is absent for a message that is not a poll.
	Poll *Poll `json:"poll,omitempty"`
}
type State struct {
	Name          string `json:"name"`
	Configured    bool   `json:"configured"`
	OpenAdmission bool   `json:"openAdmission"`
}

func (s *Store) State(ctx context.Context) (State, error) {
	var state State
	err := s.Pool.QueryRow(ctx, "SELECT name,configured,open_admission FROM installation WHERE singleton").Scan(&state.Name, &state.Configured, &state.OpenAdmission)
	return state, err
}

// Setup serializes owner binding; provision must be idempotent at the AUTH service.
func (s *Store) Setup(ctx context.Context, name, nickname string, provision func(context.Context) (string, error)) error {
	tx, err := s.Pool.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	var configured bool
	if err = tx.QueryRow(ctx, "SELECT configured FROM installation WHERE singleton FOR UPDATE").Scan(&configured); err != nil {
		return err
	}
	if configured {
		return ErrConflict
	}
	subject, err := provision(ctx)
	if err != nil {
		return err
	}
	if _, err = tx.Exec(ctx, "INSERT INTO participants(id,nickname,role,auth_subject) VALUES($1,$2,'owner',$3)", uuid.New().String(), nickname, subject); err != nil {
		return err
	}
	for _, c := range []struct{ name, kind string }{{"general", "text"}, {"Lounge", "voice"}} {
		if _, err = tx.Exec(ctx, "INSERT INTO channels(id,name,kind) VALUES($1,$2,$3)", uuid.New().String(), c.name, c.kind); err != nil {
			return err
		}
	}
	if _, err = tx.Exec(ctx, "UPDATE installation SET configured=true,name=$1 WHERE singleton", name); err != nil {
		return err
	}
	return tx.Commit(ctx)
}
func newSecret() string        { var b [32]byte; _, _ = rand.Read(b[:]); return hex.EncodeToString(b[:]) }
func digest(raw string) []byte { d := sha256.Sum256([]byte(raw)); return d[:] }
func (s *Store) Guest(ctx context.Context, nickname, invite string, address netip.Addr) (Participant, string, error) {
	observedAt := time.Now()
	tx, err := s.Pool.Begin(ctx)
	if err != nil {
		return Participant{}, "", err
	}
	defer tx.Rollback(ctx)
	if err := lockGuestAddresses(ctx, tx, false); err != nil {
		return Participant{}, "", err
	}
	var configured, open bool
	if err = tx.QueryRow(ctx, "SELECT configured,open_admission FROM installation WHERE singleton FOR SHARE").Scan(&configured, &open); err != nil {
		return Participant{}, "", err
	}
	if !configured {
		return Participant{}, "", ErrNotConfigured
	}
	if err := checkGuestAddress(ctx, tx, address); err != nil {
		return Participant{}, "", err
	}
	if !open {
		tag, e := tx.Exec(ctx, `UPDATE invitations SET remaining=remaining-1
			WHERE token_hash=$1 AND (remaining IS NULL OR remaining>0)
			  AND (expires_at IS NULL OR expires_at>clock_timestamp()) AND NOT revoked`, digest(invite))
		if e != nil {
			return Participant{}, "", e
		}
		if tag.RowsAffected() != 1 {
			return Participant{}, "", ErrInvitation
		}
	}
	p := Participant{ID: uuid.New().String(), Nickname: nickname, Role: "participant"}
	secret := newSecret()
	if _, err = tx.Exec(ctx, "INSERT INTO participants(id,nickname,role,credential_hash,last_ip,last_ip_observed_at) VALUES($1,$2,$3,$4,$5,$6)", p.ID, p.Nickname, p.Role, digest(secret), address, observedAt); err != nil {
		return Participant{}, "", err
	}
	if err = tx.Commit(ctx); err != nil {
		return Participant{}, "", err
	}
	return p, secret, nil
}

// addressRefresh limits how often an unchanged guest address is written again.
const addressRefresh = time.Minute

// GuestIdentity recognizes a guest with one read. It writes only when the address
// changed or its last observation is older than addressRefresh.
func (s *Store) GuestIdentity(ctx context.Context, secret string, address netip.Addr) (Participant, error) {
	observedAt := time.Now()
	if len(secret) != 64 {
		return Participant{}, ErrDenied
	}
	var known bool
	var p Participant
	var banned bool
	err := s.Pool.QueryRow(ctx, `SELECT id::text,nickname,role,mic_muted,kick_generation,banned,
		COALESCE(last_ip=$2 AND last_ip_observed_at>$3,false) FROM participants
		WHERE credential_hash=$1 AND NOT EXISTS(SELECT FROM ip_blocks WHERE address=$2)`,
		digest(secret), address, observedAt.Add(-addressRefresh)).
		Scan(&p.ID, &p.Nickname, &p.Role, &p.MicMuted, &p.KickGeneration, &banned, &known)
	switch {
	case errors.Is(err, pgx.ErrNoRows):
		// Explain the refusal: the address may be blocked or the credential unknown.
		return Participant{}, cmp.Or(s.CheckGuestAddress(ctx, address), ErrDenied)
	case err != nil:
		return Participant{}, err
	case banned:
		return p, ErrBanned
	case known || !address.IsValid():
		return p, nil
	}
	return p, s.RecordGuestAddress(ctx, p, address, observedAt)
}

// RecordGuestAddress verifies a guest and preserves the newest address observation.
func (s *Store) RecordGuestAddress(ctx context.Context, guest Participant, address netip.Addr, observedAt time.Time) error {
	if !address.IsValid() {
		return nil
	}
	return pgx.BeginFunc(ctx, s.Pool, func(tx pgx.Tx) error {
		if err := lockGuestAddresses(ctx, tx, false); err != nil {
			return err
		}
		// Check the block list after acquiring the advisory lock. The row lock
		// keeps the membership decision and observation ordered with moderation.
		var blocked bool
		var banned *bool
		var kickGeneration *int64
		err := tx.QueryRow(ctx, `WITH address AS (
			SELECT EXISTS(SELECT FROM ip_blocks WHERE address=$2) AS blocked
		), guest AS (
			SELECT id,banned,kick_generation,last_ip_observed_at
			FROM participants,address WHERE id=$1 AND auth_subject IS NULL AND NOT address.blocked
			FOR UPDATE OF participants
		), recorded AS (
			UPDATE participants p SET last_ip=$2,last_ip_observed_at=$3
			FROM guest g WHERE p.id=g.id AND NOT g.banned AND g.kick_generation=$4
				AND (g.last_ip_observed_at IS NULL OR g.last_ip_observed_at<$3)
		)
		SELECT address.blocked,guest.banned,guest.kick_generation FROM address LEFT JOIN guest ON true`,
			guest.ID, address, observedAt, guest.KickGeneration).Scan(&blocked, &banned, &kickGeneration)
		if err != nil {
			return err
		}
		switch {
		case blocked:
			return ErrIPBlocked
		case banned == nil:
			return ErrDenied
		case *banned:
			return ErrBanned
		case *kickGeneration != guest.KickGeneration:
			return ErrConflict
		}
		return nil
	})
}
func (s *Store) AccountIdentity(ctx context.Context, subject string) (Participant, error) {
	return scanParticipant(s.Pool.QueryRow(ctx, "SELECT id::text,nickname,role,mic_muted,kick_generation,banned FROM participants WHERE auth_subject=$1", subject))
}

// EventAccess identifies one event stream by its membership and observed guest IP.
type EventAccess struct {
	Participant Participant
	Address     netip.Addr
}

// CheckEventAccess checks the stream's current membership and observed guest IP.
func (s *Store) CheckEventAccess(ctx context.Context, guest Participant, address netip.Addr) error {
	results, err := s.CheckEventAccesses(ctx, []EventAccess{{guest, address}})
	if err != nil {
		return err
	}
	return results[0]
}

// CheckEventAccesses checks every stream with one query. The slice holds one
// decision per entry; the error means that no decision could be made.
func (s *Store) CheckEventAccesses(ctx context.Context, entries []EventAccess) ([]error, error) {
	ids := make([]string, len(entries))
	addresses := make([]netip.Addr, len(entries))
	for i, entry := range entries {
		ids[i], addresses[i] = entry.Participant.ID, entry.Address
	}
	rows, err := s.Pool.Query(ctx, `SELECT p.kick_generation,p.banned,
		EXISTS(SELECT FROM ip_blocks b WHERE b.address=r.address)
		FROM unnest($1::uuid[],$2::inet[]) WITH ORDINALITY r(id,address,position)
		LEFT JOIN participants p ON p.id=r.id ORDER BY r.position`, ids, addresses)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	results := make([]error, 0, len(entries))
	for rows.Next() {
		var generation *int64
		var banned *bool
		var blocked bool
		if err := rows.Scan(&generation, &banned, &blocked); err != nil {
			return nil, err
		}
		var denial error
		switch {
		case generation == nil || banned == nil:
			denial = ErrDenied
		case *banned:
			denial = ErrBanned
		case *generation != entries[len(results)].Participant.KickGeneration:
			denial = ErrKicked
		case blocked:
			denial = ErrIPBlocked
		}
		results = append(results, denial)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	if len(results) != len(entries) {
		return nil, errors.New("incomplete event access result")
	}
	return results, nil
}
func scanParticipant(row pgx.Row) (Participant, error) {
	var p Participant
	var banned bool
	err := row.Scan(&p.ID, &p.Nickname, &p.Role, &p.MicMuted, &p.KickGeneration, &banned)
	if errors.Is(err, pgx.ErrNoRows) {
		err = ErrDenied
	} else if err == nil && banned {
		err = ErrBanned
	}
	return p, err
}
func owner(ctx context.Context, tx pgx.Tx, id string) error {
	var role string
	err := tx.QueryRow(ctx, "SELECT role FROM participants WHERE id=$1 AND NOT banned FOR SHARE", id).Scan(&role)
	if errors.Is(err, pgx.ErrNoRows) || err == nil && role != "owner" {
		return ErrDenied
	}
	return err
}
