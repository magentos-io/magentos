-- Agents carry tags, so an operator can say what each one can work on.
--
-- A task tag `requires.<x>[=v]` is met only by an agent that carries the tag
-- `requires.<x>`, with the value `v` when the task gives one; `tasks/next`
-- hands a task only to an agent that meets it. The new `agent_id` column is
-- not secret. The `record_change` trigger is recreated only to file a tag
-- change under its agent as well.
ALTER TABLE resource_tags
    ADD COLUMN agent_id UUID REFERENCES agents(id) ON DELETE CASCADE;

ALTER TABLE resource_tags
    DROP CONSTRAINT resource_tags_exactly_one_target_check,
    ADD CONSTRAINT resource_tags_exactly_one_target_check
        CHECK (num_nonnulls(project_id, repository_id, task_id, agent_id) = 1);

CREATE UNIQUE INDEX resource_tags_agent_key_idx
    ON resource_tags (agent_id, key) WHERE agent_id IS NOT NULL;

DROP TRIGGER record_change ON resource_tags;
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON resource_tags
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,project_id,repository_id,task_id,agent_id');
