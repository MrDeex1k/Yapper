package httpapi

import (
	"context"
	"log/slog"
	"net/http"
	"net/url"
	"strconv"
	"time"

	"github.com/MrDeex1k/Yapper/server/internal/community"
)

func (a *CommunityAPI) messageRoutes() {
	a.mux.HandleFunc("POST /api/v1/messages/search", a.searchMessages)
	a.mux.HandleFunc("GET /api/v1/channels/{id}/messages", a.history)
	a.mux.HandleFunc("POST /api/v1/channels/{id}/messages", a.send)
	a.mux.HandleFunc("POST /api/v1/channels/{id}/polls", a.sendPoll)
	a.mux.HandleFunc("GET /api/v1/channels/{id}/timeline", a.timeline)
	a.mux.HandleFunc("GET /api/v1/channels/{id}/messages/changes", a.messageChanges)
	a.mux.HandleFunc("POST /api/v1/channels/{id}/messages/{message}/edit", a.editMessage)
	a.mux.HandleFunc("POST /api/v1/channels/{id}/messages/{message}/delete", a.deleteMessage)
	a.mux.HandleFunc("POST /api/v1/channels/{id}/messages/{message}/reactions", a.setReaction)
	a.mux.HandleFunc("POST /api/v1/channels/{id}/messages/{message}/votes", a.setVote)
	a.mux.HandleFunc("POST /api/v1/channels/{id}/messages/{message}/close", a.closePoll)
	a.mux.HandleFunc("POST /api/v1/channels/{id}/read", a.markRead)
	a.mux.HandleFunc("GET /api/v1/message-retention", a.messageRetention)
	a.mux.HandleFunc("POST /api/v1/message-retention", a.setMessageRetention)
}

func parseCursor(query url.Values, name string, minValue int64) (int64, bool) {
	if len(query[name]) > 1 {
		return 0, false
	}
	if !query.Has(name) {
		return 0, true
	}
	cursor, err := strconv.ParseInt(query.Get(name), 10, 64)
	if err != nil || cursor < minValue {
		return 0, false
	}
	return cursor, true
}

func historyCursor(w http.ResponseWriter, r *http.Request, name string) (int64, bool) {
	query, err := url.ParseQuery(r.URL.RawQuery)
	if err != nil || !validID(r.PathValue("id")) {
		fail(w, 400, "invalid_request")
		return 0, false
	}
	cursor, ok := parseCursor(query, name, 0)
	if !ok {
		fail(w, 400, "invalid_request")
		return 0, false
	}
	return cursor, true
}

func (a *CommunityAPI) timeline(w http.ResponseWriter, r *http.Request) {
	if _, ok := a.require(w, r); !ok {
		return
	}
	query, err := url.ParseQuery(r.URL.RawQuery)
	count := 0
	for _, name := range []string{"before", "after", "around"} {
		if query.Has(name) {
			count++
		}
	}
	channelID := r.PathValue("id")
	if err != nil || count > 1 || !validID(channelID) {
		fail(w, 400, "invalid_request")
		return
	}
	cursor := community.HistoryCursor{}
	for _, field := range []struct {
		name     string
		minValue int64
		value    *int64
	}{{"before", 0, &cursor.Before}, {"after", 1, &cursor.After}, {"around", 1, &cursor.Around}} {
		value, ok := parseCursor(query, field.name, field.minValue)
		if !ok {
			fail(w, 400, "invalid_request")
			return
		}
		*field.value = value
	}
	result, err := a.store.HistoryPage(r.Context(), channelID, cursor)
	if err != nil {
		resultError(w, err)
		return
	}
	writeJSON(w, 200, result)
}

func (a *CommunityAPI) messageChanges(w http.ResponseWriter, r *http.Request) {
	if _, ok := a.require(w, r); !ok {
		return
	}
	after, ok := historyCursor(w, r, "after")
	if !ok {
		return
	}
	changes, err := a.store.MessageChanges(r.Context(), r.PathValue("id"), after)
	if err != nil {
		resultError(w, err)
		return
	}
	writeJSON(w, 200, struct {
		Changes []community.MessageChange `json:"changes"`
	}{changes})
}

func (a *CommunityAPI) editMessage(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	channel, id := r.PathValue("id"), r.PathValue("message")
	var input struct {
		Body         string `json:"body"`
		BodyRevision *int64 `json:"bodyRevision"`
	}
	if !decode(w, r, &input) {
		return
	}
	if !validID(channel) || !validID(id) || !validText(input.Body, 0, 2000) || input.BodyRevision == nil || *input.BodyRevision < 0 {
		fail(w, 400, "invalid_message")
		return
	}
	changed, err := a.store.EditMessage(r.Context(), p.participant.ID, channel, id, input.Body, *input.BodyRevision)
	a.messageResult(w, channel, changed, err)
}

func (a *CommunityAPI) deleteMessage(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	channel, id := r.PathValue("id"), r.PathValue("message")
	var input struct{}
	if !decode(w, r, &input) {
		return
	}
	if !validID(channel) || !validID(id) {
		fail(w, 400, "invalid_request")
		return
	}
	changed, err := a.store.DeleteMessage(r.Context(), p.participant.ID, channel, id)
	if err == nil {
		a.wakeCleanup()
	}
	a.messageResult(w, channel, changed, err)
}

