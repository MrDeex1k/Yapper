package httpapi

import (
	"bufio"
	"cmp"
	"context"
	"crypto/sha256"
	"errors"
	"io"
	"log/slog"
	"mime"
	"net/http"
	"path"
	"slices"
	"strings"
	"sync"
	"time"
	"unicode"
	"unicode/utf8"

	"github.com/MrDeex1k/Yapper/server/internal/community"
	"github.com/MrDeex1k/Yapper/server/internal/objects"
	"github.com/MrDeex1k/Yapper/server/internal/picture"
)

const (
	attachmentsPath = "/api/v1/attachments"
	contentPattern  = attachmentsPath + "/{id}/content"

	// transferStall ends a transfer that moves no data in either direction.
	transferStall = 30 * time.Second
	// transferLimit ends a transfer that is kept alive on purpose.
	transferLimit = 2 * time.Hour

	// An upload of an image holds one part of it in memory.
	uploadsPerParticipant   = 3
	uploadsTotal            = 24
	downloadsPerParticipant = 16
	downloadsTotal          = 128

	// Clients show the original image, so it has to fit into the memory of a phone.
	previewBytes  = 20 << 20
	previewPixels = 40_000_000
)

var errUploadReplaced = errors.New("a newer upload of the same file started")

func (a *CommunityAPI) attachmentRoutes() {
	a.mux.HandleFunc("POST "+attachmentsPath, a.reserveAttachment)
	a.mux.HandleFunc("PUT "+contentPattern, a.uploadAttachment)
	a.mux.HandleFunc("GET "+contentPattern, a.downloadAttachment)
	a.mux.HandleFunc("POST "+attachmentsPath+"/{id}/delete", a.discardAttachment)
	a.mux.HandleFunc("GET /api/v1/attachment-storage", a.attachmentStorage)
	a.mux.HandleFunc("POST /api/v1/attachment-storage", a.setAttachmentStorage)
}

// isTransfer reports whether a request moves a file, which takes as long as the
// client's connection needs.
func isTransfer(r *http.Request) bool {
	matched, _ := path.Match(attachmentsPath+"/*/content", r.URL.Path)
	return matched
}

// fileName removes everything that could mislead a reader or a file system. It returns
// an empty string for a name that cannot be used.
func fileName(raw string) string {
	if !utf8.ValidString(raw) {
		return ""
	}
	name := strings.TrimSpace(strings.Map(func(r rune) rune {
		switch {
		case unicode.IsControl(r), unicode.Is(unicode.Bidi_Control, r):
			return -1
		case r == '/', r == '\\':
			return '_'
		}
		return r
	}, raw))
	if strings.Trim(name, ".") == "" || utf8.RuneCountInString(name) > 255 {
		return ""
	}
	return name
}

func (a *CommunityAPI) reserveAttachment(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok || !allowRequest(w, &a.fileLimit, p.participant.ID, a.config.MessagesPerMinute, messageBurst) {
		return
	}
	var input struct {
		Name string `json:"name"`
		Size *int64 `json:"size"`
	}
	if !decode(w, r, &input) {
		return
	}
	name := fileName(input.Name)
	if name == "" || input.Size == nil || *input.Size < 0 {
		fail(w, 400, "invalid_request")
		return
	}
	if *input.Size > community.MaxAttachmentSize {
		fail(w, 413, "attachment_too_large")
		return
	}
	if a.config.Files == nil {
		resultError(w, objects.ErrUnavailable)
		return
	}
	file, replaced, err := a.store.ReserveAttachment(r.Context(), p.participant.ID, name, *input.Size)
	if replaced {
		a.wakeCleanup()
	}
	if err != nil {
		resultError(w, err)
		return
	}
	writeJSON(w, 201, file)
}

func (a *CommunityAPI) discardAttachment(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	var input struct{}
	if !decode(w, r, &input) {
		return
	}
	if !validID(r.PathValue("id")) {
		fail(w, 400, "invalid_request")
		return
	}
	if err := a.store.DiscardAttachment(r.Context(), p.participant.ID, r.PathValue("id")); err != nil {
		resultError(w, err)
		return
	}
	a.wakeCleanup()
	writeJSON(w, 200, map[string]bool{"saved": true})
}

