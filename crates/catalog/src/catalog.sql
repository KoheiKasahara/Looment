CREATE TABLE sources (
    id TEXT PRIMARY KEY,
    kind INTEGER NOT NULL CHECK(kind BETWEEN 0 AND 3),
    root BLOB NOT NULL,
    identity BLOB UNIQUE,
    only_file BLOB,
    materialized_from TEXT REFERENCES sources(id),
    available INTEGER NOT NULL DEFAULT 0 CHECK(available IN (0, 1)),
    generation INTEGER NOT NULL DEFAULT 0,
    completed INTEGER NOT NULL DEFAULT 0,
    CHECK ((kind = 0 AND identity IS NOT NULL AND length(identity) = 24) OR (kind <> 0 AND identity IS NULL)),
    CHECK ((only_file IS NULL) = (materialized_from IS NULL))
) STRICT;
CREATE TABLE source_ancestors (
    source_id TEXT NOT NULL REFERENCES sources(id),
    identity BLOB NOT NULL CHECK(length(identity) = 24),
    PRIMARY KEY(source_id, identity)
) STRICT;
CREATE INDEX source_parent ON source_ancestors(identity);

CREATE TABLE jobs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    source_id TEXT REFERENCES sources(id),
    kind INTEGER NOT NULL CHECK(kind BETWEEN 0 AND 2),
    state INTEGER NOT NULL DEFAULT 0 CHECK(state BETWEEN 0 AND 6),
    verify INTEGER NOT NULL DEFAULT 0 CHECK(verify IN (0, 1)),
    batch_limit INTEGER NOT NULL DEFAULT 0,
    observed INTEGER NOT NULL DEFAULT 0,
    changed INTEGER NOT NULL DEFAULT 0,
    missing INTEGER NOT NULL DEFAULT 0,
    processed INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX jobs_queue ON jobs(state, id);
CREATE UNIQUE INDEX jobs_source_kind ON jobs(source_id, kind) WHERE state IN (0, 1);

CREATE TABLE scan_runs (
    job_id INTEGER PRIMARY KEY REFERENCES jobs(id),
    source_id TEXT NOT NULL REFERENCES sources(id),
    generation INTEGER NOT NULL,
    completed INTEGER NOT NULL DEFAULT 0 CHECK(completed IN (0, 1)),
    UNIQUE(source_id, generation)
) STRICT;

CREATE TABLE media (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    current_revision INTEGER REFERENCES revisions(id)
) STRICT;
CREATE TABLE content_groups (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    byte_length INTEGER NOT NULL CHECK(byte_length >= 0),
    sha256 BLOB NOT NULL CHECK(length(sha256) = 32),
    byte_variant INTEGER NOT NULL CHECK(byte_variant >= 0),
    UNIQUE(byte_length, sha256, byte_variant)
) STRICT;
CREATE TABLE revisions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    media_id INTEGER NOT NULL REFERENCES media(id),
    group_id INTEGER NOT NULL REFERENCES content_groups(id),
    capture TEXT,
    capture_details TEXT,
    decoded_format TEXT CHECK(decoded_format IN ('jpeg','png')),
    analysis_ok INTEGER NOT NULL CHECK(analysis_ok IN (0, 1))
) STRICT;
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

CREATE TABLE locations (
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
    CHECK(format IN ('jpeg','png') OR (pending=0 AND verified=0 AND media_id IS NULL AND issue IS 'unsupported_format')),
    UNIQUE(source_id, relative)
) STRICT;
CREATE INDEX location_pending ON locations(source_id, pending, missing, id);
CREATE INDEX location_page ON locations(source_id, id);
CREATE INDEX location_seen ON locations(source_id, seen) WHERE missing = 0;
CREATE INDEX location_identity ON locations(source_id, identity);

CREATE TABLE features (
    revision_id INTEGER NOT NULL REFERENCES revisions(id),
    version TEXT NOT NULL,
    data TEXT NOT NULL,
    PRIMARY KEY(revision_id, version)
) STRICT;
CREATE TABLE cache_clock (id INTEGER PRIMARY KEY CHECK(id=1), tick INTEGER NOT NULL) STRICT;
INSERT INTO cache_clock VALUES (1, 0);
CREATE TABLE cache (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    revision_id INTEGER NOT NULL REFERENCES revisions(id),
    version TEXT NOT NULL,
    key TEXT NOT NULL UNIQUE,
    bytes INTEGER NOT NULL CHECK(bytes > 0),
    sha256 BLOB NOT NULL CHECK(length(sha256) = 32),
    last_used INTEGER NOT NULL,
    UNIQUE(revision_id, version)
) STRICT;
CREATE INDEX cache_lru ON cache(last_used, id);
CREATE TABLE cache_pins (
    cache_id INTEGER NOT NULL REFERENCES cache(id) ON DELETE CASCADE,
    job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    PRIMARY KEY(cache_id, job_id)
) STRICT;
CREATE INDEX cache_pins_job ON cache_pins(job_id);

PRAGMA application_id=1297040201;
PRAGMA user_version=1;
