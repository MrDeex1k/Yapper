CREATE TABLE reactions (
 -- Keeps the order in which reactions appeared under a message.
 sequence bigint GENERATED ALWAYS AS IDENTITY,
 message_id uuid NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
 participant_id uuid NOT NULL REFERENCES participants(id),
 emoji text NOT NULL,
 PRIMARY KEY(message_id,participant_id,emoji)
);
CREATE INDEX reactions_participant ON reactions(participant_id);
-- Counts edits. messages.revision also moves when a reaction changes, so it cannot
-- tell an author whether the text changed while they were editing it.
ALTER TABLE messages ADD COLUMN body_revision bigint NOT NULL DEFAULT 0;
