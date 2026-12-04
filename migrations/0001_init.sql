-- All skills: the taxonomy (seeded from data/skills.json at startup, IDs below 100000)
-- and custom skills added by users or the agent (IDs from 100000), shared by all profiles.
-- NOCASE only folds ASCII; the app also checks names with full Unicode case folding.
CREATE TABLE skills (
    id        INTEGER PRIMARY KEY CHECK (id > 0),
    name      TEXT    NOT NULL UNIQUE COLLATE NOCASE CHECK (length(trim(name)) > 0),
    parent_id INTEGER REFERENCES skills (id)
) STRICT;

CREATE TABLE profiles (
    id               INTEGER PRIMARY KEY,
    name             TEXT    NOT NULL CHECK (length(trim(name)) > 0),
    experience_years INTEGER NOT NULL CHECK (experience_years BETWEEN 0 AND 70),
    -- A profile may have no goal yet; kind and text are set or empty together.
    goal_kind        TEXT    CHECK (goal_kind IN ('role', 'project', 'stack')),
    goal             TEXT    CHECK (length(trim(goal)) > 0),
    CHECK ((goal_kind IS NULL) = (goal IS NULL))
) STRICT;

-- Level values match domain::Level::as_str.

-- The profile's current level in each skill it lists.
CREATE TABLE profile_skills (
    profile_id INTEGER NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    skill_id   INTEGER NOT NULL REFERENCES skills (id),
    level      TEXT    NOT NULL CHECK (level IN ('none', 'beginner', 'intermediate', 'advanced')),
    PRIMARY KEY (profile_id, skill_id)
) STRICT;

-- Skills the goal needs, and at what level.
CREATE TABLE goal_skills (
    profile_id INTEGER NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    skill_id   INTEGER NOT NULL REFERENCES skills (id),
    level      TEXT    NOT NULL CHECK (level IN ('beginner', 'intermediate', 'advanced')),
    PRIMARY KEY (profile_id, skill_id)
) STRICT;

-- Skills the user removed from the gap; never listed again, not even as prerequisites.
CREATE TABLE removed_skills (
    profile_id INTEGER NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    skill_id   INTEGER NOT NULL REFERENCES skills (id),
    PRIMARY KEY (profile_id, skill_id)
) STRICT;
