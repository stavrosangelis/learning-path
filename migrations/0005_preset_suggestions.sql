-- A suggestion can come from a preset too ('preset', with the preset's name in
-- `detail`). SQLite can't change a CHECK, so both tables are rebuilt. The child
-- is moved aside first: dropping the parent while it still points there would
-- delete its rows by cascade. Renaming a table rewrites references to it.
ALTER TABLE suggested_skills RENAME TO suggested_skills_old;

CREATE TABLE suggestions_new (
    profile_id INTEGER PRIMARY KEY REFERENCES profiles (id) ON DELETE CASCADE,
    source     TEXT    NOT NULL CHECK (source IN ('ai', 'fallback', 'preset')),
    -- The model's name for 'ai'; why the AI wasn't used for 'fallback'; the
    -- preset's name for 'preset'.
    detail     TEXT    NOT NULL,
    -- What was left out of the answer, one line each.
    notes      TEXT    NOT NULL
) STRICT;
INSERT INTO suggestions_new SELECT profile_id, source, detail, notes FROM suggestions;

CREATE TABLE suggested_skills (
    profile_id INTEGER NOT NULL REFERENCES suggestions_new (profile_id) ON DELETE CASCADE,
    position   INTEGER NOT NULL,
    skill_id   INTEGER REFERENCES skills (id),
    new_name   TEXT    CHECK (length(trim(new_name)) > 0),
    -- A new skill's parent, by exact name: an existing skill or an earlier new one.
    new_parent TEXT,
    level      TEXT    NOT NULL CHECK (level IN ('beginner', 'intermediate', 'advanced')),
    PRIMARY KEY (profile_id, position),
    CHECK ((skill_id IS NULL) <> (new_name IS NULL)),
    CHECK (new_parent IS NULL OR new_name IS NOT NULL)
) STRICT;
INSERT INTO suggested_skills
    SELECT profile_id, position, skill_id, new_name, new_parent, level FROM suggested_skills_old;

DROP TABLE suggested_skills_old;
DROP TABLE suggestions;
ALTER TABLE suggestions_new RENAME TO suggestions;
