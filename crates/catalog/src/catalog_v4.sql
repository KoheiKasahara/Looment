-- Personal folders the user removed from Momentia. Their rows stay so that
-- earlier projects keep their history; they are no longer read or restored.
CREATE TABLE detached_sources (
    source_id TEXT PRIMARY KEY REFERENCES sources(id)
) STRICT;

-- HEIC photos and video clips become analyzable. SQLite cannot change a CHECK
-- constraint in place, so both tables are rebuilt with the same rows. This
-- runs with foreign keys off; the caller checks them before committing.
DROP TRIGGER valid_current_revision;
CREATE TABLE revisions_v4 (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    media_id INTEGER NOT NULL REFERENCES media(id),
    group_id INTEGER NOT NULL REFERENCES content_groups(id),
    capture TEXT,
    capture_details TEXT,
    decoded_format TEXT CHECK(decoded_format IN ('jpeg','png','heic','video')),
    analysis_ok INTEGER NOT NULL CHECK(analysis_ok IN (0, 1))
) STRICT;
INSERT INTO revisions_v4(id,media_id,group_id,capture,capture_details,decoded_format,analysis_ok)
    SELECT id,media_id,group_id,capture,capture_details,decoded_format,analysis_ok FROM revisions;
DROP TABLE revisions;
ALTER TABLE revisions_v4 RENAME TO revisions;
CREATE INDEX revision_group ON revisions(group_id);
CREATE TRIGGER revision_no_update BEFORE UPDATE ON revisions BEGIN
    SELECT RAISE(ABORT, 'revision is immutable');
END;
CREATE TRIGGER revision_no_delete BEFORE DELETE ON revisions BEGIN
    SELECT RAISE(ABORT, 'revision is immutable');
END;
CREATE TRIGGER valid_current_revision BEFORE UPDATE OF current_revision ON media
WHEN NEW.current_revision IS NOT NULL AND NOT EXISTS(
    SELECT 1 FROM revisions WHERE id=NEW.current_revision AND media_id=NEW.id
) BEGIN
    SELECT RAISE(ABORT, 'revision belongs to another media item');
END;

CREATE TABLE locations_v4 (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    source_id TEXT NOT NULL REFERENCES sources(id),
    media_id INTEGER UNIQUE REFERENCES media(id),
    relative BLOB NOT NULL,
    identity BLOB NOT NULL CHECK(length(identity) = 24),
    byte_size INTEGER NOT NULL CHECK(byte_size >= 0),
    mtime INTEGER NOT NULL CHECK(mtime >= 0),
    format TEXT NOT NULL CHECK(format IN ('jpeg','png','heic','video','other')),
    issue TEXT,
    seen INTEGER NOT NULL,
    missing INTEGER NOT NULL DEFAULT 0 CHECK(missing IN (0, 1)),
    pending INTEGER NOT NULL DEFAULT 1 CHECK(pending IN (0, 1)),
    verified INTEGER NOT NULL DEFAULT 0 CHECK(verified IN (0, 1)),
    CHECK(format IN ('jpeg','png','heic','video') OR (pending=0 AND verified=0 AND media_id IS NULL AND issue IS 'unsupported_format')),
    UNIQUE(source_id, relative)
) STRICT;
INSERT INTO locations_v4(id,source_id,media_id,relative,identity,byte_size,mtime,format,issue,seen,missing,pending,verified)
    SELECT id,source_id,media_id,relative,identity,byte_size,mtime,format,issue,seen,missing,pending,verified FROM locations;
DROP TABLE locations;
ALTER TABLE locations_v4 RENAME TO locations;
CREATE INDEX location_pending ON locations(source_id, pending, missing, id);
CREATE INDEX location_page ON locations(source_id, id);
CREATE INDEX location_seen ON locations(source_id, seen) WHERE missing = 0;
CREATE INDEX location_identity ON locations(source_id, identity);
CREATE INDEX location_media_page ON locations(source_id, media_id) WHERE media_id IS NOT NULL;

PRAGMA user_version=4;
