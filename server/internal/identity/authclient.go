package identity

import (
	"bytes"
	"context"
	"encoding/json/v2"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strings"
	"sync"
	"time"
)

var (
	ErrAccountConflict = errors.New("account already exists")
	// ErrRefused means AUTH answered that it did not carry out the request.
	ErrRefused = errors.New("request refused")
)

type AuthClient struct {
	base, secret string
	client       *http.Client
}

func NewAuthClient(base, secret string) (*AuthClient, error) {
	u, err := url.Parse(base)
	if err != nil || u.Host == "" || u.User != nil || u.RawQuery != "" || u.Fragment != "" || u.Path != "" && u.Path != "/" || (u.Scheme != "http" && u.Scheme != "https") || len(secret) < 32 {
		return nil, errors.New("invalid internal AUTH configuration")
	}
	return &AuthClient{base: strings.TrimRight(base, "/"), secret: secret, client: &http.Client{Timeout: 10 * time.Second, CheckRedirect: func(*http.Request, []*http.Request) error { return errors.New("redirect denied") }}}, nil
}
func (c *AuthClient) post(ctx context.Context, path string, body, result any) error {
	data, err := json.Marshal(body)
	if err != nil {
		return err
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, c.base+path, bytes.NewReader(data))
	if err != nil {
		return err
	}
	req.Header.Set("Authorization", "Bearer "+c.secret)
	req.Header.Set("Content-Type", "application/json")
	res, err := c.client.Do(req)
	if err != nil {
		return fmt.Errorf("%w: %w", ErrUnavailable, err)
	}
	defer res.Body.Close()
	if path == "/internal/moderators" && res.StatusCode == http.StatusConflict {
		return ErrAccountConflict
	}
	if res.StatusCode >= 400 && res.StatusCode < 500 {
		return fmt.Errorf("%w: %w: status %d", ErrUnavailable, ErrRefused, res.StatusCode)
	}
	if res.StatusCode != http.StatusOK {
		return fmt.Errorf("%w: status %d", ErrUnavailable, res.StatusCode)
	}
	data, err = io.ReadAll(io.LimitReader(res.Body, 8193))
	if err == nil && len(data) > 8192 {
		err = errors.New("response is too large")
	}
	if err == nil {
		err = json.Unmarshal(data, result)
	}
	if err != nil {
		return fmt.Errorf("%w: %w", ErrUnavailable, err)
	}
	return nil
}
func (c *AuthClient) CheckSessionActive(ctx context.Context, account Account) error {
	if account.SessionID == "" {
		return ErrUnauthorized
	}
	var result struct {
		Active bool `json:"active"`
	}
	err := c.post(ctx, "/internal/session-check", map[string]string{"subject": account.Subject, "sessionId": account.SessionID}, &result)
	if err != nil {
		return err
	}
	if !result.Active {
		return ErrUnauthorized
	}
	return nil
}

// CheckSessionsActive checks many sessions within one deadline and returns one result per account.
// Accounts that share a session, such as several tabs of one browser, share one request.
func (c *AuthClient) CheckSessionsActive(ctx context.Context, accounts []Account) []error {
	const parallel = 8
	type session struct{ subject, id string }
	sessions := make(map[session][]int, len(accounts))
	for i, account := range accounts {
		key := session{account.Subject, account.SessionID}
		sessions[key] = append(sessions[key], i)
	}
	results := make([]error, len(accounts))
	slots := make(chan struct{}, parallel)
	var checks sync.WaitGroup
	for _, indexes := range sessions {
		slots <- struct{}{}
		checks.Go(func() {
			defer func() { <-slots }()
			err := c.CheckSessionActive(ctx, accounts[indexes[0]])
			for _, i := range indexes {
				results[i] = err
			}
		})
	}
	checks.Wait()
	return results
}
func (c *AuthClient) BootstrapOwner(ctx context.Context, username, password string) (string, error) {
	return c.provision(ctx, "/internal/bootstrap", username, password)
}

func (c *AuthClient) ProvisionModerator(ctx context.Context, username, password string) (string, error) {
	return c.provision(ctx, "/internal/moderators", username, password)
}

// ReplacePassword sets a new password for a moderator account and ends its sessions.
func (c *AuthClient) ReplacePassword(ctx context.Context, subject, password string) error {
	var result struct {
		Revoked int `json:"revokedSessions"`
	}
	return c.post(ctx, "/internal/password", map[string]string{"subject": subject, "password": password}, &result)
}

// Ready reports whether AUTH answers and can reach its database.
func (c *AuthClient) Ready(ctx context.Context) error {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, c.base+"/readyz", nil)
	if err != nil {
		return err
	}
	res, err := c.client.Do(req)
	if err != nil {
		return fmt.Errorf("%w: %w", ErrUnavailable, err)
	}
	defer res.Body.Close()
	if res.StatusCode != http.StatusOK {
		return fmt.Errorf("%w: status %d", ErrUnavailable, res.StatusCode)
	}
	return nil
}

func (c *AuthClient) provision(ctx context.Context, path, username, password string) (string, error) {
	var result struct {
		Subject string `json:"subject"`
	}
	err := c.post(ctx, path, map[string]string{"username": username, "password": password}, &result)
	if err != nil {
		return "", err
	}
	if result.Subject == "" {
		return "", errors.New("empty account subject")
	}
	return result.Subject, nil
}
