CREATE TABLE project_roots (
    id INTEGER PRIMARY KEY,
    current_revision INTEGER NOT NULL CHECK (current_revision > 0),
    FOREIGN KEY (id, current_revision) REFERENCES project_revisions(project_id, revision)
        DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE project_revisions (
    project_id INTEGER NOT NULL REFERENCES project_roots(id),
    revision INTEGER NOT NULL CHECK (revision > 0),
    kind TEXT NOT NULL,
    settings BLOB NOT NULL,
    edit_head INTEGER CHECK (edit_head <= revision),
    redo_head INTEGER CHECK (redo_head <= revision),
    PRIMARY KEY (project_id, revision),
    FOREIGN KEY (project_id, edit_head) REFERENCES project_edit_batches(project_id, revision)
        DEFERRABLE INITIALLY DEFERRED,
    FOREIGN KEY (project_id, redo_head) REFERENCES project_redo_frames(project_id, revision)
        DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE project_edit_batches (
    project_id INTEGER NOT NULL,
    revision INTEGER NOT NULL,
    parent_edit INTEGER CHECK (parent_edit < revision),
    operations BLOB NOT NULL,
    PRIMARY KEY (project_id, revision),
    FOREIGN KEY (project_id, revision) REFERENCES project_revisions(project_id, revision)
        DEFERRABLE INITIALLY DEFERRED,
    FOREIGN KEY (project_id, parent_edit) REFERENCES project_edit_batches(project_id, revision)
) STRICT;

CREATE TABLE project_redo_frames (
    project_id INTEGER NOT NULL,
    revision INTEGER NOT NULL,
    edit INTEGER NOT NULL CHECK (edit < revision),
    next_frame INTEGER CHECK (next_frame < revision),
    PRIMARY KEY (project_id, revision),
    FOREIGN KEY (project_id, revision) REFERENCES project_revisions(project_id, revision)
        DEFERRABLE INITIALLY DEFERRED,
    FOREIGN KEY (project_id, edit) REFERENCES project_edit_batches(project_id, revision),
    FOREIGN KEY (project_id, next_frame) REFERENCES project_redo_frames(project_id, revision)
) STRICT;

CREATE TABLE project_plans (
    project_id INTEGER NOT NULL,
    revision INTEGER NOT NULL,
    header BLOB NOT NULL,
    PRIMARY KEY (project_id, revision),
    FOREIGN KEY (project_id, revision) REFERENCES project_revisions(project_id, revision)
        DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE project_slots (
    project_id INTEGER NOT NULL,
    revision INTEGER NOT NULL,
    position INTEGER NOT NULL CHECK (position >= 0),
    slot BLOB NOT NULL,
    PRIMARY KEY (project_id, revision, position),
    FOREIGN KEY (project_id, revision) REFERENCES project_plans(project_id, revision)
) STRICT;

CREATE TABLE project_notices (
    project_id INTEGER NOT NULL,
    revision INTEGER NOT NULL,
    position INTEGER NOT NULL CHECK (position >= 0),
    notice BLOB NOT NULL,
    PRIMARY KEY (project_id, revision, position),
    FOREIGN KEY (project_id, revision) REFERENCES project_plans(project_id, revision)
) STRICT;
