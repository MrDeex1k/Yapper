package httpapi

import (
	"context"
	"crypto/rand"
	"crypto/subtle"
	"encoding/hex"
	"encoding/json/v2"
	"errors"
	"io"
	"mime"
	"net"
	"net/http"
	"net/netip"
	"net/url"
	"slices"
	"strings"
	"sync"
	"time"
	"unicode"
	"unicode/utf8"
	"uuid"

	"github.com/MrDeex1k/Yapper/server/internal/community"
	"github.com/MrDeex1k/Yapper/server/internal/identity"
	"github.com/MrDeex1k/Yapper/server/internal/media"
	"github.com/MrDeex1k/Yapper/server/internal/objects"
	"github.com/coder/websocket"
)

type CommunityConfig struct {
	Media               *media.Service
	Files               *objects.Store // nil turns attachments off
	Origin              string
	SetupToken          string
	SetupExpires        time.Time
	TrustIngress        bool
	GuestJoinsPerMinute int
	MessagesPerMinute   int
}
type principal struct {
	participant community.Participant
	account     *identity.Account
	address     netip.Addr
}
type ticket struct {
	who     principal
	expires time.Time
}
type stream struct {
	connection *websocket.Conn
	queue      chan []byte
	who        principal
	deny       context.CancelCauseFunc
	confirmed  time.Time // guarded by CommunityAPI.mu
}
type CommunityAPI struct {
	store                                   *community.Store
	verifier                                *identity.Verifier
	auth                                    *identity.AuthClient
	config                                  CommunityConfig
	mux                                     *http.ServeMux
	mu                                      sync.Mutex
	tickets                                 map[string]ticket
	streams                                 map[*stream]struct{}
	closing                                 bool // guarded by mu
	serving                                 sync.WaitGroup
	purge                                   chan struct{} // wakes the maintenance worker before its next tick
	guestLimit                              requestLimit
	messageLimit                            requestLimit
	fileLimit                               requestLimit
	reactionLimit                           requestLimit
	voteLimit                               requestLimit
	searchLimit                             requestLimit
	uploads                                 map[string]*activeUpload // guarded by mu
	uploadSlots, downloadSlots, searchSlots slots
	traffic                                 traffic
}

const eventsPath = "/api/v1/events"

func NewCommunity(store *community.Store, verifier *identity.Verifier, auth *identity.AuthClient, config CommunityConfig) (*CommunityAPI, error) {
	u, err := url.Parse(config.Origin)
	if err != nil || u.Host == "" || u.User != nil || u.RawQuery != "" || u.Fragment != "" || u.Path != "" || u.Scheme != "https" && (u.Scheme != "http" || (u.Hostname() != "127.0.0.1" && u.Hostname() != "localhost")) {
		return nil, errors.New("invalid application origin")
	}
	if len(config.SetupToken) < 32 || config.SetupExpires.IsZero() {
		return nil, errors.New("setup token and expiry required")
	}
	a := &CommunityAPI{store: store, verifier: verifier, auth: auth, config: config, mux: http.NewServeMux(), tickets: map[string]ticket{}, streams: map[*stream]struct{}{}, uploads: map[string]*activeUpload{}, purge: make(chan struct{}, 1)}
	a.traffic.started = time.Now()
	a.mux.HandleFunc("POST /api/v1/voice/grant", a.voiceGrant)
	a.mux.HandleFunc("POST /api/v1/voice/leave", a.voiceLeave)
	if config.Media != nil {
		a.mux.Handle("/livekit/", config.Media)
	}
	a.catalogRoutes()
	a.mux.HandleFunc("GET /api/v1/state", a.state)
	a.mux.HandleFunc("GET /internal/live", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, http.StatusOK, map[string]bool{"live": true})
	})
	a.mux.HandleFunc("GET /internal/ready", a.ready)
	a.mux.HandleFunc("GET /internal/diagnostics", a.diagnostics)
	a.mux.HandleFunc("POST /api/v1/setup", a.setup)
	a.mux.HandleFunc("POST /api/v1/guests", a.join)
	a.mux.HandleFunc("GET /api/v1/me", a.me)
	a.mux.HandleFunc("POST /api/v1/admission", a.setAdmission)
	a.mux.HandleFunc("GET /api/v1/invitations", a.invitations)
	a.mux.HandleFunc("POST /api/v1/invitations", a.invite)
	a.mux.HandleFunc("POST /api/v1/invitations/{id}/revoke", a.revokeInvitation)
	a.moderationRoutes()
	a.messageRoutes()
	a.attachmentRoutes()
	a.mux.HandleFunc("POST /api/v1/events/ticket", a.issueTicket)
	a.mux.HandleFunc("GET "+eventsPath, a.events)
	a.mux.Handle("/", New(verifier))
	return a, nil
}
func (a *CommunityAPI) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("X-Content-Type-Options", "nosniff")
	if r.Method != http.MethodGet && r.Method != http.MethodHead && r.Header.Get("Origin") != a.config.Origin {
		fail(w, http.StatusForbidden, "origin_denied")
		return
	}
	address := a.clientAddress(r)
	if a.config.TrustIngress && !address.IsValid() && !strings.HasPrefix(r.URL.Path, "/internal/") {
		fail(w, 403, "access_denied")
		return
	}
	a.serveRequest(w, r.WithContext(identity.WithClientAddress(r.Context(), address)))
}

