//! The node's front door: one TLS listener, everything behind it.
//!
//! ## It is a router, not a second server
//!
//! The architecture sketch had this driving hyper's accept loop by
//! hand. It does not need to. `serve_on` already terminates TLS with a
//! dynamic certificate resolver, handles upgrades and drains
//! gracefully — so the edge is an ordinary `axum::Router` whose
//! **fallback** decides, per request, whether the control plane
//! answers or a container does.
//!
//! That deletes an accept loop, a graceful-shutdown implementation and
//! a connection tracker from this crate, and it means the edge cannot
//! drift from the rest of the framework on how a connection is served.
//!
//! ## Dispatch is on `Host`, not SNI
//!
//! SNI chooses the certificate, once per connection. Routing is per
//! *request*, because HTTP/2 lets one connection carry requests for
//! several hostnames — a client that coalesces two names onto one
//! connection would otherwise have both served by whichever it
//! happened to dial first.

pub mod acme;
pub mod certs;
pub mod health;
pub mod policy;
pub mod proxy;
pub mod routes;

use std::net::SocketAddr;
use std::sync::Arc;

use wabot::lifecycle::Cancel;
use wabot::rest::axum::extract::{Request, State};
use wabot::rest::axum::http::{header, HeaderValue, StatusCode};
use wabot::rest::axum::response::{IntoResponse, Response};
use wabot::rest::axum::Router;
use wabot::rest::{serve_on, RestServerConfig, TlsMode};
use wabot::sqlite::SqliteDatabase;

use certs::CertResolver;
use proxy::Proxy;
use routes::{Allowed, OwnDoor, RouteTable, Upstream};

/// Everything the edge needs on the request path.
#[derive(Clone)]
pub struct EdgeState {
    routes: Arc<RouteTable>,
    proxy: Proxy,
    /// The node's own API and console, invoked in-process.
    control_plane: Router,
    /// An organisation's console, which is a **different router** rather
    /// than the same one with the scope stamped on the request.
    ///
    /// The pages the machine's operator has are not registered on it at
    /// all, so `/node`, `/updates` and `/organisations` answer 404 in
    /// this frontier by construction — no handler exists to forget the
    /// check in. See `console::tenant`.
    tenant_plane: Router,
    /// The registry alone, for a project's own registry name. Its own
    /// router so that name answers `/v2` and nothing else: the console
    /// on a registry's host would be a login page under a name somebody
    /// chose for `docker login`.
    registry_plane: Router,
    /// Whether an unmatched hostname reaches the control plane. See
    /// [`build`].
    default_to_control_plane: bool,
}

/// Build the edge and load its state from the database.
pub async fn build(
    database: &SqliteDatabase,
    control_plane: Router,
    tenant_plane: Router,
    registry_plane: Router,
    table: Arc<RouteTable>,
) -> anyhow::Result<(EdgeState, Arc<CertResolver>)> {
    // Every name this node can be reached by before ACME. `localhost`
    // is always present so a local `curl` works on a node with no DNS.
    // From the database, not the file: a domain set from the console
    // has to be the one this node presents a certificate for after a
    // restart, or the change lasts exactly until the next boot.
    let domain: Vec<String> = crate::infra::node::settings::domain(database)
        .await
        .into_iter()
        .collect();
    // `own_names` adds the rest — the fallback, and the name every node has
    // whatever else it has. Through one function because the certificate
    // loop builds this same certificate from its own list, and whichever
    // ran last used to win.
    let names = certs::own_names(database, domain).await;
    certs::ensure_self_signed(database, certs::FALLBACK_NAME, &names).await?;

    let resolver = Arc::new(CertResolver::new());
    resolver.replace(&certs::load_all(database).await?)?;

    table.load(routes::load(database).await?);

    // With no routes configured, every hostname reaches the control
    // plane. A fresh node has to be usable at whatever address the
    // operator can reach it on; refusing until they have written a
    // route would make the first request after `install` a 404.
    let default_to_control_plane = table.is_empty();
    if default_to_control_plane {
        tracing::info!("no routes configured; serving the control plane on every hostname");
    } else {
        tracing::info!(hosts = table.hosts().join(", "), "routes loaded");
    }

    Ok((
        EdgeState {
            tenant_plane,
            registry_plane,
            routes: table,
            proxy: Proxy::new(),
            control_plane,
            default_to_control_plane,
        },
        resolver,
    ))
}

/// The HTTPS listener.
pub async fn serve_https(
    state: EdgeState,
    resolver: Arc<CertResolver>,
    bind: SocketAddr,
    cancel: Cancel,
) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(bind).await?;
    let router = Router::new().fallback(dispatch).with_state(state);

    serve_on(
        listener,
        router,
        RestServerConfig::new(bind)
            .with_tls(TlsMode::Resolver(resolver))
            // **The path belongs to the container, not to us.** The
            // framework trims a trailing slash by default so `/users/` and
            // `/users` reach one route, which is right for a server that
            // owns its paths and wrong for a proxy: `/json/` reached a
            // container as `/json`, its own nginx answered `301 → /json/`,
            // and the browser looped for ever on a page that served
            // correctly when asked directly. Nothing logged the rewrite.
            //
            // Reported by Jorge, and settled by reading the *container's*
            // access log — which showed a request for `/json` that nobody
            // had made.
            .without_trailing_slash_normalization()
            .with_shutdown(cancel),
    )
    .await
}

/// What the plain HTTP listener needs: where to redirect, and what to
/// answer a certificate authority with.
#[derive(Clone)]
pub struct HttpState {
    https_port: u16,
    database: Arc<SqliteDatabase>,
}

