CREATE TABLE staged_review_executions (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES review_sessions(id),
    version INTEGER NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('prepared','running','partial','completed')),
    plan_json TEXT NOT NULL
);
CREATE INDEX staged_review_execution_session ON staged_review_executions(session_id,version);
CREATE TABLE staged_review_results (
    execution_id TEXT NOT NULL REFERENCES staged_review_executions(id),
    step INTEGER NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('pending','completed','deferred','rereview','failed')),
    error TEXT, batch_id TEXT REFERENCES retention_batches(id), trash_operation_id TEXT UNIQUE,
    PRIMARY KEY(execution_id,step)
);
