//! What a service's connections post to (`docs/connections.md`).

use std::sync::Arc;

use wabot::prelude::*;
use wabot::rest::axum::extract::Request;
use wabot::rest::axum::response::Response;
use wabot::rest::RestResult;

use crate::domain::authz::node_user;
use crate::domain::entities::service::DesiredState;
use crate::features::services::connect_service_request::ConnectServiceRequest;
use crate::features::services::service_rest_controller::locate_for;
use crate::features::services::service_settings_page::Tab;
use crate::features::services::{
    node_user_connect_service, node_user_disconnect_service, tenant_user_connect_service,
    tenant_user_disconnect_service,
};
use crate::shell::auth::{
    back_with_error, field, parse_env, read_form, see_other, signed_in, SessionMiddleware,
};
use crate::shell::state::ConsoleState;

#[injectable]
pub struct ServiceConnectionRestController {
    state: Arc<ConsoleState>,
    auth: Arc<Auth>,
}

impl ServiceConnectionRestController {
    /// A connection changes what the service is started with, so a
    /// running one is deployed again; a stopped one takes it when it is
    /// started.
    async fn deployed_if_running(&self, state: DesiredState, service: &str, release: Option<&str>) {
        if state != DesiredState::Running {
            return;
        }
        let command = crate::infra::deploy::jobs::DeployService::new(service, release);
        if let Err(error) = wabot::async_jobs::run_command(&self.state.container, &command).await {
            tracing::error!(%service, %error, "could not queue a deployment");
        }
    }
}

#[rest_controller("/")]
impl ServiceConnectionRestController {
    #[post("/projects/:project/services/:service/connections")]
    #[raw]
    #[middleware(SessionMiddleware)]
    async fn connect(&self, request: Request) -> RestResult<Response> {
        let path = request.uri().path().to_string();
        let Some((project, service, _)) = locate_for(&self.state, &self.auth, &path).await? else {
            return Ok(see_other("/projects?error=no+such+service"));
        };
        let Some(account) = signed_in(&self.auth) else {
            return Ok(see_other("/sign-in"));
        };
        let tab = Tab::Environment.path(&project.slug, &service.slug);
        let form_page = format!(
            "/projects/{}/services/{}/connections/new",
            project.slug, service.slug
        );
        let form = match read_form(request).await {
            Ok(form) => form,
            Err(response) => return Ok(response),
        };
        let variables = match parse_env(field(&form, "variables")) {
            Ok(variables) => variables,
            Err(reason) => return Ok(back_with_error(&form_page, &reason)),
        };
        // The select posts a database's slug, or a store's and a bucket's.
        let (to, bucket) = match field(&form, "to").split_once('/') {
            Some((store, bucket)) => (store.to_string(), Some(bucket.to_string())),
            None => (field(&form, "to").to_string(), None),
        };
        let asked = ConnectServiceRequest {
            to,
            bucket,
            access: field(&form, "access").to_string(),
            variables,
        };
        let made = match node_user::belongs_here(&account) {
            true => {
                node_user_connect_service::run(
                    &self.state.database,
                    &self.state.deployer,
                    &account,
                    &project,
                    &service,
                    &asked,
                )
                .await
            }
            false => {
                tenant_user_connect_service::run(
                    &self.state.database,
                    &self.state.deployer,
                    &account,
                    &project,
                    &service,
                    &asked,
                )
                .await
            }
        };
        let made = match made {
            Ok(made) => made,
            Err(reason) => return Ok(back_with_error(&form_page, &reason)),
        };
        self.deployed_if_running(
            service.desired_state,
            &made.applied.service_id,
            made.applied.release_id.as_deref(),
        )
        .await;
        Ok(see_other(&format!("{tab}#connections")))
    }

