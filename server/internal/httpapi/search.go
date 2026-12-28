package httpapi

import (
	"context"
	"net/http"
)

func (a *CommunityAPI) searchMessages(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok || !allowRequest(w, &a.searchLimit, p.participant.ID, searchesPerMinute, searchBurst) {
		return
	}
	if !a.searchSlots.take(p.participant.ID, searchesPerParticipant, searchesTotal) {
		w.Header().Set("Retry-After", "1")
		fail(w, http.StatusTooManyRequests, "try_later")
		return
	}
	defer a.searchSlots.release(p.participant.ID)
	var input struct {
		Query     string  `json:"query"`
		ChannelID *string `json:"channelId"`
		Before    int64   `json:"before"`
	}
	if !decode(w, r, &input) {
		return
	}
	channelID := ""
	if input.ChannelID != nil {
		if !validID(*input.ChannelID) {
			fail(w, 400, "invalid_request")
			return
		}
		channelID = *input.ChannelID
	}
	if input.Before < 0 {
		fail(w, 400, "invalid_request")
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), searchTimeout)
	defer cancel()
	page, err := a.store.SearchMessages(ctx, input.Query, channelID, input.Before)
	if err != nil {
		resultError(w, err)
		return
	}
	writeJSON(w, 200, page)
}
