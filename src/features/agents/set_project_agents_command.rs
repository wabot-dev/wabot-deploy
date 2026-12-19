use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::project::Project;
use crate::domain::values::agents_level::AgentLevel;
use crate::infra::agents::grants;
use crate::infra::repositories::projects;

/// What a project lets any agent hold from now on.
///
/// Lowering it needs nothing taken back: what an agent holds is worked
/// out on every call as the least of the ceiling, its person and its
/// grant. **Closing it ends what was granted**, so that opening it again
/// some other day revives nothing a person approved under the old one.
pub struct SetProjectAgents<'a> {
    pub project: &'a Project,
    pub ceiling: Option<AgentLevel>,
}

impl SetProjectAgents<'_> {
    pub async fn run(&self, database: &SqliteDatabase) -> Result<(), String> {
        if !self.project.is_ours() {
            return Err("that project is administered from the node that made it".into());
        }
        projects::set_agents_ceiling(database, &self.project.id, self.ceiling)
            .await
            .map_err(|error| error.to_string())?;
        if self.ceiling.is_none() {
            grants::withdraw_on(database, &self.project.id)
                .await
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

/// The ceiling a form named. "nobody" is a choice like the other two, and
/// a word that is none of the three is a mistake rather than a closed
/// door somebody did not ask for.
pub fn ceiling_named(word: &str) -> Result<Option<AgentLevel>, String> {
    match (word, AgentLevel::parse(word)) {
        ("nobody", _) => Ok(None),
        (_, Some(level)) => Ok(Some(level)),
        _ => Err("choose nobody, queries or control".into()),
    }
}
