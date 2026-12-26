-- The contents are in the file store under the same identifier. A row outlives its
-- object, so a failed removal is repeated instead of leaving an unknown object behind.
CREATE TABLE attachments (
 id uuid PRIMARY KEY,
 uploader_id uuid REFERENCES participants(id) ON DELETE SET NULL,
 message_id uuid REFERENCES messages(id),
 position integer NOT NULL DEFAULT 0,
 name text NOT NULL,
 size bigint NOT NULL CHECK(size>=0),
 media_type text NOT NULL DEFAULT 'application/octet-stream',
 -- Both are set only for images that clients should preview.
 width integer,
 height integer,
 sha256 bytea,
 created_at timestamptz NOT NULL DEFAULT now(),
 uploaded_at timestamptz,
 deleted_at timestamptz,
 CHECK (message_id IS NULL OR uploaded_at IS NOT NULL AND deleted_at IS NULL),
 CHECK ((uploaded_at IS NULL)=(sha256 IS NULL)),
 CHECK ((width IS NULL)=(height IS NULL))
);
CREATE INDEX attachments_message ON attachments(message_id,position) WHERE message_id IS NOT NULL;
CREATE INDEX attachments_unsent ON attachments(uploader_id,created_at) WHERE message_id IS NULL;
CREATE INDEX attachments_uploader ON attachments(uploader_id);
ALTER TABLE installation ADD COLUMN attachment_limit_bytes bigint NOT NULL DEFAULT 5368709120
 CHECK(attachment_limit_bytes>=0);
