package objects

import (
	"bytes"
	"context"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"testing"
	"testing/iotest"
	"uuid"

	"github.com/minio/minio-go/v7"
)

func TestConfiguration(t *testing.T) {
	valid := Config{"https://s3.example.invalid", "eu-central-1", "files", "key", "secret"}
	if _, err := New(valid); err != nil {
		t.Fatal(err)
	}
	for _, endpoint := range []string{"", "s3.example.invalid", "ftp://s3.example.invalid", "https://user@s3.example.invalid", "https://s3.example.invalid/path", "https://s3.example.invalid?x=1"} {
		config := valid
		config.Endpoint = endpoint
		if _, err := New(config); err == nil {
			t.Errorf("endpoint %q accepted", endpoint)
		}
	}
	for name, change := range map[string]func(*Config){
		"region": func(c *Config) { c.Region = "" }, "bucket": func(c *Config) { c.Bucket = "" },
		"access key": func(c *Config) { c.AccessKey = "" }, "secret key": func(c *Config) { c.SecretKey = "" },
	} {
		config := valid
		change(&config)
		if _, err := New(config); err == nil {
			t.Errorf("missing %s accepted", name)
		}
	}
}

func TestRefusedRequestIsUnavailable(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { w.WriteHeader(http.StatusForbidden) }))
	defer server.Close()
	store, err := New(Config{server.URL, "us-east-1", "files", "key", "secret"})
	if err != nil {
		t.Fatal(err)
	}
	for name, err := range map[string]error{
		"check": store.Check(t.Context()), "put": store.Put(t.Context(), "id", strings.NewReader("x"), 1), "remove": store.Remove(t.Context(), "id"),
	} {
		if !errors.Is(err, ErrUnavailable) || errors.Is(err, ErrMissing) {
			t.Errorf("%s: %v", name, err)
		}
	}
}

func testStore(t *testing.T) *Store {
	t.Helper()
	endpoint := os.Getenv("TEST_S3_URL")
	if endpoint == "" {
		t.Skip("TEST_S3_URL is required for file store integration")
	}
	store, err := New(Config{endpoint, "us-east-1", "test-" + uuid.New().String(), os.Getenv("TEST_S3_ACCESS_KEY"), os.Getenv("TEST_S3_SECRET_KEY")})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		ctx := context.Background()
		for object := range store.client.ListObjectsIter(ctx, store.config.Bucket, minio.ListObjectsOptions{Prefix: prefix, Recursive: true}) {
			_ = store.Remove(ctx, strings.TrimPrefix(object.Key, prefix))
		}
		_ = store.client.RemoveBucket(ctx, store.config.Bucket)
	})
	return store
}

func TestObjectLifecycle(t *testing.T) {
	store, ctx := testStore(t), t.Context()
	if err := store.Check(ctx); !errors.Is(err, ErrUnavailable) {
		t.Fatalf("check without a bucket: %v", err)
	}
	if empty, err := store.Empty(ctx); err != nil || !empty {
		t.Fatalf("empty=%t, %v", empty, err)
	}
	if err := store.Check(ctx); err != nil {
		t.Fatal(err)
	}
	// More than two parts, so that the upload of unknown size uses several.
	large := bytes.Repeat([]byte("0123456789abcdef"), (11<<20)/16)
	for id, put := range map[string]struct {
		content []byte
		size    int64
	}{"known": {large, int64(len(large))}, "unknown": {large, -1}, "nothing": {nil, 0}, "small": {[]byte("x"), -1}} {
		if err := store.Put(ctx, id, bytes.NewReader(put.content), put.size); err != nil {
			t.Fatalf("%s: %v", id, err)
		}
		object, err := store.Open(ctx, id)
		if err != nil {
			t.Fatalf("%s: %v", id, err)
		}
		got, err := io.ReadAll(object)
		if err != nil || !bytes.Equal(got, put.content) {
			t.Errorf("%s: read %d of %d bytes, %v", id, len(got), len(put.content), err)
		}
		if len(put.content) > 100 {
			if _, err := object.Seek(-6, io.SeekEnd); err != nil {
				t.Fatal(err)
			}
			if tail, err := io.ReadAll(object); err != nil || string(tail) != "abcdef" {
				t.Errorf("%s: tail %q, %v", id, tail, err)
			}
		}
		if err := object.Close(); err != nil {
			t.Error(err)
		}
	}
	if empty, err := store.Empty(ctx); err != nil || empty {
		t.Fatalf("empty=%t, %v", empty, err)
	}
	for range 2 {
		if err := store.Remove(ctx, "small"); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := store.Open(ctx, "small"); !errors.Is(err, ErrMissing) {
		t.Fatalf("removed object: %v", err)
	}
}

func TestInterruptedUploadLeavesNoObject(t *testing.T) {
	store, ctx := testStore(t), t.Context()
	lost := errors.New("client lost")
	source := io.MultiReader(bytes.NewReader(make([]byte, partSize+1)), iotest.ErrReader(lost))
	if err := store.Put(ctx, "partial", source, -1); !errors.Is(err, lost) {
		t.Fatalf("put: %v", err)
	}
	if err := store.Put(ctx, "short", strings.NewReader("abc"), 10); err == nil {
		t.Fatal("short content accepted")
	}
	if err := store.Abort(ctx, "partial"); err != nil {
		t.Fatal(err)
	}
	if empty, err := store.Empty(ctx); err != nil || !empty {
		t.Fatalf("empty=%t, %v", empty, err)
	}
	for part := range store.client.ListIncompleteUploads(ctx, store.config.Bucket, prefix, true) {
		t.Errorf("parts left: %+v", part)
	}
}