func (a *CommunityAPI) setReaction(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok || !allowRequest(w, &a.reactionLimit, p.participant.ID, reactionsPerMinute, reactionBurst) {
		return
	}
	channel, id := r.PathValue("id"), r.PathValue("message")
	var input struct {
		Emoji  string `json:"emoji"`
		Active *bool  `json:"active"`
	}
	if !decode(w, r, &input) {
		return
	}
	if !validID(channel) || !validID(id) || input.Active == nil || !community.ValidReaction(input.Emoji) {
		fail(w, 400, "invalid_request")
		return
	}
	changed, err := a.store.SetReaction(r.Context(), p.participant.ID, channel, id, input.Emoji, *input.Active)
	a.messageResult(w, channel, changed, err)
}

// markRead tells the other devices of the same participant that a channel was read.
func (a *CommunityAPI) markRead(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	channel := r.PathValue("id")
	var input struct {
		Sequence int64 `json:"sequence"`
	}
	if !decode(w, r, &input) {
		return
	}
	if !validID(channel) || input.Sequence < 1 {
		fail(w, 400, "invalid_request")
		return
	}
	position, err := a.store.MarkRead(r.Context(), p.participant.ID, channel, input.Sequence)
	if err != nil {
		resultError(w, err)
		return
	}
	if position > 0 {
		a.publish("channel.read", channelReadPayload{ChannelID: channel, Sequence: position}, p.participant.ID)
	}
	writeJSON(w, 200, map[string]bool{"saved": true})
}

func (a *CommunityAPI) messageResult(w http.ResponseWriter, channel string, changed bool, err error) {
	if err != nil {
		resultError(w, err)
		return
	}
	if changed {
		a.messagesChanged(channel)
	}
	writeJSON(w, 200, map[string]bool{"saved": true})
}

func (a *CommunityAPI) messagesChanged(channel string) {
	a.broadcast("messages.changed", messagesChangedPayload{ChannelID: channel})
}

func (a *CommunityAPI) messageRetention(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	days, err := a.store.MessageRetention(r.Context(), p.participant.ID)
	a.retentionResult(w, days, err)
}

func (a *CommunityAPI) setMessageRetention(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	var input struct {
		Days *int `json:"days"`
	}
	if !decode(w, r, &input) {
		return
	}
	if input.Days == nil || *input.Days < 0 || *input.Days > community.MaxRetentionDays {
		fail(w, 400, "invalid_request")
		return
	}
	err := a.store.SetMessageRetention(r.Context(), p.participant.ID, *input.Days)
	a.retentionResult(w, *input.Days, err)
}

func (a *CommunityAPI) retentionResult(w http.ResponseWriter, days int, err error) {
	if err != nil {
		resultError(w, err)
		return
	}
	writeJSON(w, 200, map[string]int{"days": days})
}

// RunMessageCleanup purges deleted channels, expires old messages, and deletes files that
// nothing refers to from startup, and removes inactive guests and ended invitations once a day.
// It yields between bounded passes.
func (a *CommunityAPI) RunMessageCleanup(ctx context.Context) {
	tick := time.NewTicker(time.Minute)
	defer tick.Stop()
	var swept time.Time
	for {
		a.purgeChannels(ctx)
		a.expireMessages(ctx)
		a.removeAttachments(ctx)
		if time.Since(swept) >= 24*time.Hour {
			swept = time.Now()
			a.sweepIdentities(ctx)
			check, cancel := context.WithTimeout(ctx, cleanupPass)
			if drift, err := a.store.RepairAttachmentUsage(check); err != nil && ctx.Err() == nil {
				slog.Warn("attachment usage check failed", "error", err)
			} else if drift != 0 {
				slog.Warn("attachment usage repaired", "drift_bytes", drift)
			}
			cancel()
		}
		select {
		case <-ctx.Done():
			return
		case <-tick.C:
		case <-a.purge:
		}
	}
}

const cleanupPass = 15 * time.Second

// sweepIdentities removes guests who can no longer return and invitations that ended.
func (a *CommunityAPI) sweepIdentities(ctx context.Context) {
	pass, cancel := context.WithTimeout(ctx, cleanupPass)
	defer cancel()
	invitations, err := a.store.RemoveEndedInvitations(pass)
	var guests int64
	for more := err == nil; more && err == nil; {
		var removed int64
		removed, more, err = a.store.RemoveInactiveGuests(pass)
		guests += removed
	}
	if err != nil && ctx.Err() == nil {
		slog.Warn("identity cleanup interrupted", "error", err)
	}
	if guests+invitations > 0 {
		slog.Info("identity cleanup finished", "guests", guests, "invitations", invitations)
	}
}

func (a *CommunityAPI) purgeChannels(ctx context.Context) {
	pass, cancel := context.WithTimeout(ctx, cleanupPass)
	defer cancel()
	for more := true; more && pass.Err() == nil; {
		var err error
		if more, err = a.store.PurgeDeletedChannels(pass); err != nil && ctx.Err() == nil {
			slog.Warn("deleted channel purge interrupted", "error", err)
		}
	}
}

func (a *CommunityAPI) expireMessages(ctx context.Context) {
	pass, cancel := context.WithTimeout(ctx, cleanupPass)
	defer cancel()
	// Clients fetch all changes of a channel at once, so one notice per pass is enough.
	changed := map[string]struct{}{}
	defer func() {
		for channel := range changed {
			a.messagesChanged(channel)
		}
	}()
	for pass.Err() == nil {
		channel, err := a.store.ExpireMessages(pass)
		if err != nil {
			if ctx.Err() == nil {
				slog.Warn("message retention pass interrupted", "error", err)
			}
			return
		}
		if channel == "" {
			return
		}
		changed[channel] = struct{}{}
	}
}
