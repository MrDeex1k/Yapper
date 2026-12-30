-- The complete schema. Change this file until the first release, and recreate
-- development databases. After a release, leave it and add numbered files.
CREATE EXTENSION IF NOT EXISTS pg_trgm SCHEMA public;

CREATE TABLE installation (
 singleton boolean PRIMARY KEY DEFAULT true CHECK(singleton),
 name text NOT NULL DEFAULT 'Yapper',
 configured boolean NOT NULL DEFAULT false,
 open_admission boolean NOT NULL DEFAULT false,
 message_retention_days integer NOT NULL DEFAULT 0 CHECK(message_retention_days BETWEEN 0 AND 36500),
 attachment_limit_bytes bigint NOT NULL DEFAULT 5368709120 CHECK(attachment_limit_bytes>=0)
);
INSERT INTO installation(singleton) VALUES(true);

CREATE TABLE participants (
 id uuid PRIMARY KEY,
 nickname text NOT NULL,
 role text NOT NULL CHECK(role IN ('owner','moderator','participant')),
 auth_subject text UNIQUE,
 credential_hash bytea UNIQUE,
 banned boolean NOT NULL DEFAULT false,
 created_at timestamptz NOT NULL DEFAULT now(),
 kick_generation bigint NOT NULL DEFAULT 0,
 mic_muted boolean NOT NULL DEFAULT false,
 last_ip inet,
 last_ip_observed_at timestamptz,
 -- Everything that was written earlier counts as read.
 reads_from timestamptz NOT NULL DEFAULT now(),
 CHECK ((auth_subject IS NULL) <> (credential_hash IS NULL))
);
CREATE UNIQUE INDEX one_owner ON participants(role) WHERE role = 'owner';

CREATE TABLE invitations (
 id uuid PRIMARY KEY,
 token_hash bytea UNIQUE NOT NULL,
 remaining integer CHECK(remaining >= 0),
 expires_at timestamptz,
 created_at timestamptz NOT NULL DEFAULT now(),
 revoked boolean NOT NULL DEFAULT false
);

CREATE TABLE categories (
 id uuid PRIMARY KEY,
 name text NOT NULL,
 position integer NOT NULL
);
CREATE TABLE channels (
 id uuid PRIMARY KEY,
 name text NOT NULL,
 kind text NOT NULL CHECK(kind IN ('text','voice')),
 position integer NOT NULL DEFAULT 0,
 category_id uuid REFERENCES categories(id),
 archived boolean NOT NULL DEFAULT false
);
-- A deleted channel disappears at once. Its messages outlive the channel row until
-- the purge worker removes them in batches, so they cannot reference it.
CREATE TABLE channel_purges (
 channel_id uuid PRIMARY KEY,
 requested_at timestamptz NOT NULL DEFAULT now()
);

CREATE FUNCTION search_text(value text) RETURNS text
  LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE
  RETURN lower(translate(normalize(value, NFC), 'ĄĆĘŁŃÓŚŹŻąćęłńóśźż', 'ACELNOSZZacelnoszz') COLLATE "pg_c_utf8");

CREATE SEQUENCE message_revisions;
CREATE TABLE messages (
 sequence bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
 id uuid UNIQUE NOT NULL,
 channel_id uuid NOT NULL,
 author_id uuid NOT NULL REFERENCES participants(id),
 request_id uuid NOT NULL,
 -- NULL marks a removed message.
 body text,
 created_at timestamptz NOT NULL DEFAULT now(),
 original_body_hash bytea,
 edited_at timestamptz,
 revision bigint NOT NULL DEFAULT 0,
 -- Counts edits. revision also moves when a reaction changes, so it cannot tell an
 -- author whether the text changed while they were editing it.
 body_revision bigint NOT NULL DEFAULT 0,
 UNIQUE(author_id, request_id)
);
-- History reads only live messages. messages_channel_revision covers the others.
CREATE INDEX messages_channel_live ON messages(channel_id,sequence DESC) WHERE body IS NOT NULL;
CREATE INDEX messages_channel_revision ON messages(channel_id,revision);
CREATE INDEX messages_live_age ON messages(created_at,channel_id) WHERE body IS NOT NULL;
CREATE INDEX messages_search ON messages
  USING gin (search_text(body) public.gin_trgm_ops) WHERE body IS NOT NULL;