/// The plain HTTP listener: ACME challenges land here, everything else
/// is redirected.
///
/// Port 80 has to stay open even on an all-HTTPS node, and this is
/// why: HTTP-01 validation is a plaintext fetch, and a redirect to
/// HTTPS would send the authority to a certificate that does not exist
/// yet. The challenge route is therefore matched *before* the
/// redirecting fallback.
pub async fn serve_http(
    https_port: u16,
    database: Arc<SqliteDatabase>,
    bind: SocketAddr,
    cancel: Cancel,
) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(bind).await?;
    let router = Router::new()
        .route(
            &format!("{}:token", acme::CHALLENGE_PREFIX),
            wabot::rest::axum::routing::get(acme_challenge),
        )
        .fallback(redirect_to_https)
        .with_state(HttpState {
            https_port,
            database,
        });

    serve_on(
        listener,
        router,
        // Here too. This listener only redirects to HTTPS, and it builds
        // that redirect from the path it was given — so a trimmed slash
        // would send `http://host/json/` to `https://host/json`, and the
        // container would answer *that* with a redirect back. The loop
        // would survive the fix on the other listener.
        RestServerConfig::new(bind)
            .without_trailing_slash_normalization()
            .with_shutdown(cancel),
    )
    .await
}

/// Answer one HTTP-01 challenge.
///
/// Plain text, exactly the key authorization and nothing else: the
/// authority compares the body byte for byte, so a trailing newline or
/// a JSON wrapper fails the order.
/// `/v2/` and `/v2` are one route, for the paths this node serves itself.
///
/// The root is left alone: `/` trimmed to the empty string is not a path,
/// and the console's own landing page lives there.
fn trim_trailing_slash(request: Request) -> Request {
    let (mut parts, body) = request.into_parts();
    let path = parts.uri.path();
    if path.len() < 2 || !path.ends_with('/') {
        return Request::from_parts(parts, body);
    }

    let trimmed = path.trim_end_matches('/');
    let trimmed = match trimmed.is_empty() {
        true => "/",
        false => trimmed,
    };
    let rebuilt = match parts.uri.query() {
        Some(query) => format!("{trimmed}?{query}"),
        None => trimmed.to_string(),
    };
    if let Ok(uri) = rebuilt.parse() {
        parts.uri = uri;
    }
    Request::from_parts(parts, body)
}

async fn acme_challenge(
    State(state): State<HttpState>,
    wabot::rest::axum::extract::Path(token): wabot::rest::axum::extract::Path<String>,
) -> Response {
    match acme::challenge_response(&state.database, &token).await {
        Ok(Some(response)) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/plain")],
            response,
        )
            .into_response(),
        Ok(None) => {
            tracing::debug!(%token, "challenge asked for but not held");
            (StatusCode::NOT_FOUND, "unknown challenge").into_response()
        }
        Err(error) => {
            tracing::warn!(%error, "could not read the challenge");
            (StatusCode::INTERNAL_SERVER_ERROR, "storage error").into_response()
        }
    }
}

/// Per-request routing.
async fn dispatch(State(state): State<EdgeState>, request: Request) -> Response {
    let host = host_of(&request);

    let (upstream, allowed) = match host.as_deref().and_then(|host| state.routes.route(host)) {
        Some(route) => route,
        None if state.default_to_control_plane => (Upstream::ControlPlane, Allowed::Unsaid),
        None => {
            tracing::debug!(host = host.unwrap_or_default(), "no route");
            return not_found();
        }
    };

    // **Who may ask, before anything answers.** The node's own names carry
    // two doors and the network's calls, told apart by the path; every
    // other name is one door.
    let client = client_address(&request);
    let (allowed, registry) = match &upstream {
        Upstream::ControlPlane => {
            let door = OwnDoor::of(request.uri().path());
            (state.routes.own(door), door == OwnDoor::Registry)
        }
        Upstream::Registry(_) => (Some(allowed), true),
        _ => (Some(allowed), false),
    };
    // An agent's client reaches the console's names from wherever its
    // maker runs it, so the paths it calls take those addresses as well
    // as the console's own list. Nothing else on the name does.
    let an_agent = matches!(upstream, Upstream::ControlPlane | Upstream::Tenant(_))
        && crate::infra::agents::door::is_agents_path(request.uri().path())
        && state.routes.admits_an_agent_from(client);
    if let Some(allowed) = allowed {
        let trusted = client.is_some_and(|address| {
            state.routes.is_here(address) || (registry && state.routes.is_a_node(address))
        });
        if !trusted && !an_agent && !allowed.admits(client) {
            tracing::debug!(
                host = host.unwrap_or_default(),
                client = ?client,
                "refused: not on the allowlist"
            );
            return forbidden(client);
        }
    }

    match upstream {
        // The same in-process router, with the scope stamped on the
        // request before it reaches it.
        //
        // **Decided here and nowhere else.** The extension is read by
        // the session middleware, which runs before every handler, so a
        // page cannot be reached in one scope and rendered in another —
        // and no handler has to remember to narrow, which is the failure
        // mode a query parameter or a path prefix would have had.
        Upstream::Tenant(ref id) => {
            use tower::ServiceExt;
            let mut request = trim_trailing_slash(request);
            request.extensions_mut().insert(Tenancy(id.clone()));
            match state.tenant_plane.clone().oneshot(request).await {
                Ok(response) => response,
                Err(never) => match never {},
            }
        }
        Upstream::Registry(ref id) => {
            use tower::ServiceExt;
            let mut request = trim_trailing_slash(request);
            request.extensions_mut().insert(RegistryScope(id.clone()));
            match state.registry_plane.clone().oneshot(request).await {
                Ok(response) => response,
                Err(never) => match never {},
            }
        }
        // `oneshot` rather than a request to ourselves over loopback:
        // the router is a `tower::Service`, so this is a function
        // call. No socket, no second serialization, no port.
        Upstream::ControlPlane => {
            use tower::ServiceExt;
            // **Our own routes keep the convenience; forwarded ones do
            // not.** The listener serves both, and turning normalisation
            // off for the whole of it took it away from paths this node
            // owns — which are written expecting `/v2` and `/v2/` to be
            // one route. `docker push` asks for `/v2/`, the OCI version
            // check, and got a 404: the push failed with `unauthorized`,
            // which is what a client says when it cannot complete the
            // handshake it never got to start.
            //
            // My own regression, from the fix that stopped trimming for
            // the proxy. The decision belongs here, where it is already
            // known whose path this is, rather than at the listener where
            // it is not.
            let request = trim_trailing_slash(request);
            match state.control_plane.clone().oneshot(request).await {
                Ok(response) => response,
                // `Router`'s error type is `Infallible`; this arm
                // exists only to satisfy the signature.
                Err(never) => match never {},
            }
        }
        Upstream::Redirect(ref target) => moved_to(target, host.as_deref(), &request),
        Upstream::Proxy(_) => {
            // Which copy takes it is the table's to decide — the
            // counter lives there, so two requests in a row do not both
            // land on the first replica.
            let Some(addr) = state.routes.next_upstream(&upstream) else {
                tracing::warn!("a route with nothing behind it");
                return not_found();
            };
            state.proxy.forward(addr, request).await
        }
        Upstream::S3 {
            ref api,
            ref public,
        } => {
            use crate::domain::policies::s3;
            let signature = s3::signature(
                request
                    .headers()
                    .get(header::AUTHORIZATION)
                    .and_then(|value| value.to_str().ok()),
                request.uri().query(),
            );
            let half =
                match s3::destination(request.method().as_str(), signature, !public.is_empty()) {
                    s3::Destination::RefuseV2 => return refused_v2(),
                    s3::Destination::Api => api,
                    s3::Destination::Public => public,
                };
            let Some(addr) = state.routes.next_upstream(&Upstream::Proxy(half.clone())) else {
                tracing::warn!("a route with nothing behind it");
                return not_found();
            };
            state.proxy.forward(addr, request).await
        }
    }
}

