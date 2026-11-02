use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

macro_rules! id_type {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
        #[serde(transparent)]
        pub struct $name(pub Uuid);
    };
}

id_type!(ProjectId);
id_type!(RepositoryId);
id_type!(TaskId);
id_type!(AgentId);

#[derive(Debug, Deserialize, Serialize)]
pub struct CreateProjectRequest {
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct ProjectResponse {
    pub id: ProjectId,
    pub name: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct CreateRepositoryRequest {
    pub project_id: ProjectId,
    pub name: String,
    pub git_remote_url: Url,
    pub default_ref: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct RepositoryResponse {
    pub id: RepositoryId,
    pub project_id: ProjectId,
    pub name: String,
    pub git_remote_url: Url,
    pub default_ref: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct CreateTaskRequest {
    pub repository_id: RepositoryId,
    pub title: String,
    pub base_sha: String,
}

#[derive(Debug, Serialize)]
pub struct TaskResponse {
    pub id: TaskId,
    pub repository_id: RepositoryId,
    pub title: String,
    pub base_sha: String,
    pub status: String,
    pub version: i64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ClaimTaskRequest {
    pub agent_id: AgentId,
    pub requested_lease_seconds: u32,
}

#[derive(Debug, Serialize)]
pub struct ClaimTaskResponse {
    pub task_id: TaskId,
    pub status: String,
    pub lease_epoch: i64,
    pub expires_at: DateTime<Utc>,
}
