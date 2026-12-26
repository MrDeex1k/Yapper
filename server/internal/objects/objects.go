// Package objects keeps attachment contents in an S3 compatible store.
package objects

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strings"
	"sync/atomic"

	"github.com/minio/minio-go/v7"
	"github.com/minio/minio-go/v7/pkg/credentials"
)

var (
	// ErrUnavailable reports a store that did not answer or refused the request.
	ErrUnavailable = errors.New("file store unavailable")
	// ErrMissing reports an object that the store does not have.
	ErrMissing = errors.New("file missing")
)

type Config struct{ Endpoint, Region, Bucket, AccessKey, SecretKey string }

type Store struct {
	client    *minio.Client
	transport *http.Transport
	config    Config
	ready     atomic.Bool
}

const (
	prefix = "attachments/"
	// partSize bounds the memory of one upload whose final size is not known yet.
	partSize = 5 << 20
)

// New checks the configuration. It does not contact the store.
func New(config Config) (*Store, error) {
	u, err := url.Parse(config.Endpoint)
	if err != nil || u.Host == "" || u.User != nil || u.RawQuery != "" || u.Fragment != "" ||
		strings.Trim(u.Path, "/") != "" || u.Scheme != "http" && u.Scheme != "https" {
		return nil, errors.New("invalid S3 endpoint")
	}
	if config.Bucket == "" || config.Region == "" || config.AccessKey == "" || config.SecretKey == "" {
		return nil, errors.New("S3 bucket, region, and credentials are required")
	}
	transport, err := minio.DefaultTransport(u.Scheme == "https")
	if err != nil {
		return nil, errors.New("invalid S3 configuration")
	}
	client, err := minio.New(u.Host, &minio.Options{
		Creds:      credentials.NewStaticV4(config.AccessKey, config.SecretKey, ""),
		Secure:     u.Scheme == "https",
		Transport:  transport,
		Region:     config.Region,
		MaxRetries: 3,
	})
	if err != nil {
		return nil, errors.New("invalid S3 configuration")
	}
	return &Store{client: client, transport: transport, config: config}, nil
}

// Close releases idle connections.
func (s *Store) Close() { s.transport.CloseIdleConnections() }

func unavailable(err error) error {
	switch {
	case err == nil:
		return nil
	case minio.ToErrorResponse(err).Code == minio.NoSuchKey:
		return fmt.Errorf("%w: %w", ErrMissing, err)
	}
	return fmt.Errorf("%w: %w", ErrUnavailable, err)
}

// Prepare creates the bucket if it does not exist.
func (s *Store) Prepare(ctx context.Context) error {
	if s.ready.Load() {
		return nil
	}
	exists, err := s.client.BucketExists(ctx, s.config.Bucket)
	if err == nil && !exists {
		err = s.client.MakeBucket(ctx, s.config.Bucket, minio.MakeBucketOptions{Region: s.config.Region})
	}
	if err == nil {
		s.ready.Store(true)
	}
	return unavailable(err)
}

// Check reports whether the store answers and has the bucket.
func (s *Store) Check(ctx context.Context) error {
	exists, err := s.client.BucketExists(ctx, s.config.Bucket)
	if err == nil && !exists {
		err = errors.New("bucket does not exist")
	}
	return unavailable(err)
}

// Put stores one object. A negative size means that it is not known in advance.
func (s *Store) Put(ctx context.Context, id string, content io.Reader, size int64) error {
	if err := s.Prepare(ctx); err != nil {
		return err
	}
	options := minio.PutObjectOptions{ContentType: "application/octet-stream"}
	if size < 0 {
		options.PartSize = partSize
	} else {
		options.DisableMultipart = true
	}
	_, err := s.client.PutObject(ctx, s.config.Bucket, prefix+id, content, size, options)
	return unavailable(err)
}

// Open returns the content of an object after checking that it exists.
func (s *Store) Open(ctx context.Context, id string) (io.ReadSeekCloser, error) {
	object, err := s.client.GetObject(ctx, s.config.Bucket, prefix+id, minio.GetObjectOptions{})
	if err != nil {
		return nil, unavailable(err)
	}
	if _, err := object.Stat(); err != nil {
		_ = object.Close()
		return nil, unavailable(err)
	}
	return object, nil
}

// Remove deletes an object. A missing object is not an error.
func (s *Store) Remove(ctx context.Context, id string) error {
	if err := s.Prepare(ctx); err != nil {
		return err
	}
	return unavailable(s.client.RemoveObject(ctx, s.config.Bucket, prefix+id, minio.RemoveObjectOptions{}))
}

// Abort deletes the parts of an upload that did not finish.
func (s *Store) Abort(ctx context.Context, id string) error {
	return unavailable(s.client.RemoveIncompleteUpload(ctx, s.config.Bucket, prefix+id))
}

// Empty reports whether the bucket holds no attachment.
func (s *Store) Empty(ctx context.Context) (bool, error) {
	if err := s.Prepare(ctx); err != nil {
		return false, err
	}
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	for object := range s.client.ListObjectsIter(ctx, s.config.Bucket, minio.ListObjectsOptions{Prefix: prefix, Recursive: true, MaxKeys: 1}) {
		return false, unavailable(object.Err)
	}
	return true, nil
}
