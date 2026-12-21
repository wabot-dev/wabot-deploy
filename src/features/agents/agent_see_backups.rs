use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::backups_seen_response::BackupsSeenResponse;
use crate::infra::backup::plan::{self, Cadence};
use crate::infra::clock::now_ms;

pub async fn run(database: &SqliteDatabase, agent: &Agent) -> Result<BackupsSeenResponse, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Queries).await?;
    let planned = plan::plan(database).await;
    let last = plan::last(database).await;
    let now = now_ms();
    let ago = |at: Option<i64>| at.map(|at| (now - at).max(0) / 1000);
    Ok(BackupsSeenResponse {
        destination: planned.destination,
        cadence: match planned.cadence {
            Cadence::Off => "off",
            Cadence::Daily => "daily",
            Cadence::Weekly => "weekly",
        },
        hour_utc: planned.hour,
        weekday: planned.weekday,
        keep_days: planned.keep_days,
        running_now: plan::in_progress(),
        last_tried_seconds_ago: ago(last.at),
        last_good_seconds_ago: ago(last.ok_at),
        last_good_held: last.note,
        last_error: last.error,
    })
}
