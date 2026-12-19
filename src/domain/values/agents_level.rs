//! How much an agent may hold on a project.
//!
//! Ordered, so the least of several is a comparison. "Nobody" is the
//! absence of a level rather than a level: a grant is never of nothing.

use crate::domain::values::roles::Access;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AgentLevel {
    /// Reads, and changes nothing.
    Queries,
    /// What a deployer does.
    Control,
}

const HOUR_MS: i64 = 60 * 60 * 1000;

impl AgentLevel {
    pub const ALL: [AgentLevel; 2] = [AgentLevel::Queries, AgentLevel::Control];

    pub fn as_str(self) -> &'static str {
        match self {
            AgentLevel::Queries => "queries",
            AgentLevel::Control => "control",
        }
    }

    /// `None` for anything else, "nobody" included: a word this version
    /// does not know grants nothing.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "queries" => Some(AgentLevel::Queries),
            "control" => Some(AgentLevel::Control),
            _ => None,
        }
    }

    /// The most somebody's own standing on a project lets an agent of
    /// theirs hold there. Never the project itself: that is an owner's,
    /// and an owner's is never an agent's.
    pub fn of(access: Access) -> Option<Self> {
        match (access.may_deploy(), access.may_read()) {
            (true, _) => Some(AgentLevel::Control),
            (false, true) => Some(AgentLevel::Queries),
            (false, false) => None,
        }
    }

    /// How long a grant of this may last, in hours, shortest first.
    /// Reading is the common case and the smaller risk, so it may last a
    /// week; control lasts a day at most. Nothing lasts for ever.
    pub fn hours(self) -> &'static [i64] {
        match self {
            AgentLevel::Queries => &[1, 8, 24, 168],
            AgentLevel::Control => &[1, 8, 24],
        }
    }

    /// The length asked for if this level allows it, in milliseconds.
    pub fn lasting(self, hours: i64) -> Option<i64> {
        self.hours().contains(&hours).then(|| hours * HOUR_MS)
    }
}

/// How a ceiling is stored: a level, or the word for none.
pub fn ceiling_word(ceiling: Option<AgentLevel>) -> &'static str {
    ceiling.map(AgentLevel::as_str).unwrap_or("nobody")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::values::roles::ProjectRole;

    #[test]
    fn a_level_survives_the_round_trip_through_storage() {
        for level in AgentLevel::ALL {
            assert_eq!(AgentLevel::parse(level.as_str()), Some(level));
        }
        assert_eq!(ceiling_word(None), "nobody");
        assert_eq!(AgentLevel::parse(ceiling_word(None)), None);
    }

    #[test]
    fn a_word_this_version_does_not_know_grants_nothing() {
        for word in ["", "owner", "CONTROL", "everything"] {
            assert_eq!(AgentLevel::parse(word), None, "{word}");
        }
    }

    #[test]
    fn control_is_more_than_queries() {
        assert!(AgentLevel::Control > AgentLevel::Queries);
    }

    #[test]
    fn an_agent_is_never_more_than_its_person_and_never_an_owner() {
        assert_eq!(AgentLevel::of(Access::NONE), None);
        assert_eq!(
            AgentLevel::of(Access::member(ProjectRole::Viewer)),
            Some(AgentLevel::Queries)
        );
        assert_eq!(
            AgentLevel::of(Access::member(ProjectRole::Deployer)),
            Some(AgentLevel::Control)
        );
        assert_eq!(
            AgentLevel::of(Access::member(ProjectRole::Owner)),
            Some(AgentLevel::Control)
        );
        assert_eq!(AgentLevel::of(Access::ADMIN), Some(AgentLevel::Control));
    }

    #[test]
    fn control_lasts_a_day_at_most_and_queries_a_week() {
        assert_eq!(AgentLevel::Control.lasting(24), Some(24 * HOUR_MS));
        assert_eq!(AgentLevel::Control.lasting(168), None);
        assert_eq!(AgentLevel::Queries.lasting(168), Some(168 * HOUR_MS));
        for level in AgentLevel::ALL {
            assert_eq!(level.lasting(0), None);
            assert_eq!(level.lasting(2), None);
            assert_eq!(level.lasting(-1), None);
            assert_eq!(level.lasting(i64::MAX), None);
        }
    }
}
