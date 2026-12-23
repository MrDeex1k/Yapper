// Package identity verifies registered-account identity at the AUTH boundary.
package identity

import (
	"context"
	"crypto/ed25519"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"sync"
	"time"

	"github.com/golang-jwt/jwt/v5"
	"github.com/lestrrat-go/jwx/v3/jwk"
)

var (
	ErrUnauthorized = errors.New("invalid identity token")
	// ErrUnavailable means the token could not be judged, so it is neither accepted nor denied.
	ErrUnavailable = errors.New("authentication service unavailable")
)

const refreshInterval = 5 * time.Second

// Verifier trusts exactly one configured issuer and JWKS URL. Roles are checked separately.
type Verifier struct {
	issuer      string
	audience    string
	endpoint    string
	client      *http.Client
	mu          sync.Mutex
	keys        jwk.Set
	expires     time.Time
	lastAttempt time.Time
	lastFailure error
	refreshDone chan struct{}
}

func NewVerifier(issuer, audience, endpoint string) (*Verifier, error) {
	for _, raw := range []string{issuer, endpoint} {
		u, err := url.Parse(raw)
		if err != nil || u.Host == "" || u.User != nil || u.Fragment != "" || (u.Scheme != "https" && u.Scheme != "http") {
			return nil, errors.New("invalid authentication URL")
		}
	}
	if audience == "" {
		return nil, errors.New("authentication audience is required")
	}
	return &Verifier{issuer: issuer, audience: audience, endpoint: endpoint, client: &http.Client{
		Timeout:       refreshInterval,
		CheckRedirect: func(*http.Request, []*http.Request) error { return errors.New("JWKS redirects are disabled") },
	}}, nil
}

type Account struct {
	jwt.RegisteredClaims
	SessionID string `json:"sid"`
}

func (v *Verifier) Verify(ctx context.Context, raw string) (string, error) {
	account, err := v.VerifyAccount(ctx, raw)
	if err != nil {
		return "", err
	}
	return account.Subject, nil
}

func (v *Verifier) VerifyAccount(ctx context.Context, raw string) (Account, error) {
	if len(raw) == 0 || len(raw) > 8192 {
		return Account{}, ErrUnauthorized
	}
	claims := new(Account)
	token, err := jwt.ParseWithClaims(raw, claims, func(token *jwt.Token) (any, error) {
		kid, ok := token.Header["kid"].(string)
		if !ok || kid == "" || len(kid) > 128 {
			return nil, ErrUnauthorized
		}
		return v.key(ctx, kid)
	}, jwt.WithValidMethods([]string{"EdDSA"}), jwt.WithIssuer(v.issuer), jwt.WithAudience(v.audience), jwt.WithExpirationRequired(), jwt.WithIssuedAt(), jwt.WithLeeway(5*time.Second))
	if errors.Is(err, ErrUnavailable) {
		return Account{}, err
	}
	if err != nil || !token.Valid || claims.Subject == "" {
		return Account{}, ErrUnauthorized
	}
	return *claims, nil
}

func (v *Verifier) key(ctx context.Context, kid string) (ed25519.PublicKey, error) {
	v.mu.Lock()
	now := time.Now()
	if v.keys != nil && now.Before(v.expires) {
		if key, ok := v.keys.LookupKeyID(kid); ok {
			v.mu.Unlock()
			return exportKey(key)
		}
	}
	done := v.refreshDone
	if done == nil {
		// Bound refresh attempts even when attackers supply arbitrary unknown key IDs.
		if now.Sub(v.lastAttempt) < refreshInterval {
			err := v.lastFailure
			v.mu.Unlock()
			if err != nil {
				return nil, err
			}
			return nil, ErrUnauthorized
		}
		v.lastAttempt = now
		done = make(chan struct{})
		v.refreshDone = done
		// Every waiting request shares this fetch, so none of them may cancel it.
		go v.refresh(context.WithoutCancel(ctx), done)
	}
	v.mu.Unlock()
	select {
	case <-ctx.Done():
		return nil, fmt.Errorf("%w: %w", ErrUnavailable, context.Cause(ctx))
	case <-done:
		return v.cachedKey(kid)
	}
}

func (v *Verifier) refresh(ctx context.Context, done chan struct{}) {
	keys, err := v.fetchKeys(ctx)
	v.mu.Lock()
	defer v.mu.Unlock()
	if err == nil {
		v.keys = keys
		v.expires = time.Now().Add(5 * time.Minute)
	} else {
		err = fmt.Errorf("%w: JWKS: %w", ErrUnavailable, err)
	}
	v.lastFailure = err
	v.refreshDone = nil
	close(done)
}

func (v *Verifier) cachedKey(kid string) (ed25519.PublicKey, error) {
	v.mu.Lock()
	fresh := v.keys != nil && time.Now().Before(v.expires)
	failure := v.lastFailure
	var key jwk.Key
	var ok bool
	if fresh {
		key, ok = v.keys.LookupKeyID(kid)
	}
	v.mu.Unlock()
	if !ok {
		// A key missing from an outdated set may exist, so only a successful refresh can deny it.
		if failure != nil {
			return nil, failure
		}
		return nil, ErrUnauthorized
	}
	return exportKey(key)
}

func (v *Verifier) fetchKeys(ctx context.Context) (jwk.Set, error) {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, v.endpoint, nil)
	if err != nil {
		return nil, err
	}
	response, err := v.client.Do(req)
	if err != nil {
		return nil, err
	}
	defer func() { _ = response.Body.Close() }()
	if response.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("status %d", response.StatusCode)
	}
	data, err := io.ReadAll(io.LimitReader(response.Body, 65537))
	if err != nil {
		return nil, err
	}
	if len(data) > 65536 {
		return nil, errors.New("key set is too large")
	}
	keys, err := jwk.Parse(data)
	if err != nil || keys.Len() == 0 || keys.Len() > 16 {
		return nil, errors.New("invalid key set")
	}
	return keys, nil
}

func exportKey(key jwk.Key) (ed25519.PublicKey, error) {
	var raw ed25519.PublicKey
	if err := jwk.Export(key, &raw); err != nil || len(raw) != ed25519.PublicKeySize {
		return nil, ErrUnauthorized
	}
	return raw, nil
}
