-- The saved learning path. A skill can have a done step at one level and a todo
-- step at a higher one, so the level needed is part of the key.
CREATE TABLE path_steps (
    profile_id INTEGER NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    skill_id   INTEGER NOT NULL REFERENCES skills (id),
    have       TEXT    NOT NULL CHECK (have IN ('none', 'beginner', 'intermediate', 'advanced')),
    need       TEXT    NOT NULL CHECK (need IN ('beginner', 'intermediate', 'advanced')),
    -- The skill that builds on this one; NULL when the goal asks for it.
    needed_for INTEGER REFERENCES skills (id),
    status     TEXT    NOT NULL CHECK (status IN ('todo', 'done')),
    PRIMARY KEY (profile_id, skill_id, need)
) STRICT;
