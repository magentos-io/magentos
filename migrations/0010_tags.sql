-- Tags are key/value annotations that never block deleting their resource.
-- Typed nullable references keep real foreign keys for every tagged kind.
CREATE TABLE resource_tags (
    id UUID PRIMARY KEY,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    repository_id UUID REFERENCES repositories(id) ON DELETE CASCADE,
    task_id UUID REFERENCES tasks(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    value TEXT NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT resource_tags_exactly_one_target_check
        CHECK (num_nonnulls(project_id, repository_id, task_id) = 1)
);

CREATE UNIQUE INDEX resource_tags_project_key_idx
    ON resource_tags (project_id, key) WHERE project_id IS NOT NULL;
CREATE UNIQUE INDEX resource_tags_repository_key_idx
    ON resource_tags (repository_id, key) WHERE repository_id IS NOT NULL;
CREATE UNIQUE INDEX resource_tags_task_key_idx
    ON resource_tags (task_id, key) WHERE task_id IS NOT NULL;