-- How far each participant has read, shared by all of their devices.
CREATE TABLE channel_reads (
 participant_id uuid NOT NULL REFERENCES participants(id) ON DELETE CASCADE,
 channel_id uuid NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
 sequence bigint NOT NULL,
 PRIMARY KEY (participant_id,channel_id)
);

CREATE TABLE reactions (
 -- Keeps the order in which reactions appeared under a message.
 sequence bigint GENERATED ALWAYS AS IDENTITY,
 message_id uuid NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
 participant_id uuid NOT NULL REFERENCES participants(id),
 emoji text NOT NULL,
 PRIMARY KEY(message_id,participant_id,emoji)
);
CREATE INDEX reactions_participant ON reactions(participant_id);

-- The question is the body of the message.
CREATE TABLE polls (
 message_id uuid PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
 closed_at timestamptz
);
CREATE TABLE poll_options (
 message_id uuid NOT NULL REFERENCES polls(message_id) ON DELETE CASCADE,
 position smallint NOT NULL CHECK(position BETWEEN 0 AND 9),
 text text NOT NULL,
 PRIMARY KEY(message_id,position)
);
CREATE TABLE poll_votes (
 -- Keeps the order in which people voted.
 sequence bigint GENERATED ALWAYS AS IDENTITY,
 message_id uuid NOT NULL,
 position smallint NOT NULL,
 participant_id uuid NOT NULL REFERENCES participants(id),
 PRIMARY KEY(message_id,position,participant_id),
 FOREIGN KEY(message_id,position) REFERENCES poll_options ON DELETE CASCADE
);
CREATE INDEX poll_votes_participant ON poll_votes(participant_id);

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
CREATE INDEX attachments_pending_cleanup ON attachments(deleted_at, id) WHERE deleted_at IS NOT NULL;
CREATE INDEX attachments_search ON attachments
  USING gin (search_text(name) public.gin_trgm_ops) WHERE message_id IS NOT NULL;

-- A reservation counts until the object has been removed. Keep this hot row
-- separate from installation settings. pg_restore loads data before triggers.
CREATE TABLE attachment_usage (
 singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
 used_bytes bigint NOT NULL CHECK (used_bytes >= 0)
);
INSERT INTO attachment_usage(used_bytes) VALUES(0);

CREATE FUNCTION track_attachment_usage() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 UPDATE attachment_usage SET used_bytes=used_bytes+COALESCE(NEW.size,0)-COALESCE(OLD.size,0)
 WHERE singleton;
 RETURN NULL;
END
$$;
CREATE TRIGGER attachment_usage_change AFTER INSERT OR DELETE OR UPDATE OF size ON attachments
 FOR EACH ROW EXECUTE FUNCTION track_attachment_usage();

CREATE TABLE media_sessions (
 participant_id uuid PRIMARY KEY REFERENCES participants(id),
 identity text UNIQUE NOT NULL,
 channel_id uuid NOT NULL REFERENCES channels(id),
 auth_subject text NOT NULL DEFAULT '',
 auth_session_id text NOT NULL DEFAULT '',
 revoked boolean NOT NULL DEFAULT false,
 client_ip inet,
 resume_from text NOT NULL DEFAULT ''
);
-- Cleanup records use the original grant's identifiers even after deletion, so they
-- reference neither the participant nor the channel.
CREATE TABLE media_removals (
 identity text PRIMARY KEY,
 participant_id uuid NOT NULL,
 channel_id uuid NOT NULL
);

CREATE TABLE ip_blocks (
 participant_id uuid NOT NULL REFERENCES participants(id),
 address inet NOT NULL,
 PRIMARY KEY (participant_id,address)
);
CREATE INDEX ip_blocks_address ON ip_blocks(address);

CREATE TABLE moderation_audit (
 sequence bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
 actor_id uuid NOT NULL REFERENCES participants(id),
 target_id uuid NOT NULL REFERENCES participants(id),
 action text NOT NULL,
 ip_blocked boolean NOT NULL DEFAULT false,
 created_at timestamptz NOT NULL DEFAULT now(),
 message_id uuid REFERENCES messages(id),
 -- 'unknown' until AUTH confirms a password reset that was recorded before it was requested.
 outcome text NOT NULL DEFAULT 'completed' CHECK(outcome IN ('completed','failed','unknown'))
);
CREATE INDEX moderation_audit_message ON moderation_audit(message_id) WHERE message_id IS NOT NULL;
