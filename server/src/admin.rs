use super::{Device, Devices, HttpResult, Invite, Shared, device_status, disk};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderValue, Method, StatusCode, header, uri::Authority},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use serde::Deserialize;
use std::net::Ipv4Addr;
use uuid::Uuid;

pub fn lan_host() -> Result<Option<Ipv4Addr>, &'static str> {
    let value = match std::env::var("GAMESYNC_ADMIN_LAN_HOST") {
        Ok(value) if value.is_empty() => return Ok(None),
        Ok(value) => value,
        Err(std::env::VarError::NotPresent) => return Ok(None),
        Err(_) => return Err("GAMESYNC_ADMIN_LAN_HOST must be valid text"),
    };
    let ip = value
        .parse::<Ipv4Addr>()
        .ok()
        .filter(Ipv4Addr::is_private)
        .ok_or("GAMESYNC_ADMIN_LAN_HOST must be a private IPv4 address")?;
    Ok(Some(ip))
}

pub fn routes(server: Shared, lan_host: Option<Ipv4Addr>) -> Router {
    Router::new()
        .route("/", get(page))
        .route("/admin", get(page))
        .route("/admin/", get(page))
        .route(
            "/admin/admin.css",
            get(|| async { asset("text/css; charset=utf-8", include_str!("../web/admin.css")) }),
        )
        .route(
            "/admin/admin.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_str!("../web/admin.js"),
                )
            }),
        )
        .route("/admin/api/devices", get(list))
        .route("/admin/api/devices/{device}", delete(revoke))
        .route(
            "/admin/api/invitations",
            post(invite).layer(DefaultBodyLimit::max(128)),
        )
        .layer(middleware::from_fn_with_state(lan_host, allowed_browser))
        .with_state(server)
}

async fn page() -> impl IntoResponse {
    asset(
        "text/html; charset=utf-8",
        include_str!("../web/admin.html"),
    )
}

fn asset(content_type: &'static str, body: &'static str) -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; form-action 'none'; frame-ancestors 'none'; base-uri 'none'",
            ),
            (header::REFERRER_POLICY, "no-referrer"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        body,
    )
}

async fn allowed_browser(
    State(lan_host): State<Option<Ipv4Addr>>,
    request: axum::extract::Request,
    next: Next,
) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<Authority>().ok());
    let allowed_host = host.as_ref().is_some_and(|authority| {
        let hostname = authority.host();
        matches!(hostname, "localhost" | "127.0.0.1" | "[::1]")
            || hostname
                .parse::<Ipv4Addr>()
                .is_ok_and(|ip| Some(ip) == lan_host)
    });
    // A foreign page cannot send the required header without a CORS preflight.
    // The Host check also blocks pages whose origin resolves to loopback later.
    let same_origin = match request.headers().get(header::ORIGIN) {
        None => true,
        Some(origin) => {
            host.is_some_and(|authority| origin == format!("http://{authority}").as_str())
        }
    };
    let safe_method = matches!(*request.method(), Method::GET | Method::HEAD);
    if !allowed_host
        || !same_origin
        || (!safe_method
            && request.headers().get("x-gamesync-admin") != Some(&HeaderValue::from_static("1")))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn list(State(server): State<Shared>) -> HttpResult<Json<Vec<Device>>> {
    disk(move || {
        Devices::open(&server.data)
            .and_then(|devices| devices.list())
            .map(Json)
            .map_err(device_status)
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Invitation {
    administrator: bool,
}

async fn invite(
    State(server): State<Shared>,
    Json(input): Json<Invitation>,
) -> HttpResult<Json<Invite>> {
    disk(move || {
        let code = Devices::open(&server.data)
            .and_then(|devices| devices.invite(input.administrator))
            .map_err(device_status)?;
        eprintln!("web administrator created an invitation");
        Ok(Json(Invite { code }))
    })
    .await
}

async fn revoke(State(server): State<Shared>, Path(device): Path<Uuid>) -> HttpResult<StatusCode> {
    disk(move || {
        if !Devices::open(&server.data)
            .and_then(|devices| devices.revoke(device))
            .map_err(device_status)?
        {
            return Err(StatusCode::NOT_FOUND);
        }
        eprintln!("device {device} revoked by web administrator");
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}
