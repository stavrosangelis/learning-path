-- App-wide settings: one row. The provider is a name from llm.toml, never a key;
-- NULL means llm.toml's `active` default.
CREATE TABLE settings (
    id       INTEGER PRIMARY KEY CHECK (id = 1),
    provider TEXT    CHECK (length(trim(provider)) > 0)
) STRICT;

INSERT INTO settings (id, provider) VALUES (1, NULL);
