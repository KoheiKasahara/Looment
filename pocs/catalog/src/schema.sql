CREATE TABLE source (
    id TEXT PRIMARY KEY,
    kind INTEGER NOT NULL CHECK(kind IN (0, 1)),
    root BLOB NOT NULL,
    identity BLOB UNIQUE,
    generation INTEGER NOT NULL DEFAULT 0,
    completed INTEGER NOT NULL DEFAULT 0,
    CHECK ((kind = 0 AND length(identity) = 24) OR (kind = 1 AND identity IS NULL))
) STRICT;

CREATE TABLE ancestor (
    source_id TEXT NOT NULL REFERENCES source(id),
    identity BLOB NOT NULL CHECK(length(identity) = 24),
    PRIMARY KEY(source_id, identity)
) STRICT;
CREATE INDEX ancestor_identity ON ancestor(identity);

CREATE TABLE location (
    id INTEGER PRIMARY KEY,
    source_id TEXT NOT NULL REFERENCES source(id),
    relative BLOB NOT NULL,
    identity BLOB NOT NULL CHECK(length(identity) = 24),
    byte_size INTEGER NOT NULL,
    mtime_100ns INTEGER NOT NULL,
    sha256 BLOB CHECK(sha256 IS NULL OR length(sha256) = 32),
    revision INTEGER NOT NULL,
    seen INTEGER NOT NULL,
    missing INTEGER NOT NULL CHECK(missing IN (0, 1)),
    UNIQUE(source_id, relative)
) STRICT;
CREATE INDEX location_page ON location(source_id, id);
CREATE INDEX location_live ON location(source_id, seen) WHERE missing = 0;

PRAGMA user_version = 1;
