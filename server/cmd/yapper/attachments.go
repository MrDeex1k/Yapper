package main

import (
	"archive/tar"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json/v2"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"path"
	"strings"

	"github.com/MrDeex1k/Yapper/server/internal/community"
	"github.com/MrDeex1k/Yapper/server/internal/objects"
)

// missingSuffix marks an empty archive entry that stands for a file which the store
// no longer has. A file can be deleted while an online backup runs.
const missingSuffix = ".missing"

// maxNamedMissing bounds how many missing files the export log names.
const maxNamedMissing = 20

// attachmentArchive serves the operator script, which keeps the files of a backup.
func attachmentArchive(ctx context.Context, args []string, in io.Reader, out io.Writer, store *community.Store, files *objects.Store) error {
	if files == nil {
		return errors.New("S3_ENDPOINT is required")
	}
	if len(args) != 1 {
		return errors.New("expected attachments list, export, or import")
	}
	switch args[0] {
	case "list":
		stored, err := store.StoredAttachments(ctx)
		if err != nil {
			return err
		}
		return json.MarshalWrite(out, stored)
	case "export":
		return exportAttachments(ctx, in, out, files)
	case "import":
		return importAttachments(ctx, in, store, files)
	}
	return errors.New("expected attachments list, export, or import")
}

// exportAttachments reads a list of files and writes them as one tar stream.
func exportAttachments(ctx context.Context, in io.Reader, out io.Writer, files *objects.Store) error {
	var wanted []community.ArchivedAttachment
	if err := json.UnmarshalRead(in, &wanted); err != nil {
		return errors.New("invalid attachment list")
	}
	archive := tar.NewWriter(out)
	var missing []string
	for _, file := range wanted {
		err := exportAttachment(ctx, archive, file, files)
		if errors.Is(err, objects.ErrMissing) {
			missing = append(missing, file.ID)
			err = archive.WriteHeader(&tar.Header{Name: file.ID + missingSuffix, Mode: 0o400})
		}
		if err != nil {
			return fmt.Errorf("export attachment %s: %w", file.ID, err)
		}
	}
	if len(missing) > 0 {
		// The operator script reads this line, because an encrypted archive hides the names.
		slog.Warn("the file store lacks some attachments", "count", len(missing),
			"first", strings.Join(missing[:min(maxNamedMissing, len(missing))], ","))
	}
	return archive.Close()
}

func exportAttachment(ctx context.Context, archive *tar.Writer, file community.ArchivedAttachment, files *objects.Store) error {
	content, err := files.Open(ctx, file.ID)
	if err != nil {
		return err
	}
	defer content.Close()
	if err := archive.WriteHeader(&tar.Header{Name: file.ID, Size: file.Size, Mode: 0o400}); err != nil {
		return err
	}
	hash := sha256.New()
	if _, err := io.Copy(archive, io.TeeReader(content, hash)); err != nil {
		// The entry has begun, so a file that vanishes now ends the export.
		return fmt.Errorf("interrupted: %v", err)
	}
	if hex.EncodeToString(hash.Sum(nil)) != file.SHA256 {
		return errors.New("checksum mismatch")
	}
	return nil
}

// importAttachments fills an empty store with the files that the database knows. The
// archive of an online backup can hold more of them.
func importAttachments(ctx context.Context, in io.Reader, store *community.Store, files *objects.Store) error {
	empty, err := files.Empty(ctx)
	if err != nil {
		return err
	}
	if !empty {
		return errors.New("the bucket already holds attachments")
	}
	stored, err := store.StoredAttachments(ctx)
	if err != nil {
		return err
	}
	known := make(map[string]community.ArchivedAttachment, len(stored))
	for _, file := range stored {
		known[file.ID] = file
	}
	archive := tar.NewReader(in)
	imported := 0
	missing := 0
	for {
		entry, err := archive.Next()
		if errors.Is(err, io.EOF) {
			break
		}
		if err != nil {
			return err
		}
		name, absent := strings.CutSuffix(path.Base(entry.Name), missingSuffix)
		file, ok := known[name]
		if !ok || entry.Typeflag != tar.TypeReg {
			continue
		}
		if absent && entry.Size == 0 {
			delete(known, file.ID)
			missing++
			continue
		}
		if entry.Size != file.Size {
			return fmt.Errorf("import attachment %s: size mismatch", file.ID)
		}
		hash := sha256.New()
		if err := files.Put(ctx, file.ID, io.TeeReader(archive, hash), file.Size); err != nil {
			return fmt.Errorf("import attachment %s: %w", file.ID, err)
		}
		if hex.EncodeToString(hash.Sum(nil)) != file.SHA256 {
			return fmt.Errorf("import attachment %s: checksum mismatch", file.ID)
		}
		delete(known, file.ID)
		imported++
	}
	slog.Info("attachments imported", "count", imported, "missing", missing+len(known))
	if len(known) != 0 {
		return fmt.Errorf("archive omitted %d required attachments", len(known))
	}
	return nil
}
