-- Coarse camera positions (1/10,000 degree, about 11 m), used only to start a
-- new scene when the photographer moved elsewhere. Filled when a photo is
-- read; never copied into thumbnails, previews or exported videos.
CREATE TABLE IF NOT EXISTS revision_places (
    revision_id INTEGER PRIMARY KEY REFERENCES revisions(id),
    lat_e4 INTEGER NOT NULL CHECK(lat_e4 BETWEEN -900000 AND 900000),
    lon_e4 INTEGER NOT NULL CHECK(lon_e4 BETWEEN -1800000 AND 1800000)
) STRICT;
