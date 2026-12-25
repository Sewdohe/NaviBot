use super::auth::{Login, SESSION_LIFETIME};
use super::Shared;
use crate::admin::Admin;
use crate::engine::config::ListEdit;
use crate::types::{LogLevel, WidgetView};
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::convert::Infallible;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt};

const COOKIE: &str = "navi_session";

/// Scripts and styles only from this server, and no embedding in other sites.
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
                   connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

pub fn router(shared: Shared) -> Router {
    let private = Router::new()
        .route("/api/logout", post(logout))
        .route("/api/status", get(status))
        .route("/api/logs", get(logs))
        .route("/api/widgets", get(widgets))
        .route("/api/config", get(config).post(save_config))
        .route("/api/list", post(edit_list))
        .route("/api/plugins", get(plugins))
        .route("/api/plugins/{id}/source", get(plugin_source))
        .route("/api/plugins/{id}/{action}", post(plugin_action))
        .route("/api/catalog", get(catalog))
        .route("/api/commands", get(commands))
        .route("/api/db", get(db_page).post(db_write))
        .route("/api/backup", get(backup))
        .route("/api/reload", post(reload))
        .route("/api/refresh", post(refresh))
        .route_layer(middleware::from_fn_with_state(shared.clone(), require_login));

    Router::new()
        .route("/", get(|| asset("text/html; charset=utf-8", include_str!("assets/index.html"))))
        .route("/app.js", get(|| asset("text/javascript; charset=utf-8", include_str!("assets/app.js"))))
        .route("/app.css", get(|| asset("text/css; charset=utf-8", include_str!("assets/app.css"))))
        .route("/icon.svg", get(|| asset("image/svg+xml", include_str!("assets/icon.svg"))))
        .route("/api/login", post(login))
        .merge(private)
        .layer(middleware::from_fn(protect))
        .with_state(shared)
}

// -------------------------------------------------------------------- plumbing

struct ApiError(StatusCode, String);

impl From<String> for ApiError {
    fn from(message: String) -> Self {
        Self(StatusCode::BAD_REQUEST, message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

type Api<T = Json<Value>> = Result<T, ApiError>;

fn done() -> Api {
    Ok(Json(json!({ "ok": true })))
}

/// `Admin` methods take locks, so they run off the async threads.
async fn with_admin<T: Send + 'static>(
    shared: &Shared,
    f: impl FnOnce(&Admin) -> Result<T, String> + Send + 'static,
) -> Result<T, ApiError> {
    let admin = shared.admin.clone();
    tokio::task::spawn_blocking(move || f(&admin))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(ApiError::from)
}

async fn asset(kind: &'static str, body: &'static str) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "no-cache")], body)
}

