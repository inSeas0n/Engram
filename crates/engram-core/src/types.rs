use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};

/// Parse an RFC3339 timestamp into UTC, returning `None` on empty or malformed input.
pub fn parse_rfc3339_utc(ts: &str) -> Option<DateTime<Utc>> {
    let trimmed = ts.trim();
    if trimmed.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(trimmed)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

/// Returns true iff `live_until` is a valid RFC3339 timestamp strictly after `now`.
pub fn live_until_active_opt(live_until: Option<&str>, now: DateTime<Utc>) -> bool {
    live_until
        .and_then(parse_rfc3339_utc)
        .map(|until| until > now)
        .unwrap_or(false)
}

/// Compute an RFC3339 UTC timestamp `minutes` from now (clamped to `1..=240` minutes).
pub fn compute_live_until_rfc3339(minutes: i64) -> String {
    let clamped = minutes.clamp(1, 240);
    (Utc::now() + chrono::Duration::minutes(clamped)).to_rfc3339()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NoteMeta {
    pub id: String,
    pub live: bool,
    #[serde(default)]
    pub live_until: Option<String>,
    pub workspace: Option<String>,
    pub pinned: bool,
    pub created: String,
    pub updated: String,
}

impl NoteMeta {
    pub fn live_until_active(&self, now: DateTime<Utc>) -> bool {
        live_until_active_opt(self.live_until.as_deref(), now)
    }

    pub fn is_live_at(&self, now: DateTime<Utc>) -> bool {
        self.live || self.live_until_active(now)
    }

    pub fn is_live_now(&self) -> bool {
        self.is_live_at(Utc::now())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    pub title: String,
    pub body: String,
    pub live: bool,
    #[serde(default)]
    pub live_until: Option<String>,
    pub workspace: Option<String>,
    pub pinned: bool,
    pub created: String,
    pub updated: String,
    pub file_path: String,
    pub pending_proposals: usize,
}

impl Note {
    pub fn live_until_active(&self, now: DateTime<Utc>) -> bool {
        live_until_active_opt(self.live_until.as_deref(), now)
    }

    pub fn is_live_at(&self, now: DateTime<Utc>) -> bool {
        self.live || self.live_until_active(now)
    }

    pub fn is_live_now(&self) -> bool {
        self.is_live_at(Utc::now())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteSummary {
    pub id: String,
    pub title: String,
    pub preview: String,
    pub live: bool,
    #[serde(default)]
    pub live_until: Option<String>,
    pub workspace: Option<String>,
    pub pinned: bool,
    pub created: String,
    pub updated: String,
    pub pending_proposals: usize,
}

impl NoteSummary {
    pub fn live_until_active(&self, now: DateTime<Utc>) -> bool {
        live_until_active_opt(self.live_until.as_deref(), now)
    }

    pub fn is_live_at(&self, now: DateTime<Utc>) -> bool {
        self.live || self.live_until_active(now)
    }

    pub fn is_live_now(&self) -> bool {
        self.is_live_at(Utc::now())
    }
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

    pub fn parse_strict(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "insight" => Some(ProposalKind::Insight),
            "task" => Some(ProposalKind::Task),
            "link" => Some(ProposalKind::Link),
            "cleanup" => Some(ProposalKind::Cleanup),
            "title" => Some(ProposalKind::Title),
            _ => None,
        }
    }

    pub fn parse(value: &str) -> Self {
        Self::parse_strict(value).unwrap_or(ProposalKind::Insight)
    }
}

impl std::str::FromStr for ProposalKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse_strict(s).ok_or_else(|| {
            format!(
                "Invalid proposal kind '{}'. Expected: insight, task, link, cleanup, title.",
                s.trim()
            )
        })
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

    pub fn parse_strict(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "pending" => Some(ProposalStatus::Pending),
            "accepted" => Some(ProposalStatus::Accepted),
            "dismissed" => Some(ProposalStatus::Dismissed),
            _ => None,
        }
    }

    pub fn parse(value: &str) -> Self {
        Self::parse_strict(value).unwrap_or(ProposalStatus::Pending)
    }
}

impl std::str::FromStr for ProposalStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse_strict(s).ok_or_else(|| {
            format!(
                "Invalid proposal status '{}'. Expected: pending, accepted, dismissed.",
                s.trim()
            )
        })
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

fn deserialize_optional_nullable<'de, D>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateNotePatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_optional_nullable"
    )]
    pub live_until: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_optional_nullable"
    )]
    pub workspace: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn live_until_active_and_expired_semantics() {
        let now = Utc::now();
        let future = (now + Duration::minutes(15)).to_rfc3339();
        let past = (now - Duration::seconds(1)).to_rfc3339();
        let exact = now.to_rfc3339();

        let active_meta = NoteMeta {
            id: "n1".into(),
            live: false,
            live_until: Some(future),
            workspace: None,
            pinned: false,
            created: exact.clone(),
            updated: exact.clone(),
        };
        assert!(active_meta.live_until_active(now));
        assert!(active_meta.is_live_at(now));

        let expired_meta = NoteMeta {
            live_until: Some(past),
            ..active_meta.clone()
        };
        assert!(!expired_meta.live_until_active(now));
        assert!(!expired_meta.is_live_at(now));

        let exact_meta = NoteMeta {
            live_until: Some(exact),
            ..active_meta.clone()
        };
        assert!(!exact_meta.live_until_active(now));
        assert!(!exact_meta.is_live_at(now));

        let bad_meta = NoteMeta {
            live_until: Some("not-a-timestamp".into()),
            ..active_meta
        };
        assert!(!bad_meta.live_until_active(now));
        assert!(!bad_meta.is_live_at(now));
    }

    #[test]
    fn strict_proposal_kind_and_status_parsing() {
        assert_eq!(ProposalKind::parse_strict("insight"), Some(ProposalKind::Insight));
        assert_eq!(ProposalKind::parse_strict("  TASK "), Some(ProposalKind::Task));
        assert_eq!(ProposalKind::parse_strict("link"), Some(ProposalKind::Link));
        assert_eq!(ProposalKind::parse_strict("cleanup"), Some(ProposalKind::Cleanup));
        assert_eq!(ProposalKind::parse_strict("title"), Some(ProposalKind::Title));
        assert_eq!(ProposalKind::parse_strict("bogus"), None);
        assert_eq!(ProposalKind::parse_strict(""), None);
        assert!("bogus".parse::<ProposalKind>().is_err());

        assert_eq!(ProposalStatus::parse_strict("pending"), Some(ProposalStatus::Pending));
        assert_eq!(ProposalStatus::parse_strict(" ACCEPTED "), Some(ProposalStatus::Accepted));
        assert_eq!(ProposalStatus::parse_strict("dismissed"), Some(ProposalStatus::Dismissed));
        assert_eq!(ProposalStatus::parse_strict("unknown"), None);
        assert_eq!(ProposalStatus::parse_strict(""), None);
        assert!("unknown".parse::<ProposalStatus>().is_err());
    }
}
