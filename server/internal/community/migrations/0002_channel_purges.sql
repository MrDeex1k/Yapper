-- A deleted channel disappears at once. Its messages outlive the channel row until
-- the purge worker removes them in batches, so they cannot reference it.
CREATE TABLE channel_purges (
 channel_id uuid PRIMARY KEY,
 requested_at timestamptz NOT NULL DEFAULT now()
);
ALTER TABLE messages DROP CONSTRAINT IF EXISTS messages_channel_id_fkey;

-- History reads only live messages. messages_channel_revision covers the others.
CREATE INDEX messages_channel_live ON messages(channel_id,sequence DESC) WHERE body IS NOT NULL;
DROP INDEX IF EXISTS messages_channel_sequence;
