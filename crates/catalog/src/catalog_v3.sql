CREATE INDEX location_media_page ON locations(source_id, media_id) WHERE media_id IS NOT NULL;
PRAGMA user_version=3;
