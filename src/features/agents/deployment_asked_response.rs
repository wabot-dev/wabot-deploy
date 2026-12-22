use crate::domain::entities::service::{DesiredState, Service};

/// A deployment an agent may queue, which its door then does: a
/// deployment outlives the call that asked for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeploymentAskedResponse {
    pub service_id: String,
    /// The release to keep running, when the change was not to the image.
    pub release_id: Option<String>,
    /// Start every copy again even when nothing about it changed: what
    /// the console's Deploy button means.
    pub afresh: bool,
    pub say: String,
}

impl DeploymentAskedResponse {
    /// For a setting a container is created with. **A service somebody
    /// stopped is not started by changing it**: it takes the setting when
    /// it is deployed, and the answer says so.
    pub fn of_a_setting(service: &Service, said: String) -> Self {
        let running = service.desired_state == DesiredState::Running;
        Self {
            service_id: match running {
                true => service.id.clone(),
                false => String::new(),
            },
            release_id: None,
            afresh: false,
            say: match running {
                true => format!(
                    "{said} A deployment with it is queued; describe_service says how it went."
                ),
                false => format!(
                    "{said} \"{}\" is stopped, so nothing was deployed: it takes this when \
                     deploy_service starts it.",
                    service.slug
                ),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(state: DesiredState) -> Service {
        let mut service =
            Service::new("prj-1", "api", "docker.io/library/nginx:1", &[]).expect("a service");
        service.desired_state = state;
        service
    }

    #[test]
    fn a_setting_deploys_what_is_running_and_starts_nothing_somebody_stopped() {
        let running = service(DesiredState::Running);
        let asked = DeploymentAskedResponse::of_a_setting(&running, "Done.".into());
        assert_eq!(asked.service_id, running.id);
        assert!(asked.say.contains("queued"), "{}", asked.say);

        let stopped = service(DesiredState::Stopped);
        let asked = DeploymentAskedResponse::of_a_setting(&stopped, "Done.".into());
        assert_eq!(asked.service_id, "", "nothing names a deployment to queue");
        assert!(asked.say.contains("nothing was deployed"), "{}", asked.say);
    }
}