/// In S3's own shape, because what reads it is an S3 client: the message
/// is what it prints.
fn refused_v2() -> Response {
    (
        StatusCode::BAD_REQUEST,
        [(header::CONTENT_TYPE, "application/xml")],
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <Error><Code>InvalidRequest</Code><Message>{}</Message></Error>",
            crate::domain::policies::s3::V2_REFUSED
        ),
    )
        .into_response()
}

/// Which tenant's console a request arrived at.
///
/// An extension rather than a header, because a header can be sent by
/// whoever is dialling: this is set from the route the `Host` resolved
/// to, on the way in, and there is no path by which a request can carry
/// one of its own. Absent is the node's own console.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tenancy(pub String);

/// Which project's registry name a request arrived at.
///
/// Set from the route, like [`Tenancy`], so no request can carry one of
/// its own. Absent is the node's own name, where every project's token
/// is accepted for that project's repositories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryScope(pub String);

/// The `Host` a request is for.
///
/// HTTP/2 puts it in `:authority` and omits the header; HTTP/1.1 does
/// the opposite. Reading only one means the edge works on one protocol
/// version and silently 404s on the other.
fn host_of(request: &Request) -> Option<String> {
    request
        .uri()
        .authority()
        .map(|authority| authority.as_str().to_string())
        .or_else(|| {
            request
                .headers()
                .get(header::HOST)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string)
        })
}

/// A name that redirects: 301 to the same path and query on `target`.
///
/// The port the client asked on comes along, which is nothing on a node
/// listening on 443 and is what keeps a development node on another port
/// from sending somebody to a port nothing listens on.
fn moved_to(target: &str, asked: Option<&str>, request: &Request) -> Response {
    let port = asked
        .and_then(|host| host.rsplit_once(':'))
        .and_then(|(_, port)| port.parse::<u16>().ok())
        .filter(|port| *port != 443)
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    let path = request
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or("/");
    match HeaderValue::from_str(&format!("https://{target}{port}{path}")) {
        Ok(location) => (
            StatusCode::MOVED_PERMANENTLY,
            [(header::LOCATION, location)],
        )
            .into_response(),
        Err(_) => (StatusCode::BAD_REQUEST, "bad redirect").into_response(),
    }
}

async fn redirect_to_https(State(state): State<HttpState>, request: Request) -> Response {
    let https_port = state.https_port;
    let Some(host) = host_of(&request) else {
        return (StatusCode::BAD_REQUEST, "missing Host").into_response();
    };
    // The port is rebuilt rather than carried over: the client
    // connected on the HTTP port, and sending them back to it loops.
    let name = host
        .rsplit_once(':')
        .map_or(host.as_str(), |(name, _)| name);
    let authority = if https_port == 443 {
        name.to_string()
    } else {
        format!("{name}:{https_port}")
    };
    let path = request
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or("/");

    let location = format!("https://{authority}{path}");
    match HeaderValue::from_str(&location) {
        // 308, not 302: the method and body have to survive, or a POST
        // quietly becomes a GET on the way to HTTPS.
        Ok(value) => (StatusCode::PERMANENT_REDIRECT, [(header::LOCATION, value)]).into_response(),
        Err(_) => (StatusCode::BAD_REQUEST, "bad Host").into_response(),
    }
}

/// The address the client connected from, as the listener saw it.
/// The address the connection came from, as the kernel saw it.
///
/// Never a header: `X-Forwarded-For` is whatever the client wrote, and
/// this is asked before letting somebody in or letting them change who is.
pub fn client_address(request: &Request) -> Option<std::net::IpAddr> {
    request
        .extensions()
        .get::<wabot::rest::axum::extract::ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip().to_canonical())
}

