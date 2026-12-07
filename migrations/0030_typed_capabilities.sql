-- Typed capabilities replace the `requires.<name>` tags of 0023.
--
-- A task now requires `io.magentos.task.requires.<kind>.<name>`, where the
-- kind is `label`, `hardware`, `capacity`, or `software` and the value is a
-- constraint of that kind; an agent offers `io.magentos.agent.<kind>.<name>`,
-- and its runner host's reported facts. A former `requires.<name>` tag was a
-- label: matched as text, on tasks and agents alike. This migration rewrites
-- those tags as labels, `io.magentos.task.requires.label.<name>` on tasks and
-- `io.magentos.agent.label.<name>` on agents, with their values.
--
-- A tag whose new key would exceed the 63 characters of a tag key, or that
-- the resource already carries, is left as it is: `requires.<name>` is still
-- read as a label for one release. No column changes, none is secret, and the
-- existing `record_change` trigger logs each rewrite.
UPDATE resource_tags tag
SET key = 'io.magentos.task.requires.label.' || substr(tag.key, 10)
WHERE tag.task_id IS NOT NULL
  AND starts_with(tag.key, 'requires.')
  AND char_length('io.magentos.task.requires.label.' || substr(tag.key, 10)) <= 63
  AND NOT EXISTS (
      SELECT 1 FROM resource_tags other
      WHERE other.task_id = tag.task_id
        AND other.key = 'io.magentos.task.requires.label.' || substr(tag.key, 10)
  );

UPDATE resource_tags tag
SET key = 'io.magentos.agent.label.' || substr(tag.key, 10)
WHERE tag.agent_id IS NOT NULL
  AND starts_with(tag.key, 'requires.')
  AND char_length('io.magentos.agent.label.' || substr(tag.key, 10)) <= 63
  AND NOT EXISTS (
      SELECT 1 FROM resource_tags other
      WHERE other.agent_id = tag.agent_id
        AND other.key = 'io.magentos.agent.label.' || substr(tag.key, 10)
  );
