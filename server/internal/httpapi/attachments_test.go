package httpapi

import (
	"bytes"
	"context"
	"encoding/json/v2"
	"errors"
	"fmt"
	"image"
	"image/jpeg"
	"io"
	"net/http"
	"net/http/httptest"
	"net/http/httputil"
	"net/netip"
	"net/url"
	"os"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
	"uuid"

	"github.com/MrDeex1k/Yapper/server/internal/community"
	"github.com/MrDeex1k/Yapper/server/internal/objects"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

const attachmentOrigin = "http://localhost:5173"

type attachmentFixture struct {
	t       *testing.T
	api     *CommunityAPI
	store   *community.Store
	files   *objects.Store
	url     string
	owner   string
	channel string
}

// newAttachmentFixture starts the API with its own schema and bucket.
func newAttachmentFixture(t *testing.T) *attachmentFixture {
	t.Helper()
	dsn, endpoint := os.Getenv("TEST_DATABASE_URL"), os.Getenv("TEST_S3_URL")
	if dsn == "" || endpoint == "" {
		t.Skip("TEST_DATABASE_URL and TEST_S3_URL are required")
	}
	admin, err := pgxpool.New(t.Context(), dsn)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(admin.Close)
	name := uuid.New().String()
	schema := pgx.Identifier{"files_" + name}.Sanitize()
	if _, err := admin.Exec(t.Context(), "CREATE SCHEMA "+schema); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _, _ = admin.Exec(context.Background(), "DROP SCHEMA "+schema+" CASCADE") })
	config, err := pgxpool.ParseConfig(dsn)
	if err != nil {
		t.Fatal(err)
	}
	config.ConnConfig.RuntimeParams["search_path"] = schema
	pool, err := pgxpool.NewWithConfig(t.Context(), config)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(pool.Close)
	f := &attachmentFixture{t: t, store: &community.Store{Pool: pool}}
	if err := f.store.Migrate(t.Context()); err != nil {
		t.Fatal(err)
	}
	if err := f.store.Setup(t.Context(), "Test", "owner", func(context.Context) (string, error) { return "subject", nil }); err != nil {
		t.Fatal(err)
	}
	owner, err := f.store.AccountIdentity(t.Context(), "subject")
	if err != nil {
		t.Fatal(err)
	}
	f.owner = owner.ID
	channels, err := f.store.Channels(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	for _, channel := range channels {
		if channel.Kind == "text" {
			f.channel = channel.ID
		}
	}
	f.files, err = objects.New(objects.Config{
		Endpoint: endpoint, Region: "us-east-1", Bucket: "test-" + name,
		AccessKey: os.Getenv("TEST_S3_ACCESS_KEY"), SecretKey: os.Getenv("TEST_S3_SECRET_KEY"),
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(f.files.Close)
	f.api, err = NewCommunity(f.store, nil, nil, CommunityConfig{
		Files: f.files, Origin: attachmentOrigin, SetupToken: strings.Repeat("a", 64), SetupExpires: time.Now().Add(time.Hour),
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(f.api.Close)
	server := httptest.NewServer(f.api)
	t.Cleanup(server.Close)
	t.Cleanup(http.DefaultClient.CloseIdleConnections)
	f.url = server.URL
	return f
}

func (f *attachmentFixture) guest(name string) string {
	f.t.Helper()
	invite, err := f.store.Invite(f.t.Context(), f.owner, community.InvitationOptions{MaxUses: 1})
	if err != nil {
		f.t.Fatal(err)
	}
	_, credential, err := f.store.Guest(f.t.Context(), name, invite, netip.Addr{})
	if err != nil {
		f.t.Fatal(err)
	}
	return credential
}

func (f *attachmentFixture) request(method, path, guest string, body io.Reader, header ...string) *http.Request {
	f.t.Helper()
	r, err := http.NewRequestWithContext(f.t.Context(), method, f.url+path, body)
	if err != nil {
		f.t.Fatal(err)
	}
	r.Header.Set("Origin", attachmentOrigin)
	for i := 0; i < len(header); i += 2 {
		r.Header.Set(header[i], header[i+1])
	}
	r.AddCookie(&http.Cookie{Name: "yapper_guest", Value: guest})
	return r
}

func (f *attachmentFixture) do(r *http.Request) (*http.Response, []byte) {
	f.t.Helper()
	res, err := http.DefaultClient.Do(r)
	if err != nil {
		f.t.Fatal(err)
	}
	defer res.Body.Close()
	data, err := io.ReadAll(res.Body)
	if err != nil {
		f.t.Fatal(err)
	}
	return res, data
}

// post sends JSON and checks the status and, for an error, its code.
func (f *attachmentFixture) post(path, guest, body string, status int, code string) []byte {
	f.t.Helper()
	res, data := f.do(f.request("POST", path, guest, strings.NewReader(body), "Content-Type", "application/json"))
	f.expect(res, data, status, code)
	return data
}

func (f *attachmentFixture) expect(res *http.Response, data []byte, status int, code string) {
	f.t.Helper()
	if res.StatusCode != status || code != "" && !bytes.Contains(data, []byte(`"`+code+`"`)) {
		f.t.Fatalf("%s %s = %d %.200s, want %d %s", res.Request.Method, res.Request.URL.Path, res.StatusCode, data, status, code)
	}
}

func (f *attachmentFixture) reserve(guest, name string, size int) string {
	f.t.Helper()
	return f.attachment(f.post(attachmentsPath, guest, fmt.Sprintf(`{"name":%q,"size":%d}`, name, size), 201, "")).ID
}

func (f *attachmentFixture) attachment(data []byte) community.Attachment {
	f.t.Helper()
	var file community.Attachment
	if err := json.Unmarshal(data, &file); err != nil {
		f.t.Fatal(err)
	}
	return file
}

func contentPath(id string) string { return attachmentsPath + "/" + id + "/content" }

func (f *attachmentFixture) put(guest, id string, content []byte, status int, code string) community.Attachment {
	f.t.Helper()
	res, data := f.do(f.request("PUT", contentPath(id), guest, bytes.NewReader(content)))
	f.expect(res, data, status, code)
	if status != 200 {
		return community.Attachment{}
	}
	return f.attachment(data)
}

func (f *attachmentFixture) send(guest, body string, files ...string) community.Message {
	f.t.Helper()
	input, err := json.Marshal(map[string]any{"requestId": uuid.New().String(), "body": body, "attachments": files})
	if err != nil {
		f.t.Fatal(err)
	}
	var message community.Message
	if err := json.Unmarshal(f.post("/api/v1/channels/"+f.channel+"/messages", guest, string(input), 200, ""), &message); err != nil {
		f.t.Fatal(err)
	}
	return message
}

func (f *attachmentFixture) stored(id string) bool {
	f.t.Helper()
	object, err := f.files.Open(f.t.Context(), id)
	if errors.Is(err, objects.ErrMissing) {
		return false
	}
	if err != nil {
		f.t.Fatal(err)
	}
	_ = object.Close()
	return true
}

func photo(t *testing.T) []byte {
	t.Helper()
	var b bytes.Buffer
	if err := jpeg.Encode(&b, image.NewGray(image.Rect(0, 0, 40, 24)), nil); err != nil {
		t.Fatal(err)
	}
	// A comment holds personal data as EXIF does.
	comment := append([]byte{0xff, 0xfe, 0, 2 + 13}, "GPS 52.2 21.0"...)
	return append(append(append([]byte{}, b.Bytes()[:2]...), comment...), b.Bytes()[2:]...)
}

func TestAttachmentUploadAndDownload(t *testing.T) {
	f := newAttachmentFixture(t)
	author, reader := f.guest("author"), f.guest("reader")
	original, text := photo(t), []byte("0123456789")
	picture := f.put(author, f.reserve(author, "góry.jpg", len(original)), original, 200, "")
	if picture.Image == nil || *picture.Image != (community.AttachmentImage{Type: "image/jpeg", Width: 40, Height: 24}) ||
		picture.Size != int64(len(original)-17) {
		t.Fatalf("picture: %+v", picture)
	}
	notes := f.put(author, f.reserve(author, "../a\u202eb\n.txt", len(text)), text, 200, "")
	if notes.Name != ".._ab.txt" || notes.Image != nil {
		t.Fatalf("notes: %+v", notes)
	}
	empty := f.put(author, f.reserve(author, "empty", 0), nil, 200, "")

	res, data := f.do(f.request("GET", contentPath(picture.ID), reader, nil))
	f.expect(res, data, 410, "attachment_unavailable")
	res, data = f.do(f.request("GET", contentPath(picture.ID), "", nil))
	f.expect(res, data, 403, "")
	message := f.send(author, "", picture.ID, notes.ID, empty.ID)
	if len(message.Attachments) != 3 || message.Attachments[0].ID != picture.ID {
		t.Fatalf("message: %+v", message)
	}

	res, data = f.do(f.request("GET", contentPath(picture.ID), reader, nil))
	f.expect(res, nil, 200, "")
	if bytes.Contains(data, []byte("GPS")) || int64(len(data)) != picture.Size {
		t.Error("personal data was served")
	}
	for name, want := range map[string]string{
		"Content-Type":            "image/jpeg",
		"Content-Disposition":     "attachment; filename*=utf-8''g%C3%B3ry.jpg",
		"Content-Security-Policy": "sandbox; default-src 'none'",
		"X-Content-Type-Options":  "nosniff",
		"Cache-Control":           "no-store",
	} {
		if got := res.Header.Get(name); got != want {
			t.Errorf("%s = %q, want %q", name, got, want)
		}
	}
	res, data = f.do(f.request("GET", contentPath(notes.ID), reader, nil, "Range", "bytes=4-"))
	f.expect(res, data, 206, "")
	if string(data) != "456789" || res.Header.Get("Content-Type") != "application/octet-stream" {
		t.Errorf("range: %q as %s", data, res.Header.Get("Content-Type"))
	}
	if res, data = f.do(f.request("GET", contentPath(empty.ID), reader, nil)); res.StatusCode != 200 || len(data) != 0 {
		t.Errorf("empty file: %d %q", res.StatusCode, data)
	}
}

func TestAttachmentRequestsAreChecked(t *testing.T) {
	f := newAttachmentFixture(t)
	guest, other := f.guest("guest"), f.guest("other")
	for body, want := range map[string]struct {
		status int
		code   string
	}{
		`{"name":"","size":1}`:                                 {400, "invalid_request"},
		`{"name":"..","size":1}`:                               {400, "invalid_request"},
		`{"name":"a"}`:                                         {400, "invalid_request"},
		`{"name":"a","size":-1}`:                               {400, "invalid_request"},
		`{"name":"a","size":104857601}`:                        {413, "attachment_too_large"},
		`{"name":"` + strings.Repeat("a", 256) + `","size":1}`: {400, "invalid_request"},
	} {
		f.post(attachmentsPath, guest, body, want.status, want.code)
	}
	f.reserve(guest, "largest", community.MaxAttachmentSize)

	id := f.reserve(guest, "notes", 3)
	f.put(guest, "wrong", []byte("abc"), 400, "invalid_request")
	f.put(guest, id, []byte("abcd"), 400, "invalid_request")
	f.put(other, id, []byte("abc"), 410, "attachment_unavailable")
	r := f.request("PUT", contentPath(id), guest, strings.NewReader("abc"), "Origin", "https://evil.invalid")
	res, data := f.do(r)
	f.expect(res, data, 403, "origin_denied")
	channel := "/api/v1/channels/" + f.channel + "/messages"
	send := func(files string) string {
		return fmt.Sprintf(`{"requestId":"%s","body":"","attachments":[%s]}`, uuid.New(), files)
	}
	f.post(channel, guest, send(`"`+id+`"`), 410, "attachment_unavailable")
	f.post(channel, guest, send(""), 400, "invalid_message")
	f.post(channel, guest, send(`"`+id+`","`+id+`"`), 400, "invalid_message")
	f.post(channel, guest, send(`"`+strings.Join([]string{uuid.New().String(), uuid.New().String(), uuid.New().String(), uuid.New().String(), uuid.New().String()}, `","`)+`"`), 400, "invalid_message")
	f.put(guest, id, []byte("abc"), 200, "")
	f.post(channel, guest, send(`"`+id+`"`), 200, "")

	damaged := f.reserve(guest, "photo.jpg", 100)
	content := photo(t)
	f.put(guest, damaged, content[:100], 400, "invalid_image")
	f.post(attachmentsPath+"/"+damaged+"/delete", guest, "{}", 200, "")
	f.put(guest, damaged, content[:100], 410, "attachment_unavailable")

	res, data = f.do(f.request("GET", "/api/v1/attachment-storage", guest, nil))
	f.expect(res, data, 403, "access_denied")
	f.post("/api/v1/attachment-storage", guest, `{"limitBytes":1}`, 403, "access_denied")
	f.post("/api/v1/attachment-storage", guest, `{}`, 400, "invalid_request")
	if _, err := f.store.SetAttachmentLimit(t.Context(), f.owner, 0); err != nil {
		t.Fatal(err)
	}
	f.post(attachmentsPath, guest, `{"name":"a","size":1}`, 409, "storage_full")
	f.api.config.Files = nil
	f.post(attachmentsPath, guest, `{"name":"a","size":1}`, 503, "storage_unavailable")
	res, data = f.do(f.request("GET", contentPath(id), guest, nil))
	f.expect(res, data, 503, "storage_unavailable")
}

func TestAttachmentUploadCanBeRepeated(t *testing.T) {
	f := newAttachmentFixture(t)
	guest := f.guest("guest")
	content := bytes.Repeat([]byte("yapper!\n"), (12<<20)/8)
	id := f.reserve(guest, "large.bin", len(content))

	// A client that lost its connection leaves a request that waits for more data.
	reader, writer := io.Pipe()
	stalled := f.request("PUT", contentPath(id), guest, reader)
	stalled.ContentLength = int64(len(content))
	var group sync.WaitGroup
	defer group.Wait()
	defer writer.Close()
	group.Go(func() {
		if res, err := http.DefaultClient.Do(stalled); err == nil {
			res.Body.Close()
			if res.StatusCode < 400 {
				t.Errorf("the replaced upload returned %d", res.StatusCode)
			}
		}
	})
	if _, err := writer.Write(content[:1<<20]); err != nil {
		t.Fatal(err)
	}
	first := f.put(guest, id, content, 200, "")
	again := f.put(guest, id, content, 200, "")
	if first != again || first.Size != int64(len(content)) {
		t.Fatalf("repeated upload: %+v, %+v", first, again)
	}
	f.send(guest, "", id)
	res, data := f.do(f.request("GET", contentPath(id), guest, nil))
	f.expect(res, nil, 200, "")
	if !bytes.Equal(data, content) {
		t.Fatal("the content changed")
	}
}

func TestConcurrentTransfersAreBounded(t *testing.T) {
	var s slots
	for range uploadsPerParticipant {
		if !s.take("a", uploadsPerParticipant, 4) {
			t.Fatal("slot refused")
		}
	}
	if s.take("a", uploadsPerParticipant, 4) || !s.take("b", uploadsPerParticipant, 4) || s.take("c", uploadsPerParticipant, 4) {
		t.Fatal("limits ignored")
	}
	s.release("a")
	if !s.take("c", uploadsPerParticipant, 4) {
		t.Fatal("released slot refused")
	}
	s.release("b")
	if _, ok := s.active["b"]; ok || s.total != 3 {
		t.Fatalf("slots: %+v", s.active)
	}
}

func TestAttachmentCleanupPassesFailedRemoval(t *testing.T) {
	endpoint, err := url.Parse(os.Getenv("TEST_S3_URL"))
	if err != nil || endpoint.Host == "" {
		t.Skip("TEST_S3_URL is required")
	}
	var refused atomic.Value
	refused.Store("none")
	// The signature covers the host that the client used, so the proxy keeps it.
	proxy := &httputil.ReverseProxy{Rewrite: func(r *httputil.ProxyRequest) {
		r.SetURL(endpoint)
		r.Out.Host = r.In.Host
	}}
	store := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method == http.MethodDelete && strings.HasSuffix(r.URL.Path, refused.Load().(string)) {
			w.WriteHeader(http.StatusForbidden)
			return
		}
		proxy.ServeHTTP(w, r)
	}))
	t.Cleanup(store.Close)
	t.Setenv("TEST_S3_URL", store.URL)

	f := newAttachmentFixture(t)
	guest := f.guest("guest")
	var ids []string
	for i := range 12 {
		id := f.put(guest, f.reserve(guest, fmt.Sprint("file", i), 3), []byte("abc"), 200, "").ID
		f.post(attachmentsPath+"/"+id+"/delete", guest, "{}", 200, "")
		ids = append(ids, id)
	}
	used := func() int64 {
		t.Helper()
		storage, err := f.store.AttachmentStorage(t.Context(), f.owner)
		if err != nil {
			t.Fatal(err)
		}
		return storage.UsedBytes
	}
	// The oldest file comes first, so its failure would hold up all the others.
	refused.Store(ids[0])
	f.api.removeAttachments(t.Context())
	for i, id := range ids {
		if got := f.stored(id); got != (i == 0) {
			t.Errorf("object %d exists=%t", i, got)
		}
	}
	if got := used(); got != 3 {
		t.Fatalf("%d bytes charged, want 3 for the object that remains", got)
	}

	refused.Store("none")
	f.api.removeAttachments(t.Context())
	if !f.stored(ids[0]) {
		t.Fatal("the failed removal was not deferred")
	}
	if _, err := f.store.Pool.Exec(t.Context(), "UPDATE attachments SET deleted_at=now() WHERE id=$1", ids[0]); err != nil {
		t.Fatal(err)
	}
	f.api.removeAttachments(t.Context())
	if f.stored(ids[0]) || used() != 0 {
		t.Fatalf("the retry kept the object or its %d bytes", used())
	}
}

func TestAttachmentCleanup(t *testing.T) {
	f := newAttachmentFixture(t)
	guest := f.guest("guest")
	upload := func(name string) string {
		return f.put(guest, f.reserve(guest, name, 3), []byte("abc"), 200, "").ID
	}
	sent, kept, discarded, unsent := upload("sent"), upload("kept"), upload("discarded"), upload("unsent")
	message := f.send(guest, "", sent)
	later := f.send(guest, "", kept)
	f.post(attachmentsPath+"/"+discarded+"/delete", guest, "{}", 200, "")
	f.post("/api/v1/channels/"+f.channel+"/messages/"+message.ID+"/delete", guest, "{}", 200, "")

	// An active upload keeps its object until it ends.
	active := f.reserve(guest, "active", 3)
	_, end, err := f.api.beginUpload(t.Context(), active)
	if err != nil {
		t.Fatal(err)
	}
	if err := f.files.Put(t.Context(), active, strings.NewReader("abc"), 3); err != nil {
		t.Fatal(err)
	}
	f.post(attachmentsPath+"/"+active+"/delete", guest, "{}", 200, "")
	f.api.removeAttachments(t.Context())
	for id, want := range map[string]bool{sent: false, kept: true, discarded: false, unsent: true, active: true} {
		if got := f.stored(id); got != want {
			t.Errorf("object %s exists=%t, want %t", id, got, want)
		}
	}
	end()

	ctx, stop := context.WithCancel(t.Context())
	var worker sync.WaitGroup
	defer worker.Wait()
	defer stop()
	worker.Go(func() { f.api.RunMessageCleanup(ctx) })
	removed := func(id string) {
		t.Helper()
		for deadline := time.Now().Add(10 * time.Second); f.stored(id); time.Sleep(20 * time.Millisecond) {
			if time.Now().After(deadline) {
				t.Fatal("the worker kept the object")
			}
		}
	}
	removed(active)
	// Deleting a message frees its space without waiting for the next tick.
	f.post("/api/v1/channels/"+f.channel+"/messages/"+later.ID+"/delete", guest, "{}", 200, "")
	removed(kept)
}
