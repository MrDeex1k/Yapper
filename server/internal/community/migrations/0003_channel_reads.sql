-- How far each participant has read, shared by all of their devices. Everything that
-- was written before reads_from counts as read.
ALTER TABLE participants ADD COLUMN reads_from timestamptz NOT NULL DEFAULT now();
CREATE TABLE channel_reads (
 participant_id uuid NOT NULL REFERENCES participants(id) ON DELETE CASCADE,
 channel_id uuid NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
 sequence bigint NOT NULL,
 PRIMARY KEY (participant_id,channel_id)
);
