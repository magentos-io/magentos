-- Ties tracker links to real connections.
--
-- `task_external_links` was created in 0002 with a free-text `connection_id`.
-- No code wrote to it, so the column can become a typed foreign key: a tracker
-- link must now point at a connection that exists.

ALTER TABLE task_external_links
    ALTER COLUMN connection_id TYPE UUID USING connection_id::uuid,
    ADD CONSTRAINT task_external_links_connection_id_fkey
        FOREIGN KEY (connection_id) REFERENCES connections(id);
