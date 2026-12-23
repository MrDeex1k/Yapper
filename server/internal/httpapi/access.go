package httpapi

import (
	"context"
	"errors"
	"log/slog"
	"time"

	"github.com/MrDeex1k/Yapper/server/internal/community"
	"github.com/MrDeex1k/Yapper/server/internal/identity"
)

const (
	// eventQueue absorbs message bursts; a stream that falls further behind is disconnected.
	eventQueue = 256
	// accessGrace is how long a stream may stay open while access cannot be confirmed.
	accessGrace        = 15 * time.Second
	accessCheckTimeout = 3 * time.Second
)

// accessDenied separates a decision against the stream from a failure to decide.
func accessDenied(err error) bool {
	return errors.Is(err, community.ErrDenied) || errors.Is(err, community.ErrBanned) ||
		errors.Is(err, community.ErrKicked) || errors.Is(err, community.ErrIPBlocked) ||
		errors.Is(err, identity.ErrUnauthorized)
}

// RunEventAccess rechecks every open event stream once per second. Streams close
// themselves when this worker cannot confirm their access within accessGrace.
func (a *CommunityAPI) RunEventAccess(ctx context.Context) {
	ticker := time.NewTicker(time.Second)
	defer ticker.Stop()
	failing := false
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			err := a.checkStreams(ctx, true)
			if ctx.Err() == nil && (err != nil) != failing {
				failing = err != nil
				if failing {
					slog.Warn("event access checks unavailable", "error", err)
				} else {
					slog.Info("event access checks recovered")
				}
			}
		}
	}
}

// checkStreams closes streams that lost access. Account streams are confirmed
// only when their AUTH session was checked too.
func (a *CommunityAPI) checkStreams(ctx context.Context, sessions bool) error {
	a.mu.Lock()
	streams := make([]*stream, 0, len(a.streams))
	for s := range a.streams {
		streams = append(streams, s)
	}
	a.mu.Unlock()
	if len(streams) == 0 {
		return nil
	}
	entries := make([]community.EventAccess, len(streams))
	for i, s := range streams {
		entries[i] = community.EventAccess{Participant: s.who.participant, Address: s.who.address}
	}
	started := time.Now()
	bounded, cancel := context.WithTimeout(ctx, accessCheckTimeout)
	results, err := a.store.CheckEventAccesses(bounded, entries)
	cancel()
	if err != nil {
		return err
	}
	var guests, staff []*stream
	var accounts []identity.Account
	for i, s := range streams {
		switch {
		case results[i] != nil:
			s.deny(results[i])
		case s.who.account == nil:
			guests = append(guests, s)
		default:
			staff = append(staff, s)
			accounts = append(accounts, *s.who.account)
		}
	}
	a.confirm(guests, started)
	if !sessions || len(staff) == 0 {
		return nil
	}
	bounded, cancel = context.WithTimeout(ctx, accessCheckTimeout)
	defer cancel()
	var active []*stream
	for i, result := range a.auth.CheckSessionsActive(bounded, accounts) {
		switch {
		case result == nil:
			active = append(active, staff[i])
		case accessDenied(result):
			staff[i].deny(result)
		default:
			err = result
		}
	}
	a.confirm(active, started)
	return err
}

func (a *CommunityAPI) confirm(streams []*stream, at time.Time) {
	a.mu.Lock()
	defer a.mu.Unlock()
	for _, s := range streams {
		if at.After(s.confirmed) {
			s.confirmed = at
		}
	}
}

func (a *CommunityAPI) recentlyConfirmed(s *stream, now time.Time) bool {
	a.mu.Lock()
	defer a.mu.Unlock()
	return now.Sub(s.confirmed) < accessGrace
}
