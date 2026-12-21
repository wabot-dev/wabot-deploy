use std::sync::Arc;

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::keep_images_request::KeepImagesRequest;
use crate::features::node::node_user_set_images_kept;
use crate::features::node::set_images_kept_request::SetImagesKeptRequest;

pub async fn run(
    database: &Arc<SqliteDatabase>,
    agent: &Agent,
    asked: &KeepImagesRequest,
) -> Result<String, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Control).await?;
    let kept = asked.kept.map(|kept| kept as usize);
    node_user_set_images_kept::run(database, &agent.account, &SetImagesKeptRequest { kept })
        .await?;
    Ok(match kept {
        Some(kept) => format!(
            "Each service keeps {kept} image(s), the one it runs among them. What is over that \
             is being collected now."
        ),
        None => "Each service keeps the node's default number of images.".to_string(),
    })
}