func (a *CommunityAPI) clientAddress(r *http.Request) netip.Addr {
	raw, _, _ := net.SplitHostPort(r.RemoteAddr)
	if a.config.TrustIngress {
		values := r.Header.Values("X-Yapper-Client-IP")
		if len(values) != 1 {
			return netip.Addr{}
		}
		raw = values[0]
	}
	address, _ := netip.ParseAddr(raw)
	return address.Unmap().WithZone("")
}
func fail(w http.ResponseWriter, status int, code string) {
	writeJSON(w, status, map[string]string{"code": code})
}
func resultError(w http.ResponseWriter, err error) {
	switch {
	case errors.Is(err, community.ErrBanned):
		fail(w, 403, "participant_banned")
	case errors.Is(err, community.ErrIPBlocked):
		fail(w, 403, "ip_blocked")
	case errors.Is(err, community.ErrNoGuestIP):
		fail(w, 409, "ip_unavailable")
	case errors.Is(err, community.ErrInvitation):
		fail(w, 403, "invalid_invitation")
	case errors.Is(err, community.ErrArchived):
		fail(w, 403, "channel_archived")
	case errors.Is(err, community.ErrDenied), errors.Is(err, identity.ErrUnauthorized), errors.Is(err, community.ErrKicked):
		fail(w, 403, "access_denied")
	case errors.Is(err, community.ErrConflict), errors.Is(err, identity.ErrAccountConflict):
		fail(w, 409, "conflict")
	case errors.Is(err, community.ErrMessageGone):
		fail(w, 410, "message_gone")
	case errors.Is(err, community.ErrPollClosed):
		fail(w, 409, "poll_closed")
	case errors.Is(err, community.ErrInvalidQuery), errors.Is(err, community.ErrInvalidCursor), errors.Is(err, community.ErrNoPoll):
		fail(w, 400, "invalid_request")
	case errors.Is(err, community.ErrEmptyMessage), errors.Is(err, community.ErrPollEdit):
		fail(w, 400, "invalid_message")
	case errors.Is(err, community.ErrAttachmentGone), errors.Is(err, objects.ErrMissing):
		fail(w, 410, "attachment_unavailable")
	case errors.Is(err, community.ErrStorageFull):
		fail(w, 409, "storage_full")
	case errors.Is(err, community.ErrNotConfigured):
		fail(w, 409, "not_configured")
	default:
		if logged, ok := w.(*loggedResponse); ok {
			logged.cause = err
		}
		if errors.Is(err, objects.ErrUnavailable) {
			fail(w, 503, "storage_unavailable")
			return
		}
		fail(w, 503, "service_unavailable")
	}
}
func decode(w http.ResponseWriter, r *http.Request, value any) bool {
	media, params, err := mime.ParseMediaType(r.Header.Get("Content-Type"))
	if err != nil || media != "application/json" || params["charset"] != "" && strings.ToLower(params["charset"]) != "utf-8" || r.Header.Get("Content-Encoding") != "" {
		fail(w, 415, "unsupported_media")
		return false
	}
	body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, 8192))
	if err != nil {
		fail(w, 413, "request_too_large")
		return false
	}
	if err = json.Unmarshal(body, value, json.RejectUnknownMembers(true)); err != nil {
		fail(w, 400, "invalid_request")
		return false
	}
	return true
}
func validText(value string, min, max int) bool {
	if !utf8.ValidString(value) || strings.TrimSpace(value) != value {
		return false
	}
	n := utf8.RuneCountInString(value)
	if n < min || n > max {
		return false
	}
	for _, r := range value {
		if unicode.IsControl(r) && r != '\n' && r != '\t' {
			return false
		}
	}
	return true
}
func validID(value string) bool {
	u, err := uuid.Parse(value)
	return err == nil && u.String() == value && u != uuid.Nil()
}
func validAttachments(ids []string) bool {
	for i, id := range ids {
		if !validID(id) || slices.Contains(ids[:i], id) {
			return false
		}
	}
	return len(ids) <= community.MaxMessageAttachments
}
func validPassword(password string) bool {
	length := utf8.RuneCountInString(password)
	return length >= 12 && length <= 128
}

