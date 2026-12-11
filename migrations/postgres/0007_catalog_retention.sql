-- Track catalog_changelog retention floor for 410 Gone snapshot fallback.

CREATE TABLE catalog_retention (
    id SMALLINT PRIMARY KEY CHECK (id = 1),
    pruned_through_seq BIGINT NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

INSERT INTO catalog_retention (id, pruned_through_seq)
VALUES (1, 0)
ON CONFLICT (id) DO NOTHING;