func (a *CommunityAPI) attachmentStorage(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	storage, err := a.store.AttachmentStorage(r.Context(), p.participant.ID)
	storageResult(w, storage, err)
}

func (a *CommunityAPI) setAttachmentStorage(w http.ResponseWriter, r *http.Request) {
	p, ok := a.require(w, r)
	if !ok {
		return
	}
	var input struct {
		LimitBytes *int64 `json:"limitBytes"`
	}
	if !decode(w, r, &input) {
		return
	}
	if input.LimitBytes == nil || *input.LimitBytes < 0 || *input.LimitBytes > community.MaxAttachmentLimitBytes {
		fail(w, 400, "invalid_request")
		return
	}
	storage, err := a.store.SetAttachmentLimit(r.Context(), p.participant.ID, *input.LimitBytes)
	storageResult(w, storage, err)
}

func storageResult(w http.ResponseWriter, storage community.AttachmentStorage, err error) {
	if err != nil {
		resultError(w, err)
		return
	}
	writeJSON(w, 200, storage)
}

// slots bounds concurrent transfers of one direction.
type slots struct {
	mu     sync.Mutex
	active map[string]int
	total  int
}

func (s *slots) take(key string, perKey, total int) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.total >= total || s.active[key] >= perKey {
		return false
	}
	if s.active == nil {
		s.active = map[string]int{}
	}
	s.active[key]++
	s.total++
	return true
}

func (s *slots) release(key string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.total--
	if s.active[key]--; s.active[key] == 0 {
		delete(s.active, key)
	}
}

// admitTransfer authenticates within the usual limit and takes a slot. The caller
// releases the slot.
func (a *CommunityAPI) admitTransfer(w http.ResponseWriter, r *http.Request, s *slots, perKey, total int) (principal, bool) {
	bounded, cancel := context.WithTimeout(r.Context(), requestTimeout)
	defer cancel()
	p, ok := a.require(w, r.WithContext(bounded))
	if !ok {
		return p, false
	}
	switch {
	case !validID(r.PathValue("id")):
		fail(w, 400, "invalid_request")
	case a.config.Files == nil:
		resultError(w, objects.ErrUnavailable)
	case !s.take(p.participant.ID, perKey, total):
		w.Header().Set("Retry-After", "1")
		fail(w, http.StatusTooManyRequests, "try_later")
	default:
		return p, true
	}
	return p, false
}

// transfer replaces the server's fixed time limits with one that every moved byte
// extends. Its context ends when the transfer stalls or takes too long.
type transfer struct {
	context.Context
	watchdog *time.Timer
	stop     func()
}

func startTransfer(w http.ResponseWriter, r *http.Request) *transfer {
	limited, cancelLimit := context.WithTimeout(r.Context(), transferLimit)
	ctx, cancel := context.WithCancelCause(limited)
	connection := http.NewResponseController(w)
	_ = connection.SetReadDeadline(time.Time{})
	_ = connection.SetWriteDeadline(time.Time{})
	// A blocked read or write of the connection ends only through its deadline.
	unblock := context.AfterFunc(ctx, func() {
		_ = connection.SetReadDeadline(time.Now())
		_ = connection.SetWriteDeadline(time.Now().Add(time.Second))
	})
	t := &transfer{Context: ctx, watchdog: time.AfterFunc(transferStall, func() { cancel(context.DeadlineExceeded) })}
	t.stop = func() {
		t.watchdog.Stop()
		if unblock() {
			_ = connection.SetWriteDeadline(time.Now().Add(requestTimeout))
		}
		cancel(nil)
		cancelLimit()
	}
	return t
}

func (t *transfer) moved(n int) {
	if n > 0 && t.Err() == nil {
		t.watchdog.Reset(transferStall)
	}
}

// clientBody separates a lost client from damaged content.
type clientBody struct {
	io.Reader
	transfer *transfer
	err      error
}

func (b *clientBody) Read(p []byte) (int, error) {
	n, err := b.Reader.Read(p)
	b.transfer.moved(n)
	if err != nil && err != io.EOF {
		b.err = err
	}
	return n, err
}

type clientResponse struct {
	http.ResponseWriter
	transfer *transfer
}