func (a *CommunityAPI) authenticate(r *http.Request) (principal, error) {
	if raw, ok := strings.CutPrefix(r.Header.Get("Authorization"), "Bearer "); ok {
		account, err := a.verifier.VerifyAccount(r.Context(), raw)
		if err != nil {
			return principal{}, err
		}
		if err = a.auth.CheckSessionActive(r.Context(), account); err != nil {
			return principal{}, err
		}
		p, err := a.store.AccountIdentity(r.Context(), account.Subject)
		return principal{participant: p, account: &account}, err
	}
	cookie, err := r.Cookie(a.cookieName())
	if err != nil {
		return principal{}, community.ErrDenied
	}
	address := identity.ClientAddress(r.Context())
	p, err := a.store.GuestIdentity(r.Context(), cookie.Value, address)
	return principal{participant: p, address: address}, err
}
func (a *CommunityAPI) require(w http.ResponseWriter, r *http.Request) (principal, bool) {
	p, err := a.authenticate(r)
	if err != nil {
		resultError(w, err)
		return principal{}, false
	}
	return p, true
}
func (a *CommunityAPI) cookieName() string {
	if strings.HasPrefix(a.config.Origin, "https:") {
		return "__Host-yapper_guest"
	}
	return "yapper_guest"
}
func (a *CommunityAPI) state(w http.ResponseWriter, r *http.Request) {
	state, err := a.store.State(r.Context())
	if err != nil {
		resultError(w, err)
		return
	}
	writeJSON(w, 200, state)
}
func (a *CommunityAPI) setup(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Token    string `json:"token"`
		Username string `json:"username"`
		Password string `json:"password"`
		Name     string `json:"name"`
	}
	if !decode(w, r, &body) {
		return
	}
	if time.Now().After(a.config.SetupExpires) || subtle.ConstantTimeCompare([]byte(body.Token), []byte(a.config.SetupToken)) != 1 {
		fail(w, 403, "setup_denied")
		return
	}
	if !validText(body.Name, 1, 64) || !accountName.MatchString(body.Username) || !validPassword(body.Password) {
		fail(w, 400, "invalid_request")
		return
	}
	err := a.store.Setup(r.Context(), body.Name, body.Username, func(ctx context.Context) (string, error) {
		return a.auth.BootstrapOwner(ctx, body.Username, body.Password)
	})
	if err != nil {
		resultError(w, err)
		return
	}
	writeJSON(w, 201, map[string]bool{"configured": true})
}
func (a *CommunityAPI) join(w http.ResponseWriter, r *http.Request) {
	if !allowRequest(w, &a.guestLimit, identity.ClientAddress(r.Context()).String(), a.config.GuestJoinsPerMinute, a.config.GuestJoinsPerMinute) {
		return
	}
	var body struct {
		Nickname   string `json:"nickname"`
		Invitation string `json:"invitation"`
	}
	if !decode(w, r, &body) {
		return
	}
	if !validText(body.Nickname, 1, 32) {
		fail(w, 400, "invalid_nickname")
		return
	}
	address := identity.ClientAddress(r.Context())
	// Retain valid identities and refuse to replace a credential that was banned.
	if cookie, err := r.Cookie(a.cookieName()); err == nil {
		p, err := a.store.GuestIdentity(r.Context(), cookie.Value, address)
		if err == nil {
			writeJSON(w, 200, p)
			return
		}
		if errors.Is(err, community.ErrBanned) || errors.Is(err, community.ErrIPBlocked) || !errors.Is(err, community.ErrDenied) {
			resultError(w, err)
			return
		}
	}
	p, secret, err := a.store.Guest(r.Context(), body.Nickname, body.Invitation, address)
	if err != nil {
		resultError(w, err)
		return
	}
	a.setGuestCookie(w, secret)
	writeJSON(w, 201, p)
}
func (a *CommunityAPI) setGuestCookie(w http.ResponseWriter, secret string) {
	http.SetCookie(w, &http.Cookie{Name: a.cookieName(), Value: secret, Path: "/", HttpOnly: true, Secure: strings.HasPrefix(a.config.Origin, "https:"), SameSite: http.SameSiteStrictMode, MaxAge: 365 * 24 * 3600})
}
func (a *CommunityAPI) me(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	catalog, err := a.store.Catalog(r.Context())
	if err != nil {
		resultError(w, err)
		return
	}
	unread, err := a.store.UnreadChannels(r.Context(), p.participant.ID)
	if err != nil {
		resultError(w, err)
		return
	}
	// Guests cannot sign in again, so every start extends the life of their identity.
	if p.account == nil {
		if cookie, err := r.Cookie(a.cookieName()); err == nil {
			a.setGuestCookie(w, cookie.Value)
		}
	}
	writeJSON(w, 200, currentUser{Participant: p.participant, Account: p.account != nil, Catalog: catalog, Unread: unread})
}
func (a *CommunityAPI) history(w http.ResponseWriter, r *http.Request) {
	if _, ok := a.require(w, r); !ok {
		return
	}
	id := r.PathValue("id")
	after, ok := historyCursor(w, r, "after")
	if !ok {
		return
	}
	messages, err := a.store.History(r.Context(), id, after)
	if err != nil {
		resultError(w, err)
		return
	}
	writeJSON(w, 200, map[string]any{"messages": messages})
}
func (a *CommunityAPI) send(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	if !allowRequest(w, &a.messageLimit, p.participant.ID, a.config.MessagesPerMinute, messageBurst) {
		return
	}
	id := r.PathValue("id")
	var body struct {
		RequestID   string   `json:"requestId"`
		Body        string   `json:"body"`
		Attachments []string `json:"attachments"`
	}
	if !decode(w, r, &body) {
		return
	}
	if !validID(id) || !validID(body.RequestID) || !validText(body.Body, 0, 2000) ||
		!validAttachments(body.Attachments) || body.Body == "" && len(body.Attachments) == 0 {
		fail(w, 400, "invalid_message")
		return
	}
	m, created, err := a.store.Send(r.Context(), p.participant.ID, id, body.RequestID, body.Body, body.Attachments)
	a.sendResult(w, m, created, err)
}

