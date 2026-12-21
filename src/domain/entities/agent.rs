//! An agent: a program a person connected, which acts for that person and
//! for nobody else.

use crate::domain::entities::account::Account;
use crate::domain::values::agents_level::AgentLevel;

/// One client, connected by one account, at one of the node's names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub id: String,
    pub account_id: String,
    pub client_id: String,
    /// What the client called itself when it connected. Its own word.
    pub client_name: String,
    /// The name of the node it connected at, as `https://host`.
    pub issuer: String,
    pub created_at: i64,
    pub last_used_at: i64,
    pub last_address: Option<String>,
}

/// The fifth actor. **Always somebody's**: it carries the account that
/// connected it, so what it does is done by that person through it, and
/// it is never more than they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub account: Account,
    pub connection: Connection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantStatus {
    Pending,
    Approved,
    Refused,
    Withdrawn,
}

impl GrantStatus {
    /// Anything this version does not know reads as withdrawn, which
    /// grants nothing.
    pub fn parse(text: &str) -> Self {
        match text {
            "pending" => GrantStatus::Pending,
            "approved" => GrantStatus::Approved,
            "refused" => GrantStatus::Refused,
            _ => GrantStatus::Withdrawn,
        }
    }
}

/// What an agent asked for on a project, or on the node itself, and what
/// it was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub id: String,
    pub connection_id: String,
    /// `None` is the node itself: the machine, its network and its
    /// organisations, which are in no project.
    pub project_id: Option<String>,
    pub asked: AgentLevel,
    /// What was given, which may be less than was asked.
    pub level: Option<AgentLevel>,
    pub reason: String,
    pub code: String,
    pub status: GrantStatus,
    pub created_at: i64,
    /// While pending, when the request lapses. Once approved, when the
    /// grant ends.
    pub expires_at: i64,
}

impl Grant {
    pub fn is_waiting(&self, now: i64) -> bool {
        self.status == GrantStatus::Pending && now < self.expires_at
    }

    /// What this grant gives at `now`: nothing unless it was approved and
    /// has not ended.
    pub fn gives(&self, now: i64) -> Option<AgentLevel> {
        match self.status {
            GrantStatus::Approved if now < self.expires_at => self.level,
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(status: GrantStatus, level: Option<AgentLevel>) -> Grant {
        Grant {
            id: "agr-1".into(),
            connection_id: "agc-1".into(),
            project_id: Some("prj-1".into()),
            asked: AgentLevel::Control,
            level,
            reason: "deploying the fix".into(),
            code: "KDPW".into(),
            status,
            created_at: 0,
            expires_at: 1_000,
        }
    }

    #[test]
    fn a_grant_gives_what_was_approved_and_only_until_it_ends() {
        let approved = grant(GrantStatus::Approved, Some(AgentLevel::Queries));
        assert_eq!(approved.gives(999), Some(AgentLevel::Queries));
        assert_eq!(approved.gives(1_000), None);
    }

    #[test]
    fn what_was_asked_is_not_what_was_given() {
        for status in [
            GrantStatus::Pending,
            GrantStatus::Refused,
            GrantStatus::Withdrawn,
        ] {
            assert_eq!(grant(status, Some(AgentLevel::Control)).gives(0), None);
        }
        assert_eq!(grant(GrantStatus::Approved, None).gives(0), None);
    }

    #[test]
    fn a_status_this_version_does_not_know_grants_nothing() {
        assert_eq!(GrantStatus::parse("permanent"), GrantStatus::Withdrawn);
        assert_eq!(GrantStatus::parse(""), GrantStatus::Withdrawn);
        for (word, status) in [
            ("pending", GrantStatus::Pending),
            ("approved", GrantStatus::Approved),
            ("refused", GrantStatus::Refused),
            ("withdrawn", GrantStatus::Withdrawn),
        ] {
            assert_eq!(GrantStatus::parse(word), status);
        }
    }
}
