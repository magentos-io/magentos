-- What guardrails decided, from `io.magentos.guardrail.evaluated.v1`: one row
-- per judgement of a task at a moment, and one per node of every tree that
-- took part, whether it matched, did not, or was skipped because an earlier
-- sibling settled its group. Derived data, without the `record_change`
-- trigger (see 0001). Rows hold identifiers, names of guardrails, paths in
-- the trees, and results; never a changed path or a file's content. The
-- projection is `guardrails`; both tables are keyed by the event, so a
-- redelivery changes nothing.

CREATE TABLE fact_guardrail_evaluation (
    event_id TEXT PRIMARY KEY,
    task_id UUID NOT NULL,
    moment TEXT NOT NULL CHECK (moment IN ('claim', 'propose', 'integrate')),
    verdict TEXT NOT NULL CHECK (verdict IN ('allow', 'warn', 'require', 'deny')),
    evaluated_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX fact_guardrail_evaluation_task_idx ON fact_guardrail_evaluation (task_id);
CREATE INDEX fact_guardrail_evaluation_at_idx ON fact_guardrail_evaluation (evaluated_at);

CREATE TABLE fact_guardrail_node (
    event_id TEXT NOT NULL REFERENCES fact_guardrail_evaluation (event_id) ON DELETE CASCADE,
    guardrail TEXT NOT NULL,
    node_path TEXT NOT NULL,
    node_kind TEXT NOT NULL,
    result TEXT NOT NULL CHECK (result IN ('matched', 'not_matched', 'skipped')),
    -- Whether the guardrail applied as a whole, which its root's result says
    -- too; kept so that a question about effects needs no join on the root.
    applied BOOLEAN NOT NULL,
    PRIMARY KEY (event_id, guardrail, node_path)
);

CREATE INDEX fact_guardrail_node_guardrail_idx ON fact_guardrail_node (guardrail, node_path);

ALTER TABLE fact_guardrail_evaluation ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON fact_guardrail_evaluation USING (
    EXISTS (SELECT 1 FROM dim_task task WHERE task.task_id = fact_guardrail_evaluation.task_id)
);
ALTER TABLE fact_guardrail_node ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON fact_guardrail_node USING (
    EXISTS (SELECT 1 FROM fact_guardrail_evaluation evaluation
            WHERE evaluation.event_id = fact_guardrail_node.event_id)
);

-- What the metrics read. Agent, harness, and model are columns of every
-- source; a guardrail judges a change, not an agent, so they are empty here.
CREATE VIEW guardrail_evaluations WITH (security_invoker = true) AS
SELECT evaluation.event_id, evaluation.task_id, task.repository_id, repository.project_id,
       NULL::uuid AS agent_id, NULL::text AS harness, NULL::text AS model,
       evaluation.moment, evaluation.verdict, evaluation.evaluated_at
FROM fact_guardrail_evaluation evaluation
LEFT JOIN dim_task task ON task.task_id = evaluation.task_id
LEFT JOIN dim_repository repository ON repository.repository_id = task.repository_id;

CREATE VIEW guardrail_nodes WITH (security_invoker = true) AS
SELECT node.event_id, evaluation.task_id, task.repository_id, repository.project_id,
       NULL::uuid AS agent_id, NULL::text AS harness, NULL::text AS model,
       node.guardrail, node.node_path, node.node_kind, node.result, node.applied,
       evaluation.moment, evaluation.verdict, evaluation.evaluated_at
FROM fact_guardrail_node node
JOIN fact_guardrail_evaluation evaluation ON evaluation.event_id = node.event_id
LEFT JOIN dim_task task ON task.task_id = evaluation.task_id
LEFT JOIN dim_repository repository ON repository.repository_id = task.repository_id;

GRANT SELECT ON fact_guardrail_evaluation, fact_guardrail_node, guardrail_evaluations,
                guardrail_nodes TO magentos_analytics_reader;

CREATE VIEW bi.guardrail_evaluations WITH (security_invoker = true)
    AS SELECT * FROM guardrail_evaluations;
CREATE VIEW bi.guardrail_nodes WITH (security_invoker = true) AS SELECT * FROM guardrail_nodes;
GRANT SELECT ON bi.guardrail_evaluations, bi.guardrail_nodes,
                fact_guardrail_evaluation, fact_guardrail_node,
                guardrail_evaluations, guardrail_nodes TO magentos_analytics_bi;
