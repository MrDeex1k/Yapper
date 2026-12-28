package httpapi

import "net/http"

func (a *CommunityAPI) searchMessages(w http.ResponseWriter, r *http.Request) {
	if _, err := r.Cookie(a.cookieName()); err != nil && r.Header.Get("Authorization") == "" {
		fail(w, 401, "access_denied")
		return
	}
	p, ok := a.require(w, r)
	if !ok || !allowRequest(w, &a.searchLimit, p.participant.ID, 60, 20) {
		return
	}
	var input struct {
		Query     string `json:"query"`
		ChannelID string `json:"channelId"`
		Before    int64  `json:"before"`
	}
	if !decode(w, r, &input) {
		return
	}
	if input.ChannelID != "" && !validID(input.ChannelID) || input.Before < 0 {
		fail(w, 400, "invalid_request")
		return
	}
	page, err := a.store.SearchMessages(r.Context(), input.Query, input.ChannelID, input.Before)
	if err != nil {
		resultError(w, err)
		return
	}
	writeJSON(w, 200, page)
}
