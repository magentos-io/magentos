ALTER TABLE repositories
    ADD COLUMN connection_id UUID REFERENCES connections(id);

CREATE INDEX repositories_connection_id_idx ON repositories (connection_id)
    WHERE connection_id IS NOT NULL;
