-- Personal folders the user removed from Momentia. Their rows stay so that
-- earlier projects keep their history; they are no longer read or restored.
CREATE TABLE detached_sources (
    source_id TEXT PRIMARY KEY REFERENCES sources(id)
) STRICT;
PRAGMA user_version=4;
