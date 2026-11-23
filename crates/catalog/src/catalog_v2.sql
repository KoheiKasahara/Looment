CREATE TABLE metadata_only_sources (
    source_id TEXT PRIMARY KEY REFERENCES sources(id)
) STRICT;
PRAGMA user_version=2;