// sendResult announces a new message and answers its author.
func (a *CommunityAPI) sendResult(w http.ResponseWriter, m community.Message, created *community.CreatedMessage, err error) {
	if err != nil {
		resultError(w, err)
		return
	}
	if created != nil {
		a.broadcast("message.created", created)
	}
	writeJSON(w, 200, m)
}
func randomToken() string { var b [32]byte; _, _ = rand.Read(b[:]); return hex.EncodeToString(b[:]) }
func (a *CommunityAPI) issueTicket(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	now := time.Now()
	for k, t := range a.tickets {
		if t.expires.Before(now) {
			delete(a.tickets, k)
		}
	}
	if len(a.tickets) >= 4096 {
		fail(w, 429, "try_later")
		return
	}
	token := randomToken()
	a.tickets[token] = ticket{p, now.Add(10 * time.Second)}
	writeJSON(w, 201, map[string]string{"ticket": token})
}

const kickedCloseCode websocket.StatusCode = 4001

const (
	// heartbeatInterval is advertised in the ready event. A client that receives
	// nothing for longer than this can treat the connection as lost.
	heartbeatInterval = 20 * time.Second
	heartbeatTimeout  = 10 * time.Second
	// closeTimeout bounds how long a shutdown waits for closing handshakes.
	closeTimeout = 3 * time.Second
)

