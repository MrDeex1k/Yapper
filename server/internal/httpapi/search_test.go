package httpapi

import (
	"strconv"
	"strings"
	"testing"
)

func TestSearchRequests(t *testing.T) {
	f := newAttachmentFixture(t)
	r := f.request("POST", "/api/v1/messages/search", "", strings.NewReader(`{"query":"hello"}`), "Content-Type", "application/json")
	r.Header.Del("Cookie")
	res, body := f.do(r)
	if res.StatusCode != 403 || !strings.Contains(string(body), "access_denied") {
		t.Fatalf("no session: %d %s", res.StatusCode, body)
	}
	guest, other := f.guest("reader"), f.guest("other")
	for _, body := range []string{`{"query":"ab"}`, `{"query":"+++"}`, `{"query":"hel\u0000lo hello"}`, `{"query":"hello","before":-1}`, `{"query":"hello","channelId":""}`, `{"query":"hello","channelId":"bad"}`} {
		f.post("/api/v1/messages/search", guest, body, 400, "invalid_request")
	}
	for range searchBurst - 6 {
		f.post("/api/v1/messages/search", guest, `{"query":"hello"}`, 200, "")
	}
	f.post("/api/v1/messages/search", guest, `{"query":"hello"}`, 429, "try_later")
	f.post("/api/v1/messages/search", other, `{"query":"hello"}`, 200, "")
}

func TestSearchLeavesDatabaseConnectionsFree(t *testing.T) {
	f := newAttachmentFixture(t)
	guest, other := f.guest("reader"), f.guest("other")
	search := func(who string, status int, code string) {
		t.Helper()
		f.post("/api/v1/messages/search", who, `{"query":"hello"}`, status, code)
	}
	total := f.api.searchesTotal()
	if limit := int(f.store.Pool.Stat().MaxConns()); total < 1 || total > max(1, limit/2) {
		t.Fatalf("%d searches for %d connections", total, limit)
	}
	for i := range total {
		if !f.api.searchSlots.take(strconv.Itoa(i), searchesPerParticipant, total) {
			t.Fatalf("search %d of %d was refused", i+1, total)
		}
	}
	search(guest, 429, "try_later")
	// A request that is refused for its content does not need a free place.
	f.post("/api/v1/messages/search", guest, `{"query":"hello","before":-1}`, 400, "invalid_request")
	f.api.searchSlots.release("0")
	// Both take the same place, so each search gives it back.
	search(guest, 200, "")
	search(other, 200, "")
}
