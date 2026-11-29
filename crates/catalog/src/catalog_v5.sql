-- Persist registration order independently of source identity and retained history.
CREATE TABLE metadata_only_sources_v5 (
    registration_order INTEGER PRIMARY KEY,
    source_id TEXT NOT NULL UNIQUE REFERENCES sources(id)
) STRICT;
INSERT INTO metadata_only_sources_v5(registration_order, source_id)
    SELECT s.rowid, m.source_id FROM metadata_only_sources m LEFT JOIN sources s ON s.id=m.source_id;
DROP TABLE metadata_only_sources;
ALTER TABLE metadata_only_sources_v5 RENAME TO metadata_only_sources;
PRAGMA user_version=5;
