CREATE TABLE project_burst_members (
    project_id INTEGER NOT NULL,
    revision INTEGER NOT NULL,
    anchor_media INTEGER NOT NULL,
    anchor_revision INTEGER NOT NULL,
    position INTEGER NOT NULL CHECK (position >= 0),
    member BLOB NOT NULL,
    PRIMARY KEY (project_id, revision, anchor_media, anchor_revision, position),
    FOREIGN KEY (project_id, revision) REFERENCES project_plans(project_id, revision)
) STRICT;
