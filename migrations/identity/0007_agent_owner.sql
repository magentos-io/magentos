-- The person who registered each agent, as the agent's events say. The
-- consent screen of a browser sign-in lists the agents its person owns. An
-- agent the operator registered has no owner and is never offered. Agents
-- recorded before this column existed stay without one until their next
-- event, or until `magentos-identity import` runs again.
ALTER TABLE known_agents ADD COLUMN owner_id UUID;
-- Shown beside the agent on the consent screen.
ALTER TABLE known_agents ADD COLUMN name TEXT;

CREATE INDEX known_agents_owner_id_idx ON known_agents (owner_id) WHERE owner_id IS NOT NULL;
