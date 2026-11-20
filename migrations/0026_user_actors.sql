-- People signed in through an identity provider act as themselves: the
-- change log records them as `user` actors, by user id.
ALTER TABLE change_log DROP CONSTRAINT change_log_actor_kind_check;
ALTER TABLE change_log
    ADD CONSTRAINT change_log_actor_kind_check
    CHECK (actor_kind IN ('operator', 'agent', 'worker', 'user'));
