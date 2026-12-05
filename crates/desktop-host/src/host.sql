-- Stable owner of local job history, including after the first project is deleted.
CREATE TABLE IF NOT EXISTS desktop_workspace (
    id INTEGER PRIMARY KEY CHECK(id=1),
    project_id INTEGER NOT NULL CHECK(project_id > 0)
) STRICT;

CREATE TABLE IF NOT EXISTS desktop_demo (
    id INTEGER PRIMARY KEY CHECK(id=1),
    scope BLOB NOT NULL CHECK(length(scope) BETWEEN 2 AND 32768)
) STRICT;

CREATE TABLE IF NOT EXISTS desktop_encoder (
    id INTEGER PRIMARY KEY CHECK(id=1),
    directory TEXT NOT NULL CHECK(length(directory) BETWEEN 1 AND 32767)
) STRICT;

CREATE TABLE IF NOT EXISTS desktop_jobs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK(kind IN ('scan','export')),
    state TEXT NOT NULL CHECK(state IN
        ('queued','running','cancelling','succeeded','blocked','cancelled','failed','interrupted')),
    completed INTEGER NOT NULL DEFAULT 0 CHECK(completed >= 0),
    total INTEGER CHECK(total >= completed),
    code TEXT,
    source_id TEXT,
    target TEXT,
    plan BLOB CHECK(length(plan) <= 262144),
    CHECK((kind='scan' AND source_id IS NOT NULL AND target IS NULL AND plan IS NULL)
        OR (kind='export' AND source_id IS NULL AND target IS NOT NULL))
) STRICT;

-- Successful local detection, including zero. No face crops or identities are stored.
CREATE TABLE IF NOT EXISTS desktop_people_scores (
    revision_id INTEGER NOT NULL REFERENCES revisions(id),
    version TEXT NOT NULL,
    score INTEGER NOT NULL CHECK(score BETWEEN 0 AND 1000),
    PRIMARY KEY(revision_id, version)
) STRICT;

-- Normalized face framing center (permille 0..=1000) for smart Fill cropping.
-- NULL means checked and no prominent face was found. No crops or identities are stored.
CREATE TABLE IF NOT EXISTS desktop_face_focus (
    revision_id INTEGER NOT NULL REFERENCES revisions(id),
    version TEXT NOT NULL,
    focus_x INTEGER CHECK(focus_x IS NULL OR focus_x BETWEEN 0 AND 1000),
    focus_y INTEGER CHECK(focus_y IS NULL OR focus_y BETWEEN 0 AND 1000),
    CHECK((focus_x IS NULL) = (focus_y IS NULL)),
    PRIMARY KEY(revision_id, version)
) STRICT;

-- Store new plans here. Historical retries still read desktop_jobs.plan.
CREATE TABLE IF NOT EXISTS desktop_export_plans (
    job_id INTEGER PRIMARY KEY REFERENCES desktop_jobs(id) ON DELETE CASCADE,
    plan BLOB NOT NULL CHECK(length(plan) <= 4194304)
) STRICT;

CREATE TABLE IF NOT EXISTS desktop_job_projects (
    job_id INTEGER PRIMARY KEY REFERENCES desktop_jobs(id) ON DELETE CASCADE,
    project_id INTEGER NOT NULL CHECK(project_id > 0)
) STRICT;

CREATE TABLE IF NOT EXISTS desktop_job_analysis (
    job_id INTEGER PRIMARY KEY REFERENCES desktop_jobs(id) ON DELETE CASCADE
) STRICT;

-- The music file chosen for an export. Its byte evidence is in the plan; the
-- path stays here so the renderer manifest never holds it.
CREATE TABLE IF NOT EXISTS desktop_job_music (
    job_id INTEGER PRIMARY KEY REFERENCES desktop_jobs(id) ON DELETE CASCADE,
    path TEXT NOT NULL CHECK(length(path) BETWEEN 1 AND 32767)
) STRICT;

-- Further tracks played after the first one, in `position` order.
CREATE TABLE IF NOT EXISTS desktop_job_music_extra (
    job_id INTEGER NOT NULL REFERENCES desktop_jobs(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK(position BETWEEN 1 AND 4),
    path TEXT NOT NULL CHECK(length(path) BETWEEN 1 AND 32767),
    PRIMARY KEY(job_id, position)
) STRICT;
