package httpapi

import (
	"strings"
	"testing"
)

func TestSearchRequests(t *testing.T) {
	f := newAttachmentFixture(t)
	r := f.request("POST", "/api/v1/messages/search", "", strings.NewReader(`{"query":"hello"}`), "Content-Type", "application/json")
	r.Header.Del("Cookie")
	res, _ := f.do(r)
	if res.StatusCode != 401 {
		t.Fatalf("no session status=%d", res.StatusCode)
	}
	guest, other := f.guest("reader"), f.guest("other")
	for _, body := range []string{`{"query":"ab"}`, `{"query":"+++"}`, `{"query":"hello","before":-1}`, `{"query":"hello","channelId":"bad"}`} {
		f.post("/api/v1/messages/search", guest, body, 400, "invalid_request")
	}
	for range 16 {
		f.post("/api/v1/messages/search", guest, `{"query":"hello"}`, 200, "")
	}
	f.post("/api/v1/messages/search", guest, `{"query":"hello"}`, 429, "try_later")
	f.post("/api/v1/messages/search", other, `{"query":"hello"}`, 200, "")
}