/// Runs for every request: blocks cross-site writes and sets security headers.
async fn protect(request: Request, next: Next) -> Response {
    // Other sites can't send a custom header here without permission (which is
    // never given), so requiring one stops them acting as a signed-in user.
    let safe = matches!(*request.method(), Method::GET | Method::HEAD);
    let api = request.uri().path().starts_with("/api/");
    let mut response = if !safe && !request.headers().contains_key("x-navi") {
        ApiError(StatusCode::FORBIDDEN, "missing X-Navi header".into()).into_response()
    } else {
        next.run(request).await
    };
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    if api {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

fn session(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|c| c.trim().split_once('='))
        .find(|(name, _)| *name == COOKIE)
        .map(|(_, token)| token)
}

async fn require_login(State(shared): State<Shared>, request: Request, next: Next) -> Response {
    if session(request.headers()).is_some_and(|t| shared.auth.check(t)) {
        next.run(request).await
    } else {
        ApiError(StatusCode::UNAUTHORIZED, "please sign in".into()).into_response()
    }
}

fn session_cookie(headers: &HeaderMap, token: &str, max_age: u64) -> String {
    let https = headers.get("x-forwarded-proto").is_some_and(|v| v == "https");
    format!(
        "{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{}",
        if https { "; Secure" } else { "" }
    )
}

// -------------------------------------------------------------------- handlers

#[derive(Deserialize)]
struct LoginBody {
    password: String,
}

async fn login(State(shared): State<Shared>, headers: HeaderMap, Json(body): Json<LoginBody>) -> Response {
    match shared.auth.login(body.password).await {
        Login::Ok(token) => {
            shared.admin.log(LogLevel::Info, "Web panel: signed in");
            let cookie = session_cookie(&headers, &token, SESSION_LIFETIME.as_secs());
            ([(header::SET_COOKIE, cookie)], Json(json!({ "ok": true }))).into_response()
        }
        Login::WrongPassword => {
            shared.admin.log(LogLevel::Warn, "Web panel: wrong password");
            ApiError(StatusCode::UNAUTHORIZED, "wrong password".into()).into_response()
        }
        Login::Locked(secs) => ApiError(
            StatusCode::TOO_MANY_REQUESTS,
            format!("too many wrong passwords, try again in {} seconds", secs),
        )
        .into_response(),
    }
}

async fn logout(State(shared): State<Shared>, headers: HeaderMap) -> Response {
    if let Some(token) = session(&headers) {
        shared.auth.logout(token);
    }
    ([(header::SET_COOKIE, session_cookie(&headers, "", 0))], Json(json!({ "ok": true }))).into_response()
}

async fn status(State(shared): State<Shared>) -> Json<Value> {
    let admin = &shared.admin;
    let metrics = admin.metrics();
    let report = admin.report();
    let counts = report.summary().1;
    let failed: Vec<_> = report
        .plugins
        .iter()
        .filter(|p| matches!(p.state, crate::types::PluginState::Failed(_)))
        .map(|p| p.id.clone())
        .collect();
    let discord = admin.discord().lock().unwrap();
    let guilds: Vec<_> = discord.guilds.values().collect();
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "connected": discord.connected,
        "ready": admin.ready(),
        "bot_name": discord.bot_name,
        "guilds": guilds,
        "uptime": metrics.uptime_secs(),
        "total": metrics.total(),
        "history": metrics.history(),
        "plugins": counts,
        "failed": failed,
    }))
}

#[derive(Deserialize)]
struct LogQuery {
    #[serde(default)]
    after: u64,
}

