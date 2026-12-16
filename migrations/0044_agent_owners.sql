-- Private agents (docs/AUTHORIZATION.md): the person who registered an agent
-- owns it. They alone watch and steer its work unless a role grants the
-- `*_any` permissions on its project; the owner grant is implicit, not a row
-- of `role_bindings`.
--
-- NULL for an agent the operator registered, and for every agent registered
-- before this migration: no one owns it, and it is its project's, as before.
--
-- Deleting the owner is refused while they own agents, unless forced, which
-- deletes their agents too: setting it to NULL would hand their private work
-- to the project.
ALTER TABLE agents ADD COLUMN owner_id UUID REFERENCES users(id);

CREATE INDEX agents_owner_id_idx ON agents (owner_id) WHERE owner_id IS NOT NULL;

-- The change log of a person lists the agents they register.
DROP TRIGGER record_change ON agents;
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON agents
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,project_id,owner_id');