    #[post("/projects/:project/services/:service/connections/:connection/delete")]
    #[raw]
    #[middleware(SessionMiddleware)]
    async fn disconnect(&self, request: Request) -> RestResult<Response> {
        let path = request.uri().path().to_string();
        let Some((project, service, _)) = locate_for(&self.state, &self.auth, &path).await? else {
            return Ok(see_other("/projects?error=no+such+service"));
        };
        let Some(account) = signed_in(&self.auth) else {
            return Ok(see_other("/sign-in"));
        };
        let tab = Tab::Environment.path(&project.slug, &service.slug);
        let named = path
            .trim_end_matches("/delete")
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_string();
        let Some(connection) =
            crate::infra::repositories::connections::find(&self.state.database, &named)
                .await?
                .filter(|connection| connection.service_id == service.id)
        else {
            return Ok(see_other(&format!("{tab}#connections")));
        };
        let gone = match node_user::belongs_here(&account) {
            true => {
                node_user_disconnect_service::run(
                    &self.state.database,
                    &self.state.deployer,
                    &account,
                    &service,
                    &connection,
                )
                .await
            }
            false => {
                tenant_user_disconnect_service::run(
                    &self.state.database,
                    &self.state.deployer,
                    &account,
                    &service,
                    &connection,
                )
                .await
            }
        };
        let applied = match gone {
            Ok(applied) => applied,
            Err(reason) => return Ok(back_with_error(&tab, &reason)),
        };
        self.deployed_if_running(
            service.desired_state,
            &applied.service_id,
            applied.release_id.as_deref(),
        )
        .await;
        Ok(see_other(&format!("{tab}#connections")))
    }
}

#[cfg(test)]
mod tests {
    use crate::domain::entities::database_user::Access;
    use crate::infra::repositories::{connections, database_users, projects, services};
    use crate::web::console::tests::Console;
    use wabot::rest::axum::http::StatusCode;

    async fn post(console: &Console, cookie: &str, path: &str, form: &[(&str, &str)]) -> String {
        let response = console
            .harness
            .post(path)
            .header("cookie", cookie)
            .form(form)
            .send()
            .await;
        response.assert_status(StatusCode::SEE_OTHER);
        response.header("location").unwrap_or_default().to_string()
    }

    async fn page(console: &Console, cookie: &str, path: &str) -> String {
        console
            .harness
            .get(path)
            .header("cookie", cookie)
            .send()
            .await
            .body
    }

