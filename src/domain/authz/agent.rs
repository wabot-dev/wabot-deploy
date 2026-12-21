//! What an agent may do on a project, which is never something it holds:
//! it is worked out on every call as **the least of three** — what the
//! project lets any agent hold, what the person it acts for may do there
//! themselves, and what that person granted it.
//!
//! Nothing copies the answer into a token. Lowering a ceiling, removing
//! somebody from a project or withdrawing a grant applies to the next
//! call, and a grant never outlives the standing it was approved under.

use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::roles::Access;

pub fn holds(
    ceiling: Option<AgentLevel>,
    person: Access,
    granted: Option<AgentLevel>,
) -> Option<AgentLevel> {
    Some(ceiling?.min(AgentLevel::of(person)?).min(granted?))
}

/// The most that could be granted to an agent of this person here, which
/// is what a request is checked against before anybody is asked.
pub fn could_hold(ceiling: Option<AgentLevel>, person: Access) -> Option<AgentLevel> {
    Some(ceiling?.min(AgentLevel::of(person)?))
}

/// The same least of three on the node itself. The person's part has no
/// degrees there: the machine is its administrators' and nobody else's,
/// so anybody else's agent holds nothing on it whatever was granted.
pub fn holds_on_the_node(
    ceiling: Option<AgentLevel>,
    manages_the_machine: bool,
    granted: Option<AgentLevel>,
) -> Option<AgentLevel> {
    Some(could_hold_on_the_node(ceiling, manages_the_machine)?.min(granted?))
}

pub fn could_hold_on_the_node(
    ceiling: Option<AgentLevel>,
    manages_the_machine: bool,
) -> Option<AgentLevel> {
    ceiling.filter(|_| manages_the_machine)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::values::roles::ProjectRole;

    const QUERIES: Option<AgentLevel> = Some(AgentLevel::Queries);
    const CONTROL: Option<AgentLevel> = Some(AgentLevel::Control);

    fn deployer() -> Access {
        Access::member(ProjectRole::Deployer)
    }

    fn viewer() -> Access {
        Access::member(ProjectRole::Viewer)
    }

    #[test]
    fn a_closed_project_gives_nothing_whoever_asks_and_whatever_was_granted() {
        for person in [Access::ADMIN, deployer(), viewer()] {
            assert_eq!(holds(None, person, CONTROL), None);
            assert_eq!(could_hold(None, person), None);
        }
    }

    #[test]
    fn nothing_is_held_without_a_grant() {
        assert_eq!(holds(CONTROL, Access::ADMIN, None), None);
    }

    #[test]
    fn an_agent_holds_the_least_of_the_three() {
        assert_eq!(holds(CONTROL, deployer(), CONTROL), CONTROL);
        assert_eq!(holds(QUERIES, deployer(), CONTROL), QUERIES);
        assert_eq!(holds(CONTROL, viewer(), CONTROL), QUERIES);
        assert_eq!(holds(CONTROL, deployer(), QUERIES), QUERIES);
        assert_eq!(holds(CONTROL, Access::NONE, CONTROL), None);
    }

    /// A grant approved while somebody was a deployer is worth a viewer's
    /// the moment they become one, and nothing once they are removed.
    #[test]
    fn a_grant_never_outlives_the_standing_it_was_approved_under() {
        assert_eq!(holds(CONTROL, deployer(), CONTROL), CONTROL);
        assert_eq!(holds(CONTROL, viewer(), CONTROL), QUERIES);
        assert_eq!(holds(CONTROL, Access::NONE, CONTROL), None);
    }

    #[test]
    fn the_node_itself_is_its_administrators_and_closed_until_opened() {
        assert_eq!(holds_on_the_node(CONTROL, true, CONTROL), CONTROL);
        assert_eq!(holds_on_the_node(QUERIES, true, CONTROL), QUERIES);
        assert_eq!(holds_on_the_node(CONTROL, true, QUERIES), QUERIES);
        assert_eq!(holds_on_the_node(CONTROL, true, None), None);
        assert_eq!(holds_on_the_node(None, true, CONTROL), None);
        assert_eq!(holds_on_the_node(CONTROL, false, CONTROL), None);
        assert_eq!(could_hold_on_the_node(CONTROL, false), None);
        assert_eq!(could_hold_on_the_node(None, true), None);
        assert_eq!(could_hold_on_the_node(QUERIES, true), QUERIES);
    }

    /// What a use case asks is "at least this much", and nothing held is
    /// less than anything.
    #[test]
    fn nothing_is_less_than_queries_and_queries_less_than_control() {
        assert!(None < QUERIES && QUERIES < CONTROL);
        assert!(CONTROL >= QUERIES && QUERIES >= QUERIES);
        assert!(QUERIES.lt(&CONTROL) && None::<AgentLevel>.lt(&QUERIES));
    }
}
