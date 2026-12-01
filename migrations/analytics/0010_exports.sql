-- Daily exports of the facts to object storage (docs/ANALYTICS.md,
-- "Exports"): one row per dataset and day written. The service writes it
-- for itself, so it has no `record_change` trigger (see 0001).

CREATE TABLE exports (
    dataset TEXT NOT NULL,
    day DATE NOT NULL,
    -- The object's key under the export location.
    key TEXT NOT NULL,
    rows BIGINT NOT NULL,
    bytes BIGINT NOT NULL,
    -- SHA-256 of the object, in hex.
    sha256 TEXT NOT NULL,
    exported_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (dataset, day)
);