func (w clientResponse) Write(p []byte) (int, error) {
	n, err := w.ResponseWriter.Write(p)
	w.transfer.moved(n)
	return n, err
}

// activeUpload lets a retry take over from a request whose client is already gone.
type activeUpload struct {
	cancel context.CancelCauseFunc
	done   chan struct{}
}

// beginUpload makes this request the only writer of the file. Cleanup leaves the file
// alone until end runs.
func (a *CommunityAPI) beginUpload(ctx context.Context, id string) (uploading context.Context, end func(), err error) {
	uploading, cancel := context.WithCancelCause(ctx)
	own := &activeUpload{cancel: cancel, done: make(chan struct{})}
	for {
		a.mu.Lock()
		other := a.uploads[id]
		if other == nil {
			a.uploads[id] = own
			a.mu.Unlock()
			return uploading, func() {
				a.mu.Lock()
				delete(a.uploads, id)
				a.mu.Unlock()
				close(own.done)
				cancel(nil)
			}, nil
		}
		a.mu.Unlock()
		other.cancel(errUploadReplaced)
		select {
		case <-other.done:
		case <-ctx.Done():
			cancel(nil)
			return nil, nil, ctx.Err()
		}
	}
}

func (a *CommunityAPI) uploadAttachment(w http.ResponseWriter, r *http.Request) {
	p, ok := a.admitTransfer(w, r, &a.uploadSlots, uploadsPerParticipant, uploadsTotal)
	if !ok {
		return
	}
	defer a.uploadSlots.release(p.participant.ID)
	t := startTransfer(w, r)
	defer t.stop()
	id := r.PathValue("id")
	ctx, end, err := a.beginUpload(t, id)
	if err != nil {
		resultError(w, err)
		return
	}
	defer end()
	// A newer upload of this file has to end a blocked read as well.
	defer context.AfterFunc(ctx, func() { _ = http.NewResponseController(w).SetReadDeadline(time.Now()) })()
	file, stored, err := a.store.UnsentAttachment(ctx, p.participant.ID, id)
	if err != nil {
		resultError(w, err)
		return
	}
	body := &clientBody{Reader: r.Body, transfer: t}
	if stored {
		// The answer to an earlier upload was lost. Reading the body lets the client
		// receive this one.
		_, _ = io.Copy(io.Discard, body)
		writeJSON(w, 200, file)
		return
	}
	if r.ContentLength != file.Size {
		fail(w, 400, "invalid_request")
		return
	}
	content, err := a.storeContent(ctx, id, body, file.Size)
	switch {
	case body.err != nil:
		fail(w, 400, "invalid_request")
		return
	case errors.Is(err, picture.ErrInvalid):
		fail(w, 400, "invalid_image")
		return
	case err != nil:
		resultError(w, err)
		return
	}
	file, err = a.store.FinishAttachment(ctx, id, content)
	if errors.Is(err, community.ErrAttachmentGone) {
		// Discarded during the upload. Its row still leads the cleanup to the object.
		a.wakeCleanup()
	}
	if err != nil {
		resultError(w, err)
		return
	}
	writeJSON(w, 200, file)
}

type countingWriter int64

func (c *countingWriter) Write(p []byte) (int, error) {
	*c += countingWriter(len(p))
	return len(p), nil
}

// storeContent streams a file into the store and removes personal data from images.
func (a *CommunityAPI) storeContent(ctx context.Context, id string, body io.Reader, size int64) (community.StoredFile, error) {
	source := bufio.NewReaderSize(body, 64<<10)
	head, _ := source.Peek(picture.SniffLength)
	hash := sha256.New()
	format := picture.Detect(head)
	if format == "" {
		err := a.config.Files.Put(ctx, id, io.TeeReader(source, hash), size)
		return community.StoredFile{Size: size, SHA256: hash.Sum(nil), MediaType: "application/octet-stream"}, err
	}
	var written countingWriter
	var info picture.Info
	var cleanErr error
	reader, writer := io.Pipe()
	var cleaning sync.WaitGroup
	cleaning.Go(func() {
		info, cleanErr = picture.Clean(writer, source, format)
		if cleanErr == nil {
			// Data after the end of the image is dropped, but the client still sends it.
			_, cleanErr = io.Copy(io.Discard, source)
		}
		_ = writer.CloseWithError(cleanErr)
	})
	err := a.config.Files.Put(ctx, id, io.TeeReader(reader, io.MultiWriter(hash, &written)), -1)
	_ = reader.CloseWithError(cmp.Or(err, io.ErrClosedPipe))
	cleaning.Wait()
	if errors.Is(cleanErr, picture.ErrInvalid) {
		err = cleanErr
	}
	content := community.StoredFile{Size: int64(written), SHA256: hash.Sum(nil), MediaType: format}
	if content.Size <= previewBytes && int64(info.Width)*int64(info.Height) <= previewPixels {
		content.Image = &community.AttachmentImage{Type: format, Width: info.Width, Height: info.Height}
	}
	return content, err
}

