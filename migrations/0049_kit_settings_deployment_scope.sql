-- Only the deployment's kit settings use the nil UUID as their scope. A
-- repository, project, or organization may have any id, the nil one included
-- (the test organization does), so the check no longer requires the reverse.
-- Replaces the constraint of 0044, which stays as it was applied.
ALTER TABLE kit_settings DROP CONSTRAINT kit_settings_deployment_check;
ALTER TABLE kit_settings ADD CONSTRAINT kit_settings_deployment_check
    CHECK (scope <> 'deployment' OR scope_id = '00000000-0000-0000-0000-000000000000'::uuid);
