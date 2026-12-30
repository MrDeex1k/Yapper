package httpapi

import (
	"net/http"
	"strings"
)

const (
	maxQuestion = 200
	minOptions  = 2
	maxOptions  = 10
	maxOption   = 80
)

func validLine(value string, limit int) bool {
	return validText(value, 1, limit) && !strings.ContainsAny(value, "\n\t\u2028\u2029")
}

func validOptions(options []string) bool {
	if len(options) < minOptions || len(options) > maxOptions {
		return false
	}
	seen := map[string]bool{}
	for _, option := range options {
		key := strings.ToLower(option)
		if !validLine(option, maxOption) || seen[key] {
			return false
		}
		seen[key] = true
	}
	return true
}

func (a *CommunityAPI) sendPoll(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok || !allowRequest(w, &a.messageLimit, p.participant.ID, a.config.MessagesPerMinute, messageBurst) {
		return
	}
	channel := r.PathValue("id")
	var input struct {
		RequestID string   `json:"requestId"`
		Question  string   `json:"question"`
		Options   []string `json:"options"`
	}
	if !decode(w, r, &input) {
		return
	}
	if !validID(channel) || !validID(input.RequestID) || !validLine(input.Question, maxQuestion) || !validOptions(input.Options) {
		fail(w, 400, "invalid_message")
		return
	}
	m, created, err := a.store.SendPoll(r.Context(), p.participant.ID, channel, input.RequestID, input.Question, input.Options)
	a.sendResult(w, m, created, err)
}

func (a *CommunityAPI) setVote(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok || !allowRequest(w, &a.voteLimit, p.participant.ID, votesPerMinute, voteBurst) {
		return
	}
	channel, id := r.PathValue("id"), r.PathValue("message")
	var input struct {
		Option *int  `json:"option"`
		Active *bool `json:"active"`
	}
	if !decode(w, r, &input) {
		return
	}
	if !validID(channel) || !validID(id) || input.Active == nil ||
		input.Option == nil || *input.Option < 0 || *input.Option >= maxOptions {
		fail(w, 400, "invalid_request")
		return
	}
	changed, err := a.store.SetVote(r.Context(), p.participant.ID, channel, id, *input.Option, *input.Active)
	a.messageResult(w, channel, changed, err)
}

func (a *CommunityAPI) closePoll(w http.ResponseWriter, r *http.Request) {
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
	changed, err := a.store.ClosePoll(r.Context(), p.participant.ID, channel, id)
	a.messageResult(w, channel, changed, err)
}
