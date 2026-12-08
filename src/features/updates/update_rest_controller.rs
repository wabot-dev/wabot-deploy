//! What the updates page posts to.

use std::sync::Arc;

use wabot::prelude::*;
use wabot::rest::axum::extract::Request;
use wabot::rest::axum::response::Response;
use wabot::rest::RestResult;

use crate::shell::auth::{signed_in, SessionMiddleware};
use crate::shell::state::ConsoleState;

/// The server half.
#[injectable]
pub struct UpdateRestController {
    state: Arc<ConsoleState>,
    auth: Arc<Auth>,
}

#[rest_controller("/")]
impl UpdateRestController {
    /// Ask GitHub again, rather than explaining the cache to somebody
    /// who just published a release.
    #[post("/updates/check")]
    #[raw]
    #[middleware(SessionMiddleware)]
    async fn check(&self, _request: Request) -> RestResult<Response> {
        let Some(account) = signed_in(&self.auth) else {
            return Ok(crate::shell::auth::see_other("/sign-in"));
        };
        if !crate::domain::authz::node_user::manages_the_machine(&account) {
            return Ok(crate::shell::auth::see_other("/"));
        }

        match crate::features::updates::node_user_check_for_updates::run(
            &self.state.catalogue,
            &account,
        )
        .await
        {
            Ok(()) => Ok(crate::shell::auth::see_other("/node/version")),
            Err(reason) => Ok(crate::shell::auth::back_with_error(
                "/node/version",
                &reason,
            )),
        }
    }

    /// Start an update. Answers immediately; the work outlives the
    /// request and ends by replacing this process.
    #[post("/updates/install")]
    #[raw]
    #[middleware(SessionMiddleware)]
    async fn install(&self, request: Request) -> RestResult<Response> {
        let Some(account) = signed_in(&self.auth) else {
            return Ok(crate::shell::auth::see_other("/sign-in"));
        };
        if !crate::domain::authz::node_user::manages_the_machine(&account) {
            return Ok(crate::shell::auth::see_other("/"));
        }
        let form = match crate::shell::auth::read_form(request).await {
            Ok(form) => form,
            Err(response) => return Ok(response),
        };

        let started = match crate::features::updates::node_user_install_release::run(
            &self.state.database,
            &self.state.config,
            &self.state.catalogue,
            &account,
            crate::shell::auth::field(&form, "tag"),
        )
        .await
        {
            Ok(started) => started,
            Err(reason) => {
                return Ok(crate::shell::auth::back_with_error(
                    "/node/version",
                    &reason,
                ))
            }
        };

        Ok(crate::shell::auth::see_other(&format!(
            "/node/version?{}",
            crate::shell::auth::encode("started", &started.tag)
        )))
    }
}

#[cfg(test)]
mod tests {
    use crate::infra::update::runs;
    use crate::web::console::tests::Console;
    use wabot::rest::axum::http::StatusCode;

    /// The page has to render on a node that cannot reach GitHub — the
    /// version it is running and what happened last time are local
    /// facts, and a network failure must not take them away.
    #[tokio::test]
    async fn the_page_renders_without_the_release_list() {
        let console = Console::new().await;
        let cookie = console.signed_in().await;

        let body = console
            .harness
            .get("/node/version")
            .header("cookie", &cookie)
            .send()
            .await
            .body;

        assert!(
            body.contains(crate::infra::update::VERSION),
            "says what is running"
        );
        // Under this machine's own name, as its Version tab: there is no
        // updates area to be in.
        assert!(
            body.contains(r#"<a href="/node/version" class="active""#),
            "{body}"
        );
    }

    /// The updates area is this machine's Version tab, and a link kept
    /// from before — to the list or to one release's notes — lands there.
    #[tokio::test]
    async fn the_old_updates_pages_go_to_the_version_tab() {
        let console = Console::new().await;
        let cookie = console.signed_in().await;
        for (old, now) in [
            ("/updates", "/node/version"),
            ("/updates/v0.9.0", "/node/version/v0.9.0"),
            (
                "/updates?error=it+was+refused",
                "/node/version?error=it+was+refused",
            ),
        ] {
            let response = console
                .harness
                .get(old)
                .header("cookie", &cookie)
                .send()
                .await;
            assert_eq!(response.header("location"), Some(now), "{old}");
        }
    }

    #[tokio::test]
    async fn only_an_admin_sees_it() {
        let console = Console::new().await;
        let admin = console.signed_in().await;
        let member = console.joined_as(&admin, "member").await;

        let response = console
            .harness
            .get("/node/version")
            .header("cookie", &member)
            .send()
            .await;
        response.assert_status(StatusCode::FOUND);
        assert_eq!(response.header("location"), Some("/"));
    }

    /// Installing is a POST, and a member posting it must not start an
    /// update on somebody else's node.
    #[tokio::test]
    async fn only_an_admin_may_install() {
        let console = Console::new().await;
        let admin = console.signed_in().await;
        let member = console.joined_as(&admin, "member").await;

        let response = console
            .harness
            .post("/updates/install")
            .header("cookie", &member)
            .form(&[("tag", "v9.9.9")])
            .send()
            .await;

        response.assert_status(StatusCode::SEE_OTHER);
        assert_eq!(response.header("location"), Some("/"));
        assert!(runs::latest(&console.database)
            .await
            .expect("read")
            .is_none());
    }

    /// A request with no release named must not reach the part that
    /// downloads things.
    #[tokio::test]
    async fn installing_nothing_is_an_error_not_an_update() {
        let console = Console::new().await;
        let cookie = console.signed_in().await;

        let response = console
            .harness
            .post("/updates/install")
            .header("cookie", &cookie)
            .form(&[("tag", "")])
            .send()
            .await;

        response.assert_status(StatusCode::SEE_OTHER);
        let location = response.header("location").unwrap_or_default();
        assert!(location.starts_with("/node/version?error="), "{location}");
        assert!(runs::latest(&console.database)
            .await
            .expect("read")
            .is_none());
    }

    /// The history is local: it renders whatever the network says.
    #[tokio::test]
    async fn a_finished_run_is_reported_on_the_page() {
        let console = Console::new().await;
        let cookie = console.signed_in().await;

        let run = runs::start(&console.database, "0.1.0", "0.2.0", "v0.2.0", None)
            .await
            .expect("start");
        runs::finish(
            &console.database,
            &run.id,
            runs::Status::Failed,
            Some("the download does not match the published checksum"),
        )
        .await
        .expect("finish");

        let body = console
            .harness
            .get("/node/version")
            .header("cookie", &cookie)
            .send()
            .await
            .body;

        assert!(body.contains("Failed"), "{body}");
        assert!(
            body.contains("does not match the published checksum"),
            "{body}"
        );
    }
}