var (
	errRestarting = errors.New("server is restarting")
)

// keepAlive finds connections that died without a closing handshake.
func keepAlive(ctx context.Context, conn *websocket.Conn, interval, timeout time.Duration) error {
	ticker := time.NewTicker(interval)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return nil
		case <-ticker.C:
			bounded, cancel := context.WithTimeout(ctx, timeout)
			err := conn.Ping(bounded)
			cancel()
			if err != nil {
				return err
			}
		}
	}
}

// current checks the session itself: the short-lived token only had to be valid
// when the ticket was issued.
func (a *CommunityAPI) current(ctx context.Context, p principal) error {
	if err := a.store.CheckEventAccess(ctx, p.participant, p.address); err != nil {
		return err
	}
	if p.account != nil {
		return a.auth.CheckSessionActive(ctx, *p.account)
	}
	return nil
}

// admit confirms the ticket's holder at the address that opens the stream.
func (a *CommunityAPI) admit(r *http.Request, who *principal, observedAt time.Time) error {
	ctx, cancel := context.WithTimeout(r.Context(), requestTimeout)
	defer cancel()
	if who.account == nil {
		if err := a.store.CheckGuestAddress(ctx, who.address); err != nil {
			return err
		}
		who.address = identity.ClientAddress(ctx)
	}
	if err := a.current(ctx, *who); err != nil {
		return err
	}
	if who.account != nil {
		return nil
	}
	return a.store.RecordGuestAddress(ctx, who.participant, who.address, observedAt)
}
func (a *CommunityAPI) events(w http.ResponseWriter, r *http.Request) {
	observedAt := time.Now()
	if r.Header.Get("Origin") != a.config.Origin {
		fail(w, 403, "origin_denied")
		return
	}
	var token string
	for _, protocol := range strings.Split(r.Header.Get("Sec-WebSocket-Protocol"), ",") {
		if value, ok := strings.CutPrefix(strings.TrimSpace(protocol), "yapper.ticket."); ok {
			token = value
		}
	}
	a.mu.Lock()
	t, ok := a.tickets[token]
	delete(a.tickets, token)
	a.mu.Unlock()
	if !ok || time.Now().After(t.expires) {
		fail(w, 403, "access_denied")
		return
	}
	confirmed := time.Now()
	if err := a.admit(r, &t.who, observedAt); err != nil {
		resultError(w, err)
		return
	}
	origin, _ := url.Parse(a.config.Origin)
	conn, err := websocket.Accept(w, r, &websocket.AcceptOptions{Subprotocols: []string{"yapper.v1"}, OriginPatterns: []string{origin.Host}})
	if err != nil {
		return
	}
	defer conn.CloseNow()
	conn.SetReadLimit(1024)
	ctx := conn.CloseRead(r.Context())
	access, deny := context.WithCancelCause(ctx)
	defer deny(nil)
	s := &stream{connection: conn, queue: make(chan []byte, eventQueue), who: t.who, deny: deny, confirmed: confirmed}
	s.queue <- readyEvent()
	if !a.register(s) {
		_ = conn.Close(websocket.StatusServiceRestart, "restarting")
		return
	}
	defer a.unregister(s)
	go func() {
		if err := keepAlive(access, conn, heartbeatInterval, heartbeatTimeout); err != nil {
			deny(err)
		}
	}()
	// Recheck after registration so a ban racing the handshake cannot escape disconnect.
	recheck, cancel := context.WithTimeout(ctx, accessCheckTimeout)
	if err := a.current(recheck, t.who); accessDenied(err) {
		deny(err)
	}
	cancel()
	timer := time.NewTicker(time.Second)
	defer timer.Stop()
	beat := time.NewTimer(heartbeatInterval)
	defer beat.Stop()
	write := func(data []byte) error {
		writeCtx, cancel := context.WithTimeout(ctx, 5*time.Second)
		defer cancel()
		return conn.Write(writeCtx, websocket.MessageText, data)
	}
	for {
		select {
		case <-access.Done():
		case data := <-s.queue:
			// Denial wins over an event that was queued at the same time.
			if access.Err() != nil {
				break
			}
			if write(data) != nil {
				return
			}
			beat.Reset(heartbeatInterval)
		case <-beat.C:
			// Browsers cannot observe protocol pings, so clients also get an event.
			if write(heartbeat) != nil {
				return
			}
			beat.Reset(heartbeatInterval)
		case <-timer.C:
			if !a.recentlyConfirmed(s, time.Now()) {
				return
			}
		}
		if access.Err() != nil {
			switch cause := context.Cause(access); {
			case errors.Is(cause, community.ErrKicked):
				_ = conn.Close(kickedCloseCode, "kicked")
			case errors.Is(cause, errRestarting):
				_ = conn.Close(websocket.StatusServiceRestart, "restarting")
			}
			return
		}
	}
}
func (a *CommunityAPI) broadcast(kind string, payload any) { a.publish(kind, payload, "") }

