ALTER TABLE project_slots ADD COLUMN selected_media_id INTEGER
    GENERATED ALWAYS AS (json_extract(CAST(slot AS TEXT), '$.selected.media_id')) VIRTUAL NOT NULL;
ALTER TABLE project_slots ADD COLUMN selected_revision_id INTEGER
    GENERATED ALWAYS AS (json_extract(CAST(slot AS TEXT), '$.selected.revision_id')) VIRTUAL NOT NULL;
CREATE UNIQUE INDEX project_slot_selected_asset
    ON project_slots(project_id, revision, selected_media_id, selected_revision_id);