func (a *CommunityAPI) downloadAttachment(w http.ResponseWriter, r *http.Request) {
	p, ok := a.admitTransfer(w, r, &a.downloadSlots, downloadsPerParticipant, downloadsTotal)
	if !ok {
		return
	}
	defer a.downloadSlots.release(p.participant.ID)
	t := startTransfer(w, r)
	defer t.stop()
	file, mediaType, err := a.store.ReadableAttachment(t, p.participant.ID, r.PathValue("id"))
	if err != nil {
		resultError(w, err)
		return
	}
	content, err := a.config.Files.Open(t, file.ID)
	if err != nil {
		resultError(w, err)
		return
	}
	defer content.Close()
	header := w.Header()
	header.Set("Content-Type", mediaType)
	header.Set("Content-Disposition", mime.FormatMediaType("attachment", map[string]string{"filename": file.Name}))
	header.Set("Content-Security-Policy", "sandbox; default-src 'none'")
	http.ServeContent(clientResponse{w, t}, r, "", time.Time{}, content)
}

// removeAttachments deletes the objects of files that nothing refers to, then their rows.
func (a *CommunityAPI) removeAttachments(ctx context.Context) {
	if a.config.Files == nil {
		return
	}
	pass, cancel := context.WithTimeout(ctx, cleanupPass)
	defer cancel()
	for {
		removed, err := a.removeAttachmentBatch(pass, ctx)
		if err != nil && ctx.Err() == nil {
			slog.Warn("attachment cleanup interrupted", "error", err)
		}
		if err != nil || removed == 0 {
			return
		}
	}
}

func (a *CommunityAPI) removeAttachmentBatch(ctx, worker context.Context) (int, error) {
	if err := a.config.Files.Prepare(ctx); err != nil {
		return 0, err
	}
	files, err := a.store.RemovableAttachments(ctx)
	if err != nil {
		return 0, err
	}
	// An upload that started before the file was given up may still create the object.
	a.mu.Lock()
	files = slices.DeleteFunc(files, func(f community.RemovableAttachment) bool { return a.uploads[f.ID] != nil })
	a.mu.Unlock()
	// Look past active uploads, but checkpoint each ten attempted removals.
	files = files[:min(10, len(files))]
	var gone []string
	retried := 0
	for _, file := range files {
		if ctx.Err() != nil {
			break
		}
		attempt, cancel := context.WithTimeout(ctx, 10*time.Second)
		err = nil
		if !file.Uploaded {
			err = a.config.Files.Abort(attempt, file.ID)
		}
		if err == nil {
			err = a.config.Files.Remove(attempt, file.ID)
		}
		cancel()
		if err != nil {
			slog.Warn("attachment removal deferred", "error", err)
			save, stop := context.WithTimeout(worker, 3*time.Second)
			err = a.store.RetryAttachment(save, file.ID)
			stop()
			if err != nil {
				break
			}
			retried++
			continue
		}
		gone = append(gone, file.ID)
	}
	if len(gone) == 0 {
		return retried, err
	}
	save, cancel := context.WithTimeout(worker, 3*time.Second)
	defer cancel()
	return len(gone) + retried, errors.Join(err, a.store.ForgetAttachments(save, gone))
}

// wakeCleanup starts the maintenance worker before its next tick.
func (a *CommunityAPI) wakeCleanup() {
	select {
	case a.purge <- struct{}{}:
	default:
	}
}
