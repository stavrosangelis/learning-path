-- What the user hid on a goal's learning path (D18): the replan preview, by
-- the fingerprint of the changes it showed, and the left-out skills.
ALTER TABLE goals ADD COLUMN hidden_changes TEXT;
ALTER TABLE goals ADD COLUMN left_out_hidden INTEGER NOT NULL DEFAULT 0 CHECK (left_out_hidden IN (0, 1));
