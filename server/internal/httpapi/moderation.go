package httpapi

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"regexp"
	"strings"

	"github.com/MrDeex1k/Yapper/server/internal/community"
	"github.com/MrDeex1k/Yapper/server/internal/identity"
)

var accountName = regexp.MustCompile(`^[a-zA-Z0-9_]{3,32}$`)

func (a *CommunityAPI) moderationRoutes() {
	a.mux.HandleFunc("GET /api/v1/participants", a.members)
	a.mux.HandleFunc("GET /api/v1/moderation/audit", a.audit)
	a.mux.HandleFunc("POST /api/v1/moderators", a.provisionModerator)
	a.mux.HandleFunc("POST /api/v1/participants/{id}/password", a.resetPassword)
	a.mux.HandleFunc("POST /api/v1/participants/{id}/ban", a.ban)
	a.mux.HandleFunc("POST /api/v1/participants/{id}/moderate", a.moderate)
	a.mux.HandleFunc("POST /api/v1/participants/{id}/remove-from-voice", a.removeFromVoice)
}

func (a *CommunityAPI) members(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	query := r.URL.Query()
	view := query.Get("view")
	filter := community.MemberFilter{
		After: query.Get("after"), Target: query.Get("target"), Search: strings.TrimSpace(query.Get("q")),
		Role: query.Get("role"), RoleCandidates: view == "roles",
	}
	if filter.After != "" && !validID(filter.After) || filter.Target != "" && !validID(filter.Target) ||
		filter.Target != "" && (filter.After != "" || filter.RoleCandidates) ||
		view != "" && !filter.RoleCandidates || len(filter.Search) > 256 ||
		filter.Search != "" && !validText(filter.Search, 1, 256) ||
		!filter.RoleCandidates && (filter.Search != "" || filter.Role != "") ||
		filter.Role != "" && filter.Role != "participant" && filter.Role != "moderator" {
		fail(w, 400, "invalid_request")
		return
	}
	page, err := a.store.Members(r.Context(), p.participant.ID, filter)
	if err != nil {
		resultError(w, err)
		return
	}
	writeJSON(w, 200, page)
}

func (a *CommunityAPI) audit(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	events, err := a.store.Audit(r.Context(), p.participant.ID)
	if err != nil {
		resultError(w, err)
		return
	}
	writeJSON(w, 200, struct {
		Events []community.AuditEvent `json:"events"`
	}{events})
}

func (a *CommunityAPI) provisionModerator(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	var input struct {
		Username string `json:"username"`
		Password string `json:"password"`
	}
	if !decode(w, r, &input) {
		return
	}
	if !accountName.MatchString(input.Username) || !validPassword(input.Password) {
		fail(w, 400, "invalid_request")
		return
	}
	account, err := a.store.ProvisionModerator(r.Context(), p.participant.ID, input.Username, func(ctx context.Context) (string, error) {
		return a.auth.ProvisionModerator(ctx, input.Username, input.Password)
	})
	if err != nil {
		resultError(w, err)
		return
	}
	a.broadcast("members.changed", struct{}{})
	writeJSON(w, 200, struct {
		Saved bool `json:"saved"`
		community.ModeratorAccount
	}{Saved: true, Role: account.Role, Banned: account.Banned})
}

func (a *CommunityAPI) resetPassword(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	id := r.PathValue("id")
	var input struct {
		Password string `json:"password"`
	}
	if !decode(w, r, &input) {
		return
	}
	if !validID(id) || !validPassword(input.Password) {
		fail(w, 400, "invalid_request")
		return
	}
	err := a.store.ResetPassword(r.Context(), p.participant.ID, id, func(ctx context.Context, subject string) error {
		err := a.auth.ReplacePassword(ctx, subject, input.Password)
		if errors.Is(err, identity.ErrRefused) {
			return fmt.Errorf("%w: %w", community.ErrNotApplied, err)
		}
		return err
	})
	if err != nil {
		resultError(w, err)
		return
	}
	writeJSON(w, 200, map[string]bool{"saved": true})
}

func (a *CommunityAPI) ban(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	id := r.PathValue("id")
	if !validID(id) {
		fail(w, 400, "invalid_request")
		return
	}
	if a.applyModeration(w, r, p.participant.ID, id, community.Ban, false) {
		writeJSON(w, 200, map[string]bool{"banned": true})
	}
}

func (a *CommunityAPI) moderate(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	id := r.PathValue("id")
	var input struct {
		Action  community.ModerationAction `json:"action"`
		BlockIP bool                       `json:"blockIp"`
	}
	if !decode(w, r, &input) {
		return
	}
	if !validID(id) || !input.Action.Valid() || input.BlockIP && input.Action != community.Ban {
		fail(w, 400, "invalid_request")
		return
	}
	if a.applyModeration(w, r, p.participant.ID, id, input.Action, input.BlockIP) {
		writeJSON(w, 200, map[string]bool{"saved": true})
	}
}

func (a *CommunityAPI) applyModeration(w http.ResponseWriter, r *http.Request, actor, target string, action community.ModerationAction, blockIP bool) bool {
	sessions, err := a.store.Moderate(r.Context(), actor, target, action, blockIP)
	if err != nil {
		resultError(w, err)
		return false
	}
	// The action is committed, so a disconnecting moderator must not delay the cut-off.
	// The periodic check covers a failure here.
	recheck, cancel := context.WithTimeout(context.WithoutCancel(r.Context()), accessCheckTimeout)
	_ = a.checkStreams(recheck, false)
	cancel()
	a.broadcast("members.changed", struct{}{})
	if a.config.Media != nil {
		a.config.Media.FinishRevocations(r.Context(), sessions)
	}
	return true
}

func (a *CommunityAPI) removeFromVoice(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	target := r.PathValue("id")
	var body struct {
		ChannelID     string `json:"channelId"`
		MediaIdentity string `json:"mediaIdentity"`
	}
	if !decode(w, r, &body) {
		return
	}
	prefix, session, _ := strings.Cut(body.MediaIdentity, ":")
	if !validID(target) || !validID(body.ChannelID) || prefix != target || !validID(session) {
		fail(w, 400, "invalid_request")
		return
	}
	removed, err := a.store.RemoveFromVoice(r.Context(), p.participant.ID, target, body.ChannelID, body.MediaIdentity)
	if err != nil {
		resultError(w, err)
		return
	}
	if len(removed) != 0 {
		a.broadcast("members.changed", struct{}{})
		if a.config.Media != nil {
			a.config.Media.FinishPendingRemovals(r.Context(), removed)
		}
	}
	writeJSON(w, 200, map[string]bool{"saved": true, "removed": len(removed) != 0})
}
