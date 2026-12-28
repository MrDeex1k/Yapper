CREATE EXTENSION IF NOT EXISTS pg_trgm SCHEMA public;
CREATE FUNCTION search_text(value text) RETURNS text
  LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE
  RETURN lower(translate(normalize(value, NFC), 'ĄĆĘŁŃÓŚŹŻąćęłńóśźż', 'ACELNOSZZacelnoszz'));
CREATE INDEX messages_search ON messages
  USING gin (search_text(body) public.gin_trgm_ops) WHERE body IS NOT NULL;
CREATE INDEX attachments_search ON attachments
  USING gin (search_text(name) public.gin_trgm_ops) WHERE message_id IS NOT NULL;
