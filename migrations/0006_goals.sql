-- A profile has any number of goals, each with its own skills, left-out
-- skills, path and suggestion. Profile data isn't carried over (D16): every
-- table that hangs off a profile is rebuilt empty, children first. Skills stay.
DROP TABLE suggested_skills;
DROP TABLE suggestions;
DROP TABLE path_steps;
DROP TABLE removed_skills;
DROP TABLE goal_skills;
DROP TABLE profile_skills;
DROP TABLE profiles;

CREATE TABLE profiles (
    id               INTEGER PRIMARY KEY,
    name             TEXT    NOT NULL CHECK (length(trim(name)) > 0),
    experience_years INTEGER NOT NULL CHECK (experience_years BETWEEN 0 AND 70),
    -- The goal the profile page shows, one of the profile's own; NULL shows the first.
    goal_id          INTEGER REFERENCES goals (id) ON DELETE SET NULL
) STRICT;

-- What the user is aiming for, in their own words.
CREATE TABLE goals (
    id         INTEGER PRIMARY KEY,
    profile_id INTEGER NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    kind       TEXT    NOT NULL CHECK (kind IN ('role', 'project', 'stack')),
    text       TEXT    NOT NULL CHECK (length(trim(text)) > 0)
) STRICT;

-- Level values match domain::Level::as_str.

-- The profile's current level in each skill it lists, shared by its goals.
CREATE TABLE profile_skills (
    profile_id INTEGER NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    skill_id   INTEGER NOT NULL REFERENCES skills (id),
    level      TEXT    NOT NULL CHECK (level IN ('none', 'beginner', 'intermediate', 'advanced')),
    PRIMARY KEY (profile_id, skill_id)
) STRICT;

-- Skills the goal needs, and at what level.
CREATE TABLE goal_skills (
    goal_id  INTEGER NOT NULL REFERENCES goals (id) ON DELETE CASCADE,
    skill_id INTEGER NOT NULL REFERENCES skills (id),
    level    TEXT    NOT NULL CHECK (level IN ('beginner', 'intermediate', 'advanced')),
    PRIMARY KEY (goal_id, skill_id)
) STRICT;

-- Skills the user removed from the goal's gap; never listed again, not even as prerequisites.
CREATE TABLE removed_skills (
    goal_id  INTEGER NOT NULL REFERENCES goals (id) ON DELETE CASCADE,
    skill_id INTEGER NOT NULL REFERENCES skills (id),
    PRIMARY KEY (goal_id, skill_id)
) STRICT;

-- The goal's saved learning path. A skill can have a done step at one level and
-- a todo step at a higher one, so the level needed is part of the key.
CREATE TABLE path_steps (
    goal_id    INTEGER NOT NULL REFERENCES goals (id) ON DELETE CASCADE,
    skill_id   INTEGER NOT NULL REFERENCES skills (id),
    have       TEXT    NOT NULL CHECK (have IN ('none', 'beginner', 'intermediate', 'advanced')),
    need       TEXT    NOT NULL CHECK (need IN ('beginner', 'intermediate', 'advanced')),
    -- The skill that builds on this one; NULL when the goal asks for it.
    needed_for INTEGER REFERENCES skills (id),
    status     TEXT    NOT NULL CHECK (status IN ('todo', 'done')),
    PRIMARY KEY (goal_id, skill_id, need)
) STRICT;

-- The latest suggestion for a goal's skills, until it is accepted or dismissed.
-- Holds no prompt and no reply text, only checked results.
CREATE TABLE suggestions (
    goal_id INTEGER PRIMARY KEY REFERENCES goals (id) ON DELETE CASCADE,
    source  TEXT    NOT NULL CHECK (source IN ('ai', 'fallback', 'preset')),
    -- The model's name for 'ai'; why the AI wasn't used for 'fallback'; the
    -- preset's name for 'preset'.
    detail  TEXT    NOT NULL,
    -- What was left out of the answer, one line each.
    notes   TEXT    NOT NULL
) STRICT;

-- Each suggested skill: one from the skills table, or a new one to create on accept.
CREATE TABLE suggested_skills (
    goal_id    INTEGER NOT NULL REFERENCES suggestions (goal_id) ON DELETE CASCADE,
    position   INTEGER NOT NULL,
    skill_id   INTEGER REFERENCES skills (id),
    new_name   TEXT    CHECK (length(trim(new_name)) > 0),
    -- A new skill's parent, by exact name: an existing skill or an earlier new one.
    new_parent TEXT,
    level      TEXT    NOT NULL CHECK (level IN ('beginner', 'intermediate', 'advanced')),
    PRIMARY KEY (goal_id, position),
    CHECK ((skill_id IS NULL) <> (new_name IS NULL)),
    CHECK (new_parent IS NULL OR new_name IS NOT NULL)
) STRICT;