/// Live log lines as server-sent events, starting with the recent backlog.
async fn logs(
    State(shared): State<Shared>,
    Query(query): Query<LogQuery>,
    headers: HeaderMap,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    // Browsers send this by themselves when they reconnect
    let last_id = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok()?.parse().ok())
        .unwrap_or(query.after);
    let (backlog, live) = shared.hub.subscribe(last_id);

    let lines = tokio_stream::iter(backlog)
        .chain(BroadcastStream::new(live).filter_map(Result::ok))
        .map(|line| {
            let id = line.id.to_string();
            Ok(Event::default().id(id).json_data(line).unwrap_or_default())
        });

    let token = session(&headers).unwrap_or_default().to_string();
    let auth = shared.auth.clone();
    let mut stop = shared.stop.clone();
    let stream = futures_until(lines, async move {
        // End the stream when the panel stops or this session is signed out
        loop {
            tokio::select! {
                _ = stop.wait_for(|stop| *stop) => break,
                _ = tokio::time::sleep(std::time::Duration::from_secs(5)) => {
                    if !auth.check(&token) { break }
                }
            }
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

/// Pass `stream` through until `end` finishes.
fn futures_until<S: Stream + Send + 'static>(
    stream: S,
    end: impl std::future::Future<Output = ()> + Send + 'static,
) -> impl Stream<Item = S::Item>
where
    S::Item: Send,
{
    let (tx, rx) = tokio::sync::mpsc::channel(32);
    tokio::spawn(async move {
        tokio::pin!(stream);
        tokio::pin!(end);
        loop {
            tokio::select! {
                _ = &mut end => break,
                _ = tx.closed() => break,
                item = stream.next() => match item {
                    Some(item) => if tx.send(item).await.is_err() { break },
                    None => break,
                },
            }
        }
    });
    tokio_stream::wrappers::ReceiverStream::new(rx)
}

async fn widgets(State(shared): State<Shared>) -> Api<Json<Vec<WidgetView>>> {
    with_admin(&shared, |a| if a.ready() { a.widgets() } else { Ok(vec![]) }).await.map(Json)
}

async fn config(State(shared): State<Shared>) -> Json<Value> {
    let discord = shared.admin.discord().lock().unwrap();
    let counts = discord.role_counts();
    let roles: Vec<_> = discord
        .roles
        .iter()
        .map(|r| json!({ "id": r.id, "name": r.name, "color": r.color, "members": counts.get(&r.id).unwrap_or(&0) }))
        .collect();
    let body = json!({
        "channels": discord.channels,
        "categories": discord.categories,
        "roles": roles,
    });
    drop(discord);
    let mut body = body;
    body["plugins"] = json!(*shared.admin.registry().lock().unwrap());
    Json(body)
}

#[derive(Deserialize)]
struct SaveBody {
    plugin: String,
    key: String,
    value: String,
}

async fn save_config(State(shared): State<Shared>, Json(b): Json<SaveBody>) -> Api {
    with_admin(&shared, move |a| a.save_config(&b.plugin, &b.key, &b.value)).await?;
    done()
}

type Item = HashMap<String, String>;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum ListOp {
    Add { item: Item },
    Update { index: usize, item: Item, was: Item },
    Delete { index: usize, was: Item },
}

#[derive(Deserialize)]
struct ListBody {
    plugin: String,
    key: String,
    #[serde(flatten)]
    op: ListOp,
}

async fn edit_list(State(shared): State<Shared>, Json(b): Json<ListBody>) -> Api {
    with_admin(&shared, move |a| {
        let (edit, was) = match b.op {
            ListOp::Add { item } => (ListEdit::Append(item), None),
            ListOp::Update { index, item, was } => (ListEdit::Update(index, item), Some(was)),
            ListOp::Delete { index, was } => (ListEdit::Delete(index), Some(was)),
        };
        a.edit_list(&b.plugin, &b.key, edit, was.as_ref())
    })
    .await?;
    done()
}

async fn plugins(State(shared): State<Shared>) -> Api<Json<Vec<crate::admin::InstalledPlugin>>> {
    with_admin(&shared, |a| Ok(a.plugins())).await.map(Json)
}

async fn plugin_source(State(shared): State<Shared>, Path(id): Path<String>) -> Api {
    let source = with_admin(&shared, move |a| a.plugin_source(&id)).await?;
    Ok(Json(json!({ "source": source })))
}

async fn plugin_action(State(shared): State<Shared>, Path((id, action)): Path<(String, String)>) -> Api {
    match action.as_str() {
        "enable" => with_admin(&shared, move |a| a.set_enabled(&id, true)).await?,
        "disable" => with_admin(&shared, move |a| a.set_enabled(&id, false)).await?,
        "remove" => with_admin(&shared, move |a| a.remove_plugin(&id)).await?,
        "install" => {
            shared.admin.install_plugin(&id).await?;
            with_admin(&shared, |a| a.reload()).await?;
        }
        _ => return Err(ApiError(StatusCode::NOT_FOUND, "unknown action".into())),
    }
    done()
}

async fn catalog(State(shared): State<Shared>) -> Api<Json<Vec<crate::types::PluginEntry>>> {
    Ok(Json(shared.admin.fetch_manifest().await?))
}

async fn commands(State(shared): State<Shared>) -> Json<Vec<crate::types::CommandInfo>> {
    Json(shared.admin.commands())
}

#[derive(Deserialize)]
struct DbQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    offset: u32,
}

async fn db_page(State(shared): State<Shared>, Query(q): Query<DbQuery>) -> Api<Json<crate::admin::DbPage>> {
    with_admin(&shared, move |a| a.db_page(&q.q, q.offset, 50)).await.map(Json)
}

#[derive(Deserialize)]
struct DbBody {
    key: String,
    value: Option<String>,
}

async fn db_write(State(shared): State<Shared>, Json(b): Json<DbBody>) -> Api {
    with_admin(&shared, move |a| a.db_write(&b.key, b.value.as_deref())).await?;
    done()
}

async fn backup(State(shared): State<Shared>) -> Api<Response> {
    let bytes = with_admin(&shared, |a| a.backup()).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/vnd.sqlite3"),
            (header::CONTENT_DISPOSITION, "attachment; filename=\"navi-backup.db\""),
        ],
        bytes,
    )
        .into_response())
}

async fn reload(State(shared): State<Shared>) -> Api {
    let report = with_admin(&shared, |a| a.reload()).await?;
    Ok(Json(json!({ "message": report.summary().1 })))
}

async fn refresh(State(shared): State<Shared>) -> Api {
    shared.admin.refresh_cache().await?;
    done()
}
