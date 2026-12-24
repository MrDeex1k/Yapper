# Attachments: design and plan

Status: approved scope, implementation in progress on `feat/cc-attachments-reactions`. Reactions follow on the same branch after a separate design. Evidence goes to [Attachments evidence](../evidence/attachments.md).

## Scope

- A message carries up to 4 files of at most 100 MB (104,857,600 bytes) each, with or without text.
- JPEG, PNG, WebP, and GIF images show a preview. Every other file is download only.
- Everyone who can read the server can fetch a sent file. Nobody else can, and an unsent file is visible only to its uploader.
- The server removes location and camera data from the four image formats and keeps their orientation. It does not change other formats, including HEIC and video.
- A file is removed together with its message, its channel, or the retention period. A file that was never sent is removed after 24 hours. Backups keep files until the backup expires.
- The owner sets the space for files. The default is 5 GB and 0 turns uploads off. Text chat works when the space is used up or the file store is down.
- Web, GPUI, Android, iOS, and macOS send and show files. The terminal lists and saves them.

Not included: media players, image editing, replacing a file in a sent message, malware scanning.

## Approaches

| Choice             | Selected                                                                          | Rejected                                                                                                                                                        |
| ------------------ | --------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Storage            | S3 API. RustFS is part of Compose and Amazon S3 or a similar store can replace it | A server volume needs less work but ties the installation to one host. Files in PostgreSQL would make every dump carry them.                                    |
| Transfer           | Bytes go through the Yapper server                                                | Presigned S3 URLs save server traffic. They need a public file store and skip the metadata removal, and a leaked link works without an identity.                |
| Image data removal | A streaming rewrite of the container format without decoding                      | Decoding and encoding again loses quality and needs memory in proportion to the pixels.                                                                         |
| Preview            | Clients show the original image, up to 20 MB and 40 megapixels                    | Server-made thumbnails save traffic on phones but put image decoding on the machine that also carries voice. They can be added later without a contract change. |
| Backup             | Copy objects through the S3 API                                                   | Copying the RustFS volume is faster but does not work with an external store.                                                                                   |

## Upload and send

1. `POST /api/v1/attachments` with `{name, size}` checks the limits, reserves the space, and returns an ID.
2. `PUT /api/v1/attachments/{id}/content` sends the raw bytes. The declared size must match. A repeated upload of a stored file succeeds without writing again.
3. `POST /api/v1/channels/{id}/messages` accepts `attachments`, a list of these IDs. The message insert and the claim of the files are one transaction. The list is part of the retry identity, together with the channel and the text.
4. `POST /api/v1/attachments/{id}/delete` discards a file that was not sent.
5. `GET /api/v1/attachments/{id}/content` returns the file and supports ranges.
6. `GET` and `POST /api/v1/attachment-storage` read and set the space. Only the owner can use them.

A participant holds at most 8 unsent files. A new one replaces the oldest, so an interrupted browser session never blocks sending. A message has an `attachments` list with `id`, `name`, `size`, and `image` (`type`, `width`, `height`). `image` is present only for a file that clients should preview.

Files are always served as `attachment` with `nosniff` and a sandbox policy. The type is one of the four image types or `application/octet-stream`; the type that the uploader claims is ignored. Transfers do not use the 12-second limit of other requests. Each one ends after 30 seconds without progress.

## Storage and deletion

The object key is `attachments/<id>`. An object never changes after it is stored. PostgreSQL holds the name, size, SHA-256 digest, and owner message. Deleting a message detaches its files in the same transaction. A worker then removes the object first and the row second, so a failure leaves work to repeat and never an unknown object. Detached files count as used space until they are gone.

The server starts without the file store and creates the bucket when it can. Uploads and downloads answer `storage_unavailable` until then. `/internal/diagnostics` reports `storage`, and readiness does not depend on it.

Operators replace RustFS with the `compose.external-s3.yaml` overlay and `--external-s3` in the operator commands.

## Backup

The server binary gets `attachments list`, `attachments export`, and `attachments import`. The operator script runs them in a one-off container.

- An unencrypted backup keeps each file at `attachments/<id>` and a list with sizes and digests in `attachments.json`. A file that the previous backup in the same directory already has becomes a hard link, so it takes space once. Deleting one backup does not affect the others.
- An encrypted backup holds one complete `attachments.tar.age`.
- The database dump comes before the file list. A file deleted between them during an online backup is missing from the copy, and the restored message shows it as unavailable.
- Restore accepts only an empty bucket. This keeps two installations from sharing and deleting the same objects.

## Order

1. Server, limits, deletion.
2. Backup, restore, update.
3. Web.
4. Windows and Linux.
5. Android and iOS.
6. macOS and terminal.
7. Complete checks and evidence. Stop before reactions.