    /// What an agent does through `connect_service` a person does here,
    /// by the same commands: the console is not a second way to do it.
    #[tokio::test]
    async fn a_person_connects_a_service_and_sees_whose_user_it_is_on_both_pages() {
        let console = Console::new().await;
        let cookie = console.signed_in().await;
        let project = projects::create(&console.database, "shop")
            .await
            .expect("project");
        let api = services::create(
            &console.database,
            &project.id,
            "api",
            "hub.example.com/shop/app@sha256:abc",
            &[("PORT".to_string(), "8080".to_string())],
        )
        .await
        .expect("api");
        post(
            &console,
            &cookie,
            "/projects/shop/databases",
            &[
                ("name", "Orders"),
                ("postgres_version", "17"),
                ("postgres_memory", &(128 * 1024 * 1024).to_string()),
            ],
        )
        .await;
        let orders = services::in_project(&console.database, &project.id, "orders")
            .await
            .expect("read")
            .expect("the database");

        let form = page(
            &console,
            &cookie,
            "/projects/shop/services/api/connections/new",
        )
        .await;
        assert!(form.contains(r#"<option value="orders">"#), "{form}");
        assert!(form.contains(r#"name="variables""#), "{form}");

        // A database of another project, by its slug: not found, where
        // finding it would hand this service somebody else's data.
        let other = projects::create(&console.database, "billing")
            .await
            .expect("another project");
        post(
            &console,
            &cookie,
            "/projects/billing/databases",
            &[
                ("name", "Invoices"),
                ("postgres_version", "17"),
                ("postgres_memory", &(128 * 1024 * 1024).to_string()),
            ],
        )
        .await;
        assert!(
            services::in_project(&console.database, &other.id, "invoices")
                .await
                .expect("read")
                .is_some()
        );
        let back = post(
            &console,
            &cookie,
            "/projects/shop/services/api/connections",
            &[
                ("to", "invoices"),
                ("access", "read"),
                ("variables", "DATABASE_URL=url"),
            ],
        )
        .await;
        assert!(back.contains("has+no+database+or+store"), "{back}");

        for (variables, why) in [
            ("DATABASE_URL=dsn", "does+not+have"),
            ("PORT=port", "itself+wins"),
            ("no equals sign", "KEY%3Dvalue"),
        ] {
            let back = post(
                &console,
                &cookie,
                "/projects/shop/services/api/connections",
                &[
                    ("to", "orders"),
                    ("access", "write"),
                    ("variables", variables),
                ],
            )
            .await;
            assert!(
                back.starts_with("/projects/shop/services/api/connections/new?error=")
                    && back.contains(why),
                "{variables}: {back}"
            );
        }
        assert!(connections::of_service(&console.database, &api.id)
            .await
            .expect("read")
            .is_empty());

        let back = post(
            &console,
            &cookie,
            "/projects/shop/services/api/connections",
            &[
                ("to", "orders"),
                ("access", "write"),
                ("variables", "DATABASE_URL=url\nPGPASSWORD=password"),
            ],
        )
        .await;
        assert_eq!(
            back,
            "/projects/shop/services/api/settings/environment#connections"
        );
        let user = database_users::of_database(&console.database, &orders.id)
            .await
            .expect("read")
            .pop()
            .expect("its user");
        assert_eq!(
            (user.name.as_str(), user.access),
            ("svc_api", Access::Write)
        );

        let tab = page(
            &console,
            &cookie,
            "/projects/shop/services/api/settings/environment",
        )
        .await;
        assert!(tab.contains("svc_api · write"), "{tab}");
        assert!(tab.contains("DATABASE_URL ← url"), "{tab}");
        assert!(
            !tab.contains(&user.password),
            "the tab names it and shows nothing"
        );

        let of_the_database = page(&console, &cookie, "/projects/shop/services/orders").await;
        assert!(of_the_database.contains("svc_api"), "{of_the_database}");
        assert!(
            !of_the_database.contains(&format!("/users/{}/delete", user.id)),
            "a user a service connects as goes with its connection, and has no button"
        );

        let kept = post(
            &console,
            &cookie,
            "/projects/shop/services/orders/delete",
            &[("confirm", "orders")],
        )
        .await;
        assert!(kept.contains("is+connected"), "{kept}");
        let refused = post(
            &console,
            &cookie,
            &format!("/projects/shop/services/orders/users/{}/delete", user.id),
            &[],
        )
        .await;
        assert!(refused.contains("connects+as+this+user"), "{refused}");

        let held = connections::of_service(&console.database, &api.id)
            .await
            .expect("read");
        post(
            &console,
            &cookie,
            &format!(
                "/projects/shop/services/api/connections/{}/delete",
                held[0].id
            ),
            &[],
        )
        .await;
        assert!(database_users::of_database(&console.database, &orders.id)
            .await
            .expect("read")
            .is_empty());
        let gone = post(
            &console,
            &cookie,
            "/projects/shop/services/orders/delete",
            &[("confirm", "orders")],
        )
        .await;
        assert!(!gone.contains("error="), "{gone}");
    }

    #[tokio::test]
    async fn a_person_makes_a_user_for_what_is_not_a_service_and_deletes_it() {
        let console = Console::new().await;
        let cookie = console.signed_in().await;
        let project = projects::create(&console.database, "shop")
            .await
            .expect("project");
        post(
            &console,
            &cookie,
            "/projects/shop/databases",
            &[
                ("name", "Orders"),
                ("postgres_version", "17"),
                ("postgres_memory", &(128 * 1024 * 1024).to_string()),
            ],
        )
        .await;
        let orders = services::in_project(&console.database, &project.id, "orders")
            .await
            .expect("read")
            .expect("the database");
        let form = page(
            &console,
            &cookie,
            "/projects/shop/services/orders/users/new",
        )
        .await;
        assert!(form.contains(r#"name="access""#), "{form}");

        for name in ["svc_api", "Robert'); DROP TABLE", "orders", "postgres"] {
            let back = post(
                &console,
                &cookie,
                "/projects/shop/services/orders/users",
                &[("name", name), ("access", "read")],
            )
            .await;
            assert!(back.contains("/users/new?error="), "{name}: {back}");
        }
        let back = post(
            &console,
            &cookie,
            "/projects/shop/services/orders/users",
            &[("name", "reports"), ("access", "read")],
        )
        .await;
        assert_eq!(back, "/projects/shop/services/orders#users");
        let user = database_users::of_database(&console.database, &orders.id)
            .await
            .expect("read")
            .pop()
            .expect("made");
        assert_eq!((user.name.as_str(), user.access), ("reports", Access::Read));

        let shown = page(&console, &cookie, "/projects/shop/services/orders").await;
        assert!(shown.contains("reports"), "{shown}");
        assert!(
            shown.contains(&format!("/users/{}/delete", user.id)),
            "{shown}"
        );
        post(
            &console,
            &cookie,
            &format!("/projects/shop/services/orders/users/{}/delete", user.id),
            &[],
        )
        .await;
        assert!(database_users::of_database(&console.database, &orders.id)
            .await
            .expect("read")
            .is_empty());
    }
}
