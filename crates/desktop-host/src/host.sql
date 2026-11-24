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