/// The address is in the answer because it is the one thing the person
/// refused needs in order to be let in, and the one thing they may not
/// know: what their network looks like from here.
fn forbidden(client: Option<std::net::IpAddr>) -> Response {
    let who = client
        .map(|address| address.to_string())
        .unwrap_or_else(|| "this address".to_string());
    (
        StatusCode::FORBIDDEN,
        [(header::CONTENT_TYPE, "application/json")],
        format!(r#"{{"error":{{"message":"{who} is not on this name's allowlist"}}}}"#),
    )
        .into_response()
}

fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        [(header::CONTENT_TYPE, "application/json")],
        r#"{"error":{"message":"no application is configured for this hostname"}}"#,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    /// `/v2/` and `/v2` are one route for the paths this node serves, and
    /// a forwarded path keeps every character.
    ///
    /// Turning normalisation off at the listener — so a proxied `/json/`
    /// would stop reaching a container as `/json` — took it away from this
    /// node's own routes too, which are written expecting both spellings.
    /// `docker push` asks for `/v2/`, the OCI version check, got a 404,
    /// and reported `unauthorized`: what a client says when it cannot
    /// finish a handshake it never began. My own regression, from the fix
    /// one version earlier.
    #[test]
    fn only_the_paths_this_node_serves_lose_a_trailing_slash() {
        let trimmed = |path: &str| {
            let request = Request::builder()
                .uri(format!("https://node.example{path}"))
                .body(wabot::rest::axum::body::Body::empty())
                .expect("request");
            trim_trailing_slash(request).uri().to_string()
        };

        // The one docker asks for.
        assert!(trimmed("/v2/").ends_with("/v2"));
        // Already without, and left alone.
        assert!(trimmed("/v2").ends_with("/v2"));
        // The query survives the rewrite.
        assert!(trimmed("/v2/thing/?a=1").ends_with("/v2/thing?a=1"));
        // And the root is not trimmed into nothing: the console's landing
        // page lives there, and the empty string is not a path.
        assert!(trimmed("/").ends_with('/'));
    }

    use super::*;
    use wabot::rest::axum::routing::get;
    use wabot::testing::RestHarness;

    fn control_plane() -> Router {
        Router::new().route("/whoami", get(|| async { "control-plane" }))
    }

    fn state(default_to_control_plane: bool) -> EdgeState {
        EdgeState {
            routes: Arc::new(RouteTable::new()),
            proxy: Proxy::new(),
            control_plane: control_plane(),
            // A second router that answers differently, so a test can
            // tell which one served — that is the whole property.
            tenant_plane: Router::new().route("/whoami", get(|| async { "tenant-plane" })),
            registry_plane: Router::new().route(
                "/whoami",
                get(|request: Request| async move {
                    match request.extensions().get::<RegistryScope>() {
                        Some(scope) => format!("registry-plane for {}", scope.0),
                        None => "registry-plane for nobody".to_string(),
                    }
                }),
            ),
            default_to_control_plane,
        }
    }

    fn harness(state: EdgeState) -> RestHarness {
        RestHarness::new(Router::new().fallback(dispatch).with_state(state))
    }

    /// A fresh node has to answer on whatever address the operator can
    /// reach it on, or the first request after `install` is a 404.
    /// An organisation's console is a **different router**, not the
    /// same one told to behave differently.
    ///
    /// That is what makes `/node`, `/updates` and `/organisations`
    /// answer 404 in that frontier by construction: they are not
    /// registered on it, so there is no handler to forget the check in.
    /// A branch inside each of them would have been thirty places to
    /// keep in agreement, and the words gave that away long before the
    /// authorisation would have.
    #[tokio::test]
    async fn a_tenants_hostname_reaches_a_different_router() {
        let state = state(false);
        state.routes.replace(vec![
            ("node.example".into(), Upstream::ControlPlane),
            ("acme.example".into(), Upstream::Tenant("tnt-acme".into())),
        ]);

        let app = Router::new().fallback(dispatch).with_state(state);
        for (host, expected) in [
            ("node.example", "control-plane"),
            ("acme.example", "tenant-plane"),
        ] {
            use tower::ServiceExt;
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/whoami")
                        .header("host", host)
                        .body(wabot::rest::axum::body::Body::empty())
                        .expect("request"),
                )
                .await
                .expect("answered");
            let body = wabot::rest::axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body");
            assert_eq!(
                String::from_utf8_lossy(&body),
                expected,
                "{host} reached the wrong router"
            );
        }
    }

    /// A project's registry name reaches the registry alone, and carries
    /// which project it is — the console is not on it, so `/whoami` on
    /// the node's name and on the registry's are answered by different
    /// routers.
    #[tokio::test]
    async fn a_projects_registry_name_reaches_the_registry_with_its_project() {
        let state = state(false);
        state.routes.replace(vec![
            ("node.example".into(), Upstream::ControlPlane),
            (
                "registry.acme.example".into(),
                Upstream::Registry("prj-acme".into()),
            ),
        ]);
        let app = Router::new().fallback(dispatch).with_state(state);

        for (host, expected) in [
            ("node.example", "control-plane"),
            ("registry.acme.example", "registry-plane for prj-acme"),
        ] {
            use tower::ServiceExt;
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/whoami")
                        .header("host", host)
                        .body(wabot::rest::axum::body::Body::empty())
                        .expect("request"),
                )
                .await
                .expect("answered");
            let body = wabot::rest::axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body");
            assert_eq!(String::from_utf8_lossy(&body), expected, "{host}");
        }
    }

    /// The whole of what a redirect promises: permanent, the same path and
    /// query on the other name, and the port the client asked on when it
    /// was not the default — or a development node sends people to a port
    /// nothing listens on.
    #[tokio::test]
    async fn a_redirecting_name_answers_301_to_the_same_path_on_its_target() {
        let state = state(false);
        state.routes.replace(vec![(
            "www.teresaasprilla.com".into(),
            Upstream::Redirect("teresaasprilla.com".into()),
        )]);
        let app = Router::new().fallback(dispatch).with_state(state);

        for (host, path, expected) in [
            (
                "www.teresaasprilla.com",
                "/blog/hola/?p=2&q=a%20b",
                "https://teresaasprilla.com/blog/hola/?p=2&q=a%20b",
            ),
            (
                "www.teresaasprilla.com:9443",
                "/",
                "https://teresaasprilla.com:9443/",
            ),
            (
                "www.teresaasprilla.com:443",
                "/x",
                "https://teresaasprilla.com/x",
            ),
        ] {
            use tower::ServiceExt;
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header("host", host)
                        .body(wabot::rest::axum::body::Body::empty())
                        .expect("request"),
                )
                .await
                .expect("answered");
            assert_eq!(
                response.status(),
                StatusCode::MOVED_PERMANENTLY,
                "{host}{path}"
            );
            assert_eq!(
                response
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|value| value.to_str().ok()),
                Some(expected),
                "{host}{path}"
            );
        }
    }

    #[tokio::test]
    async fn with_no_routes_everything_reaches_the_control_plane() {
        let state = state(true);
        state.routes.replace([]);
        let response = harness(state)
            .get("/whoami")
            .header("host", "anything.example.com")
            .send()
            .await;
        response.assert_ok();
        assert_eq!(response.body, "control-plane");
    }

    #[tokio::test]
    async fn once_routes_exist_an_unknown_host_is_refused() {
        let state = state(false);
        state
            .routes
            .replace([("node.example.com".to_string(), Upstream::ControlPlane)]);
        let harness = harness(state);

        harness
            .get("/whoami")
            .header("host", "node.example.com")
            .send()
            .await
            .assert_ok();

        let response = harness
            .get("/whoami")
            .header("host", "stranger.example.com")
            .send()
            .await;
        response.assert_status(StatusCode::NOT_FOUND);
        assert!(
            response.body.contains("no application is configured"),
            "the 404 says why: {}",
            response.body
        );
    }

    fn only(ranges: &[&str]) -> Allowed {
        Allowed::Only(crate::infra::repositories::allowlists::uncarried(
            &ranges.join(","),
        ))
    }

    /// Ask `app` for `path` on `host`, from `client` as the listener would
    /// have seen it.
    async fn ask(app: &Router, host: &str, path: &str, client: Option<&str>) -> Response {
        use tower::ServiceExt;
        let mut request = Request::builder()
            .uri(path)
            .header("host", host)
            .body(wabot::rest::axum::body::Body::empty())
            .expect("request");
        if let Some(client) = client {
            let address: std::net::IpAddr = client.parse().expect("an address");
            request
                .extensions_mut()
                .insert(wabot::rest::axum::extract::ConnectInfo(SocketAddr::new(
                    address, 50000,
                )));
        }
        app.clone().oneshot(request).await.expect("answered")
    }

    /// The whole feature in one name: on the list comes in, off it is
    /// refused before anything behind the name hears about it, and told
    /// which address was refused — the one thing needed to be let in.
    #[tokio::test]
    async fn a_name_answers_only_the_addresses_on_its_list() {
        let state = state(false);
        state.routes.load(routes::Loaded {
            routes: vec![(
                "acme.example".into(),
                Upstream::Tenant("tnt-acme".into()),
                only(&["203.0.113.0/24"]),
            )],
            console: only(&[]),
            registry: only(&[]),
            agents: Vec::new(),
        });
        let app = Router::new().fallback(dispatch).with_state(state);

        let admitted = ask(&app, "acme.example", "/whoami", Some("203.0.113.9")).await;
        assert_eq!(admitted.status(), StatusCode::OK);

        let refused = ask(&app, "acme.example", "/whoami", Some("198.51.100.4")).await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        let body = wabot::rest::axum::body::to_bytes(refused.into_body(), usize::MAX)
            .await
            .expect("body");
        assert!(
            String::from_utf8_lossy(&body).contains("198.51.100.4"),
            "the refusal names the address: {}",
            String::from_utf8_lossy(&body)
        );
    }

    /// The node's own name is two doors and the network's calls. The
    /// registry under it has its own list, and `/api/network` has none —
    /// or closing the console to an office would cut every other node off.
    #[tokio::test]
    async fn the_nodes_own_name_is_the_console_the_registry_and_the_network() {
        let state = state(false);
        state.routes.load(routes::Loaded {
            routes: vec![(
                "node.example".into(),
                Upstream::ControlPlane,
                only(&["0.0.0.0/0"]),
            )],
            console: only(&["203.0.113.5"]),
            registry: only(&["198.51.100.0/24"]),
            agents: Vec::new(),
        });
        let app = Router::new().fallback(dispatch).with_state(state);

        for (path, client, expected) in [
            ("/whoami", "203.0.113.5", StatusCode::OK),
            ("/whoami", "198.51.100.7", StatusCode::FORBIDDEN),
            ("/v2", "198.51.100.7", StatusCode::NOT_FOUND),
            ("/v2/a/b/manifests/x", "203.0.113.5", StatusCode::FORBIDDEN),
            ("/v2x", "198.51.100.7", StatusCode::FORBIDDEN),
            ("/api/network/errands", "192.0.2.80", StatusCode::NOT_FOUND),
        ] {
            let response = ask(&app, "node.example", path, Some(client)).await;
            assert_eq!(response.status(), expected, "{path} from {client}");
        }
    }

    /// claude.ai connects from Anthropic's addresses, never its person's.
    /// A console closed to an office lets those in on the paths an agent's
    /// client calls, and on nothing else: the pages stay closed to them,
    /// the page a person agrees on included.
    #[tokio::test]
    async fn an_agents_client_is_let_in_on_the_agents_paths_and_nowhere_else() {
        let state = state(false);
        state.routes.load(routes::Loaded {
            routes: vec![
                (
                    "node.example".into(),
                    Upstream::ControlPlane,
                    only(&["0.0.0.0/0"]),
                ),
                (
                    "acme.example".into(),
                    Upstream::Tenant("tnt-acme".into()),
                    only(&["203.0.113.5"]),
                ),
                (
                    "registry.acme.example".into(),
                    Upstream::Registry("prj-acme".into()),
                    only(&["203.0.113.5"]),
                ),
            ],
            console: only(&["203.0.113.5"]),
            registry: only(&["203.0.113.5"]),
            agents: vec!["160.79.104.0/21".parse().expect("a range")],
        });
        let app = Router::new().fallback(dispatch).with_state(state);
        let (anthropic, office, stranger) = ("160.79.106.10", "203.0.113.5", "198.51.100.7");
        // The planes here answer `/whoami` alone, so a path that reached
        // one is a 404 and a client turned away is a 403.
        let (reached, refused) = (StatusCode::NOT_FOUND, StatusCode::FORBIDDEN);

        for (host, path, client, expected) in [
            ("node.example", "/mcp", anthropic, reached),
            ("node.example", "/oauth/token", anthropic, reached),
            ("node.example", "/oauth/register", anthropic, reached),
            (
                "node.example",
                "/.well-known/oauth-protected-resource/mcp",
                anthropic,
                reached,
            ),
            ("node.example", "/mcp", office, reached),
            ("node.example", "/mcp", stranger, refused),
            ("node.example", "/whoami", anthropic, refused),
            ("node.example", "/oauth/authorize", anthropic, refused),
            ("node.example", "/account/agents", anthropic, refused),
            ("node.example", "/v2/mcp", anthropic, refused),
            ("acme.example", "/mcp", anthropic, reached),
            ("acme.example", "/whoami", anthropic, refused),
            ("acme.example", "/mcp", stranger, refused),
            ("registry.acme.example", "/mcp", anthropic, refused),
        ] {
            let response = ask(&app, host, path, Some(client)).await;
            assert_eq!(response.status(), expected, "{host}{path} from {client}");
        }
    }

    /// And with nobody said, the agents' paths are as closed as the
    /// console they are on.
    #[tokio::test]
    async fn with_nobody_added_an_agents_path_takes_the_consoles_list() {
        let state = state(false);
        state.routes.load(routes::Loaded {
            routes: vec![(
                "node.example".into(),
                Upstream::ControlPlane,
                only(&["0.0.0.0/0"]),
            )],
            console: only(&["203.0.113.5"]),
            registry: only(&["203.0.113.5"]),
            agents: Vec::new(),
        });
        let app = Router::new().fallback(dispatch).with_state(state);
        let from = |client: &'static str| ask(&app, "node.example", "/mcp", Some(client));
        assert_eq!(from("160.79.106.10").await.status(), StatusCode::FORBIDDEN);
        assert_eq!(from("203.0.113.5").await.status(), StatusCode::NOT_FOUND);
    }

    /// The machine itself gets in through every door: it is how somebody
    /// on it reaches the console when everything else is wrong.
    #[tokio::test]
    async fn the_machine_itself_is_never_refused() {
        let state = state(false);
        state.routes.load(routes::Loaded {
            routes: vec![("node.example".into(), Upstream::ControlPlane, only(&[]))],
            console: only(&[]),
            registry: only(&[]),
            agents: Vec::new(),
        });
        let app = Router::new().fallback(dispatch).with_state(state);

        for client in ["127.0.0.1", "::1"] {
            let response = ask(&app, "node.example", "/whoami", Some(client)).await;
            assert_eq!(response.status(), StatusCode::OK, "{client}");
        }
    }

    /// A node of the network pulls images from a registry here, so a node
    /// that has called is let through a registry's door — and through no
    /// other.
    #[tokio::test]
    async fn a_node_of_the_network_reaches_a_registry_and_nothing_else() {
        let state = state(false);
        state.routes.load(routes::Loaded {
            routes: vec![
                ("node.example".into(), Upstream::ControlPlane, only(&[])),
                (
                    "registry.acme.example".into(),
                    Upstream::Registry("prj-acme".into()),
                    only(&[]),
                ),
            ],
            console: only(&[]),
            registry: only(&[]),
            agents: Vec::new(),
        });
        state
            .routes
            .node_called_from("nd-far", "192.0.2.80".parse().expect("an address"));
        let app = Router::new().fallback(dispatch).with_state(state);

        for (host, path, expected) in [
            ("registry.acme.example", "/whoami", StatusCode::OK),
            ("node.example", "/v2", StatusCode::NOT_FOUND),
            ("node.example", "/whoami", StatusCode::FORBIDDEN),
        ] {
            let response = ask(&app, host, path, Some("192.0.2.80")).await;
            assert_eq!(response.status(), expected, "{host}{path}");
        }
        let stranger = ask(&app, "registry.acme.example", "/whoami", Some("192.0.2.81")).await;
        assert_eq!(stranger.status(), StatusCode::FORBIDDEN);
    }

    /// A name another node asked this one to serve keeps the list it came
    /// with; an owner older than allowlists said nothing, and its names are
    /// served as they were. A request whose client is unknown passes only a
    /// door open to everyone.
    #[tokio::test]
    async fn an_owner_that_said_nothing_is_served_as_before_and_nobody_is_nobody() {
        let state = state(false);
        state.routes.load(routes::Loaded {
            routes: vec![
                (
                    "old.example".into(),
                    Upstream::Tenant("t".into()),
                    Allowed::Unsaid,
                ),
                (
                    "shut.example".into(),
                    Upstream::Tenant("t".into()),
                    only(&[]),
                ),
                (
                    "open.example".into(),
                    Upstream::Tenant("t".into()),
                    only(&["0.0.0.0/0", "::/0"]),
                ),
            ],
            console: only(&[]),
            registry: only(&[]),
            agents: Vec::new(),
        });
        let app = Router::new().fallback(dispatch).with_state(state);

        for (host, client, expected) in [
            ("old.example", Some("198.51.100.4"), StatusCode::OK),
            ("shut.example", Some("198.51.100.4"), StatusCode::FORBIDDEN),
            ("open.example", Some("2001:db8::7"), StatusCode::OK),
            ("open.example", None, StatusCode::OK),
            ("shut.example", None, StatusCode::FORBIDDEN),
        ] {
            let response = ask(&app, host, "/whoami", client).await;
            assert_eq!(response.status(), expected, "{host} from {client:?}");
        }
    }

    /// Through a real listener, which is what puts the client's address on
    /// the request. The name is closed to everybody, and a connection from
    /// this machine still comes in — which it can only do if the listener
    /// said where it came from: unknown passes only an open door.
    #[tokio::test]
    async fn a_real_connection_arrives_with_the_address_it_came_from() {
        let upstream = echo_upstream().await;
        let state = state(false);
        state.routes.load(routes::Loaded {
            routes: vec![(
                "app.example.com".into(),
                Upstream::Proxy(vec![upstream]),
                only(&[]),
            )],
            console: only(&[]),
            registry: only(&[]),
            agents: Vec::new(),
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("addr");
        let cancel = Cancel::new();
        let router = Router::new().fallback(dispatch).with_state(state);
        let config = RestServerConfig::new(address).with_shutdown(cancel.clone());
        tokio::spawn(async move { serve_on(listener, router, config).await });

        let mut client = TcpStream::connect(address).await.expect("connect");
        client
            .write_all(b"GET / HTTP/1.1\r\nhost: app.example.com\r\nconnection: close\r\n\r\n")
            .await
            .expect("write");
        let mut response = String::new();
        client.read_to_string(&mut response).await.expect("read");
        assert!(response.starts_with("HTTP/1.1 200"), "got: {response}");
        cancel.cancel();
    }

    /// A container that is not listening must read as 502, not as a
    /// panic or a hang.
    #[tokio::test]
    async fn an_unreachable_upstream_is_a_bad_gateway() {
        let state = state(false);
        // Port 1 on loopback: reserved, and nothing will be there.
        state.routes.replace([(
            "app.example.com".to_string(),
            Upstream::Proxy(vec![SocketAddr::from(([127, 0, 0, 1], 1))]),
        )]);

        let response = harness(state)
            .get("/")
            .header("host", "app.example.com")
            .send()
            .await;
        response.assert_status(StatusCode::BAD_GATEWAY);
    }

    async fn http_state(https_port: u16) -> HttpState {
        HttpState {
            https_port,
            database: Arc::new(crate::infra::db::open_in_memory().await.expect("open")),
        }
    }

    #[tokio::test]
    async fn the_redirect_preserves_the_path_and_uses_308() {
        let harness = RestHarness::new(
            Router::new()
                .fallback(redirect_to_https)
                .with_state(http_state(8443).await),
        );

        let response = harness
            .get("/deep/path")
            .header("host", "node.example.com:8080")
            .send()
            .await;

        response.assert_status(StatusCode::PERMANENT_REDIRECT);
        assert_eq!(
            response.header("location"),
            Some("https://node.example.com:8443/deep/path"),
            "the HTTP port must not survive into the redirect, or it loops"
        );
    }

    /// On the standard port the redirect must not spell it out —
    /// `https://host:443` is legal but reads as broken.
    #[tokio::test]
    async fn the_default_https_port_is_implicit() {
        let harness = RestHarness::new(
            Router::new()
                .fallback(redirect_to_https)
                .with_state(http_state(443).await),
        );
        let response = harness
            .get("/")
            .header("host", "node.example.com")
            .send()
            .await;
        assert_eq!(
            response.header("location"),
            Some("https://node.example.com/")
        );
    }

    /// The route the whole of ACME rests on. It must be matched
    /// *before* the redirecting fallback: HTTP-01 validation is a
    /// plaintext fetch, and a 308 to HTTPS would send the authority at
    /// a certificate that does not exist yet.
    #[tokio::test]
    async fn an_acme_challenge_is_answered_in_plain_http() {
        let database = Arc::new(crate::infra::db::open_in_memory().await.expect("open"));
        let state = HttpState {
            https_port: 8443,
            database: database.clone(),
        };

        // Stage a challenge the way an order would.
        database
            .write(|connection| {
                connection.execute(
                    "INSERT INTO acme_challenge \
                       (\"token\", \"response\", \"domain\", \"expires_at\") \
                     VALUES ('tok-123', 'tok-123.keyauth', 'node.example.com', 99999999999999)",
                    [],
                )?;
                Ok(())
            })
            .await
            .expect("stage");

        let harness = RestHarness::new(
            Router::new()
                .route(
                    &format!("{}:token", acme::CHALLENGE_PREFIX),
                    wabot::rest::axum::routing::get(acme_challenge),
                )
                .fallback(redirect_to_https)
                .with_state(state),
        );

        let response = harness
            .get("/.well-known/acme-challenge/tok-123")
            .header("host", "node.example.com")
            .send()
            .await;

        response.assert_ok();
        assert_eq!(
            response.body, "tok-123.keyauth",
            "the authority compares this byte for byte"
        );

        // An unknown token is a 404, not a redirect: a redirect would
        // read to the authority as a broken challenge rather than an
        // absent one.
        let response = harness
            .get("/.well-known/acme-challenge/nope")
            .header("host", "node.example.com")
            .send()
            .await;
        response.assert_status(StatusCode::NOT_FOUND);

        // And everything else still redirects.
        let response = harness
            .get("/anything")
            .header("host", "node.example.com")
            .send()
            .await;
        response.assert_status(StatusCode::PERMANENT_REDIRECT);
    }

    // ---- the upgrade path, end to end ------------------------------
    //
    // `RestHarness` cannot reach this: it drives the router with
    // `oneshot`, and an upgrade is precisely the thing that outlives
    // the response. So these bind real sockets.
    //
    // No WebSocket library. The protocol being upgraded *to* is
    // irrelevant to a proxy — what matters is relaying the 101 and
    // then joining the two raw streams — so the upstream here speaks a
    // two-line echo protocol and the test asserts bytes come back.

    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::{TcpListener, TcpStream};

    /// An upstream that answers 101 and then echoes.
    async fn echo_upstream() -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("addr");

        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut reader = BufReader::new(stream);
                    let mut wants_upgrade = false;

                    // Read the request head.
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                            return;
                        }
                        if line.to_ascii_lowercase().starts_with("upgrade:") {
                            wants_upgrade = true;
                        }
                        if line == "\r\n" || line == "\n" {
                            break;
                        }
                    }

                    let stream = reader.into_inner();
                    let (mut read, mut write) = tokio::io::split(stream);

                    if !wants_upgrade {
                        let _ = write
                            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\nplain")
                            .await;
                        return;
                    }

                    let _ = write
                        .write_all(
                            b"HTTP/1.1 101 Switching Protocols\r\n\
                              connection: upgrade\r\nupgrade: raw-echo\r\n\r\n",
                        )
                        .await;

                    let mut buffer = [0u8; 1024];
                    while let Ok(read_bytes) = read.read(&mut buffer).await {
                        if read_bytes == 0 || write.write_all(&buffer[..read_bytes]).await.is_err()
                        {
                            return;
                        }
                    }
                });
            }
        });

        address
    }

    /// Start the edge on a real port, routing `app.example.com` at
    /// `upstream`.
    async fn edge_on_a_port(upstream: SocketAddr) -> (SocketAddr, Cancel) {
        let state = state(false);
        state.routes.replace([(
            "app.example.com".to_string(),
            Upstream::Proxy(vec![upstream]),
        )]);

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("addr");
        let cancel = Cancel::new();

        let router = Router::new().fallback(dispatch).with_state(state);
        let config = RestServerConfig::new(address).with_shutdown(cancel.clone());
        tokio::spawn(async move { serve_on(listener, router, config).await });

        (address, cancel)
    }

    /// The test M1 exists to pass: a WebSocket-shaped upgrade survives
    /// the proxy in both directions.
    #[tokio::test]
    async fn an_upgraded_connection_is_proxied_both_ways() {
        let upstream = echo_upstream().await;
        let (edge, cancel) = edge_on_a_port(upstream).await;

        let mut client = TcpStream::connect(edge).await.expect("connect");
        client
            .write_all(
                b"GET /socket HTTP/1.1\r\n\
                  host: app.example.com\r\n\
                  connection: Upgrade\r\n\
                  upgrade: raw-echo\r\n\r\n",
            )
            .await
            .expect("write");

        // The 101 has to come back through the edge.
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            let read = client.read(&mut byte).await.expect("read");
            assert_ne!(read, 0, "the edge closed before answering");
            head.push(byte[0]);
        }
        let head = String::from_utf8_lossy(&head);
        assert!(
            head.starts_with("HTTP/1.1 101"),
            "expected an upgrade, got: {head}"
        );

        // And then the streams have to actually be joined — this is
        // the half that a proxy can silently omit while still looking
        // like it works.
        client.write_all(b"ping").await.expect("write");
        let mut echoed = [0u8; 4];
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            client.read_exact(&mut echoed),
        )
        .await
        .expect("the upgraded stream carried data")
        .expect("read");
        assert_eq!(&echoed, b"ping");

        cancel.cancel();
    }

    /// The ordinary path over the same listener, so a failure in the
    /// upgrade test can be told apart from a broken proxy in general.
    #[tokio::test]
    async fn a_plain_request_is_proxied_too() {
        let upstream = echo_upstream().await;
        let (edge, cancel) = edge_on_a_port(upstream).await;

        let mut client = TcpStream::connect(edge).await.expect("connect");
        client
            .write_all(b"GET /thing HTTP/1.1\r\nhost: app.example.com\r\nconnection: close\r\n\r\n")
            .await
            .expect("write");

        let mut response = String::new();
        client.read_to_string(&mut response).await.expect("read");
        assert!(response.starts_with("HTTP/1.1 200"), "got: {response}");
        assert!(response.ends_with("plain"), "got: {response}");

        cancel.cancel();
    }

    async fn saying(word: &'static str) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut reader = BufReader::new(stream);
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                            return;
                        }
                        if line == "\r\n" || line == "\n" {
                            break;
                        }
                    }
                    let _ = reader
                        .into_inner()
                        .write_all(
                            format!(
                                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{word}",
                                word.len()
                            )
                            .as_bytes(),
                        )
                        .await;
                });
            }
        });
        address
    }

    /// One name for a bucket, as on Amazon: what is signed is the API's and
    /// what is not is a public read — and a private bucket has none, so the
    /// API refuses it as Amazon would.
    #[tokio::test]
    async fn a_bucket_name_sends_what_is_signed_to_the_api_and_what_is_not_to_its_public_reads() {
        use tower::ServiceExt;
        let (api, public) = (saying("api").await, saying("public").await);
        let state = state(false);
        state.routes.replace([
            (
                "uploads.files.example".to_string(),
                Upstream::S3 {
                    api: vec![api],
                    public: vec![public],
                },
            ),
            (
                "private.files.example".to_string(),
                Upstream::S3 {
                    api: vec![api],
                    public: Vec::new(),
                },
            ),
        ]);
        let app = Router::new().fallback(dispatch).with_state(state);
        let v4 = "AWS4-HMAC-SHA256 Credential=GK1/20261117/wabot/s3/aws4_request";
        let presigned =
            "/a.txt?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=GK1&X-Amz-Signature=ab";

        for (host, method, path, authorization, expected) in [
            ("uploads.files.example", "GET", "/a.txt", None, "public"),
            ("uploads.files.example", "HEAD", "/a.txt", None, ""),
            ("uploads.files.example", "GET", "/a.txt", Some(v4), "api"),
            ("uploads.files.example", "GET", presigned, None, "api"),
            ("uploads.files.example", "PUT", "/a.txt", None, "api"),
            ("uploads.files.example", "OPTIONS", "/a.txt", None, "api"),
            ("private.files.example", "GET", "/a.txt", None, "api"),
        ] {
            let mut request = Request::builder()
                .method(method)
                .uri(path)
                .header("host", host);
            if let Some(authorization) = authorization {
                request = request.header("authorization", authorization);
            }
            let response = app
                .clone()
                .oneshot(
                    request
                        .body(wabot::rest::axum::body::Body::empty())
                        .expect("request"),
                )
                .await
                .expect("answered");
            assert_eq!(response.status(), StatusCode::OK, "{method} {host}{path}");
            let body = wabot::rest::axum::body::to_bytes(response.into_body(), 1024)
                .await
                .expect("body");
            if method != "HEAD" {
                assert_eq!(body, expected.as_bytes(), "{method} {host}{path}");
            }
        }
    }

    /// What boto3 sends when it is told nothing in `us-east-1`: refused
    /// before it reaches Garage, which would call it anonymous.
    #[tokio::test]
    async fn a_url_signed_the_old_way_is_refused_with_amazons_sentence() {
        use tower::ServiceExt;
        let api = saying("api").await;
        let state = state(false);
        state.routes.replace([(
            "uploads.files.example".to_string(),
            Upstream::S3 {
                api: vec![api],
                public: vec![api],
            },
        )]);
        let app = Router::new().fallback(dispatch).with_state(state);

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/a.txt?AWSAccessKeyId=GK1&Signature=c2ln&Expires=1763400000")
                    .header("host", "uploads.files.example")
                    .body(wabot::rest::axum::body::Body::empty())
                    .expect("request"),
            )
            .await
            .expect("answered");

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = wabot::rest::axum::body::to_bytes(response.into_body(), 1024)
            .await
            .expect("body");
        let body = String::from_utf8_lossy(&body);
        assert!(body.contains("<Code>InvalidRequest</Code>"), "{body}");
        assert!(body.contains("AWS4-HMAC-SHA256"), "{body}");
    }
}
