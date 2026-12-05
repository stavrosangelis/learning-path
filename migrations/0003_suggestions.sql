-- The agent's latest suggestion for a profile's goal skills, until it is
-- accepted or dismissed. Holds no prompt and no reply text, only checked results.
CREATE TABLE suggestions (
    profile_id INTEGER PRIMARY KEY REFERENCES profiles (id) ON DELETE CASCADE,
    source     TEXT    NOT NULL CHECK (source IN ('ai', 'fallback')),
    -- The model's name for 'ai'; why the AI wasn't used for 'fallback'.
    detail     TEXT    NOT NULL,
    -- What was left out of the answer, one line each.
    notes      TEXT    NOT NULL
) STRICT;

-- Each suggested skill: one from the skills table, or a new one to create on accept.
CREATE TABLE suggested_skills (
    profile_id INTEGER NOT NULL REFERENCES suggestions (profile_id) ON DELETE CASCADE,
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
