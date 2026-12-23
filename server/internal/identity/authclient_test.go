package identity

import (
	"encoding/json/v2"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
)

func authClient(t *testing.T, handler http.HandlerFunc) *AuthClient {
	t.Helper()
	server := httptest.NewServer(handler)
	t.Cleanup(server.Close)
	client, err := NewAuthClient(server.URL, strings.Repeat("s", 32))
	if err != nil {
		t.Fatal(err)
	}
	return client
}

func TestSharedSessionsAreCheckedOnce(t *testing.T) {
	var mu sync.Mutex
	requests := map[string]int{}
	client := authClient(t, func(w http.ResponseWriter, r *http.Request) {
		var input struct {
			Subject   string `json:"subject"`
			SessionID string `json:"sessionId"`
		}
		if err := json.UnmarshalRead(r.Body, &input); err != nil {
			t.Error(err)
		}
		mu.Lock()
		requests[input.Subject+"/"+input.SessionID]++
		mu.Unlock()
		switch input.SessionID {
		case "live":
			_, _ = w.Write([]byte(`{"active":true}`))
		case "ended":
			_, _ = w.Write([]byte(`{"active":false}`))
		default:
			w.WriteHeader(http.StatusServiceUnavailable)
		}
	})
	accounts := []Account{
		{Subject: "a", SessionID: "live"}, {Subject: "b", SessionID: "ended"}, {Subject: "a", SessionID: "live"},
		{Subject: "b", SessionID: "live"}, {Subject: "c", SessionID: "down"}, {Subject: "b", SessionID: "ended"},
		{Subject: "a"},
	}
	want := []error{nil, ErrUnauthorized, nil, nil, ErrUnavailable, ErrUnauthorized, ErrUnauthorized}
	for i, err := range client.CheckSessionsActive(t.Context(), accounts) {
		if !errors.Is(err, want[i]) {
			t.Errorf("account %d: got %v, want %v", i, err, want[i])
		}
	}
	if len(requests) != 4 {
		t.Errorf("checked sessions: %v", requests)
	}
	for session, count := range requests {
		if count != 1 {
			t.Errorf("%s was checked %d times", session, count)
		}
	}
}

func TestReplacePasswordTellsRefusalFromUnknownOutcome(t *testing.T) {
	for _, test := range []struct {
		status  int
		refused bool
	}{{http.StatusNotFound, true}, {http.StatusBadRequest, true}, {http.StatusServiceUnavailable, false}, {http.StatusBadGateway, false}} {
		client := authClient(t, func(w http.ResponseWriter, _ *http.Request) { w.WriteHeader(test.status) })
		err := client.ReplacePassword(t.Context(), "subject", "password")
		if !errors.Is(err, ErrUnavailable) || errors.Is(err, ErrRefused) != test.refused {
			t.Errorf("status %d: %v", test.status, err)
		}
	}
}