// publish sends an event to the streams of one participant, or to everyone when the
// participant is empty.
func (a *CommunityAPI) publish(kind string, payload any, participant string) {
	data, err := encodeEvent(kind, payload)
	if err != nil {
		return
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	for s := range a.streams {
		if participant != "" && s.who.participant.ID != participant {
			continue
		}
		select {
		case s.queue <- data:
		default:
			_ = s.connection.CloseNow()
			delete(a.streams, s)
		}
	}
}

// register refuses streams that would outlive a shutdown.
func (a *CommunityAPI) register(s *stream) bool {
	a.mu.Lock()
	defer a.mu.Unlock()
	if a.closing {
		return false
	}
	a.serving.Add(1)
	a.streams[s] = struct{}{}
	return true
}

func (a *CommunityAPI) unregister(s *stream) {
	a.mu.Lock()
	delete(a.streams, s)
	a.mu.Unlock()
	a.serving.Done()
}

// Close tells every client that the server restarts and waits for the closing
// handshakes: http.Server.Shutdown does not wait for upgraded connections.
func (a *CommunityAPI) Close() {
	a.mu.Lock()
	a.closing = true
	for s := range a.streams {
		s.deny(errRestarting)
	}
	a.mu.Unlock()
	done := make(chan struct{})
	go func() { a.serving.Wait(); close(done) }()
	select {
	case <-done:
	case <-time.After(closeTimeout):
		a.mu.Lock()
		defer a.mu.Unlock()
		for s := range a.streams {
			_ = s.connection.CloseNow()
		}
	}
}

func (a *CommunityAPI) voiceGrant(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	if a.config.Media == nil {
		fail(w, 503, "media_unavailable")
		return
	}
	var body struct {
		ChannelID      string `json:"channelId"`
		ResumeIdentity string `json:"resumeIdentity"`
	}
	if !decode(w, r, &body) {
		return
	}
	if !validID(body.ChannelID) || len(body.ResumeIdentity) > 128 {
		fail(w, 400, "invalid_request")
		return
	}
	var subject, sessionID string
	if p.account != nil {
		subject = p.account.Subject
		sessionID = p.account.SessionID
	}
	grant, err := a.config.Media.Grant(r.Context(), p.participant, body.ChannelID, subject, sessionID, body.ResumeIdentity)
	if err != nil {
		resultError(w, err)
		return
	}
	writeJSON(w, 201, grant)
}
func (a *CommunityAPI) voiceLeave(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	var body struct {
		Identity string `json:"identity"`
	}
	if !decode(w, r, &body) {
		return
	}
	if len(body.Identity) > 128 {
		fail(w, 400, "invalid_request")
		return
	}
	if a.config.Media != nil {
		var err error
		if body.Identity == "" {
			err = a.config.Media.Revoke(r.Context(), p.participant.ID)
		} else {
			err = a.config.Media.Leave(r.Context(), p.participant.ID, body.Identity)
		}
		if err != nil {
			resultError(w, err)
			return
		}
	}
	writeJSON(w, 200, map[string]bool{"left": true})
}
