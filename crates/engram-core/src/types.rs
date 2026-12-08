use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NoteMeta {
    pub id: String,
    pub live: bool,
    pub workspace: Option<String>,
    pub pinned: bool,
    pub created: String,
    pub updated: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    pub title: String,
    pub body: String,
    pub live: bool,
    pub workspace: Option<String>,
    pub pinned: bool,
    pub created: String,
    pub updated: String,
    pub file_path: String,
    pub pending_proposals: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteSummary {
    pub id: String,
    pub title: String,
    pub preview: String,
    pub live: bool,
    pub workspace: Option<String>,
    pub pinned: bool,
    pub created: String,
    pub updated: String,
    pub pending_proposals: usize,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ProposalKind {
    Insight,
    Task,
    Link,
    Cleanup,
    Title,
}

impl ProposalKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProposalKind::Insight => "insight",
            ProposalKind::Task => "task",
            ProposalKind::Link => "link",
            ProposalKind::Cleanup => "cleanup",
            ProposalKind::Title => "title",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "task" => ProposalKind::Task,
            "link" => ProposalKind::Link,
            "cleanup" => ProposalKind::Cleanup,
            "title" => ProposalKind::Title,
            _ => ProposalKind::Insight,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ProposalStatus {
    Pending,
    Accepted,
    Dismissed,
}

impl ProposalStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProposalStatus::Pending => "pending",
            ProposalStatus::Accepted => "accepted",
            ProposalStatus::Dismissed => "dismissed",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "accepted" => ProposalStatus::Accepted,
            "dismissed" => ProposalStatus::Dismissed,
            _ => ProposalStatus::Pending,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub id: String,
    pub note_id: String,
    pub source: String,
    pub kind: ProposalKind,
    pub content: String,
    pub status: ProposalStatus,
    pub created: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateNotePatch {
    pub body: Option<String>,
    pub live: Option<bool>,
    pub workspace: Option<Option<String>>,
    pub pinned: Option<bool>,
}
