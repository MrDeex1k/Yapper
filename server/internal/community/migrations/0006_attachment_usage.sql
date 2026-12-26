CREATE INDEX attachments_pending_cleanup ON attachments(deleted_at, id) WHERE deleted_at IS NOT NULL;

-- A reservation counts until the object has been removed. Keep this hot row
-- separate from installation settings. pg_restore loads data before triggers.
CREATE TABLE attachment_usage (
 singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
 used_bytes bigint NOT NULL CHECK (used_bytes >= 0)
);
INSERT INTO attachment_usage(used_bytes) SELECT COALESCE(sum(size),0) FROM attachments;

CREATE FUNCTION track_attachment_usage() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 UPDATE attachment_usage SET used_bytes=used_bytes+COALESCE(NEW.size,0)-COALESCE(OLD.size,0)
 WHERE singleton;
 RETURN NULL;
END
$$;
CREATE TRIGGER attachment_usage_change AFTER INSERT OR DELETE OR UPDATE OF size ON attachments
 FOR EACH ROW EXECUTE FUNCTION track_attachment_usage();
