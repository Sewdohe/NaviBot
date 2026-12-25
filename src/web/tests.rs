use super::*;
use crate::engine::tests::{bot, TestBot};
use reqwest::{Client, RequestBuilder, StatusCode};
use serde_json::{json, Value};

const PASSWORD: &str = "correct horse";

struct Panel {
    bot: TestBot,
    hub: LogHub,
    url: String,
    client: Client,
    cookie: String,
    _stop: watch::Sender<bool>,
}

impl Panel {
    async fn start() -> Self {
        let bot = bot(&[(
            "shop",
            r#"navi.register_config("shop", {
                 { key = "price", name = "Price", description = "", type = "number", default = 5 },
                 { key = "tags", name = "Tags", description = "", type = "list",
                   item_schema = { { key = "name", name = "Name", type = "string" } } } })"#,
        )]);
        let hub = LogHub::default();
        let (stop, stopped) = watch::channel(false);
        let app = routes::router(Shared {
            admin: bot.admin.clone(),
            hub: hub.clone(),
            auth: Arc::new(Auth::new(auth::hash_password(PASSWORD).unwrap())),
            stop: stopped,
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        Self { bot, hub, url, client: Client::new(), cookie: String::new(), _stop: stop }
    }

    fn get(&self, path: &str) -> RequestBuilder {
        self.client.get(format!("{}{}", self.url, path)).header("cookie", &self.cookie)
    }

    fn post(&self, path: &str, body: Value) -> RequestBuilder {
        self.client
            .post(format!("{}{}", self.url, path))
            .header("cookie", &self.cookie)
            .header("x-navi", "1")
            .json(&body)
    }

    async fn login(&mut self, password: &str) -> StatusCode {
        let r = self.post("/api/login", json!({ "password": password })).send().await.unwrap();
        if let Some(cookie) = r.headers().get("set-cookie") {
            let cookie = cookie.to_str().unwrap();
            assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
            self.cookie = cookie.split(';').next().unwrap().to_string();
        }
        r.status()
    }
}

async fn status(request: RequestBuilder) -> StatusCode {
    request.send().await.unwrap().status()
}

#[tokio::test(flavor = "multi_thread")]
async fn everything_but_the_login_page_needs_a_session() {
    let mut p = Panel::start().await;
    let reads = [
        "/api/status", "/api/logs", "/api/widgets", "/api/config", "/api/plugins", "/api/catalog",
        "/api/plugins/shop/source", "/api/commands", "/api/db", "/api/backup",
    ];
    let writes = [
        "/api/config", "/api/list", "/api/db", "/api/reload", "/api/refresh", "/api/logout",
        "/api/plugins/shop/remove",
    ];
    for cookie in ["", "navi_session=", "navi_session=0000", "other=1"] {
        p.cookie = cookie.into();
        for path in reads {
            assert_eq!(status(p.get(path)).await, StatusCode::UNAUTHORIZED, "{path}");
        }
        for path in writes {
            assert_eq!(status(p.post(path, json!({}))).await, StatusCode::UNAUTHORIZED, "{path}");
        }
    }
    for path in ["/", "/app.js", "/app.css", "/icon.svg"] {
        let r = p.get(path).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{path}");
        assert!(r.headers()["content-security-policy"].to_str().unwrap().contains("default-src 'none'"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sessions_start_and_end() {
    let mut p = Panel::start().await;
    assert_eq!(p.login("wrong").await, StatusCode::UNAUTHORIZED);
    assert_eq!(p.login(PASSWORD).await, StatusCode::OK);
    assert_eq!(status(p.get("/api/status")).await, StatusCode::OK);
    assert_eq!(status(p.post("/api/logout", json!({}))).await, StatusCode::OK);
    assert_eq!(status(p.get("/api/status")).await, StatusCode::UNAUTHORIZED);
}

#[tokio::test(flavor = "multi_thread")]
async fn guessing_passwords_gets_locked_out() {
    let mut p = Panel::start().await;
    for _ in 0..5 {
        assert_eq!(p.login("guess").await, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(p.login(PASSWORD).await, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test(flavor = "multi_thread")]
async fn writes_from_other_sites_are_refused() {
    let mut p = Panel::start().await;
    p.login(PASSWORD).await;
    let forged = p.client.post(format!("{}/api/reload", p.url)).header("cookie", &p.cookie);
    assert_eq!(status(forged).await, StatusCode::FORBIDDEN);
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_can_be_changed() {
    let mut p = Panel::start().await;
    p.login(PASSWORD).await;
    let save = |v: &str| p.post("/api/config", json!({ "plugin": "shop", "key": "price", "value": v }));
    assert_eq!(status(save("8")).await, StatusCode::OK);
    let bad = save("cheap").send().await.unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    assert!(bad.text().await.unwrap().contains("not a number"));

    let list = |body: Value| p.post("/api/list", body);
    let add = json!({ "plugin": "shop", "key": "tags", "op": "add", "item": { "name": "new" } });
    assert_eq!(status(list(add)).await, StatusCode::OK);
    let stale = json!({ "plugin": "shop", "key": "tags", "op": "delete", "index": 0, "was": { "name": "old" } });
    assert_eq!(status(list(stale)).await, StatusCode::BAD_REQUEST);

    let config: Value = p.get("/api/config").send().await.unwrap().json().await.unwrap();
    let fields = &config["plugins"]["shop"]["fields"];
    assert_eq!(fields[0]["default_value"], "8");
    assert_eq!(fields[1]["list_items"], json!([{ "name": "new" }]));
}

#[tokio::test(flavor = "multi_thread")]
async fn plugin_routes_reject_paths() {
    let mut p = Panel::start().await;
    p.login(PASSWORD).await;
    std::fs::write(p.bot.dir.join("secret.lua"), "").unwrap();
    assert_eq!(status(p.get("/api/plugins/shop/source")).await, StatusCode::OK);
    assert_eq!(status(p.get("/api/plugins/..%2Fsecret/source")).await, StatusCode::BAD_REQUEST);
    assert_eq!(status(p.post("/api/plugins/..%2Fsecret/remove", json!({}))).await, StatusCode::BAD_REQUEST);
    assert!(p.bot.dir.join("secret.lua").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn logs_stream_backlog_then_live_lines() {
    let mut p = Panel::start().await;
    p.login(PASSWORD).await;
    p.hub.push(LogLevel::Info, "before".into());
    let mut r = p.get("/api/logs").send().await.unwrap();
    let mut seen = String::new();
    let mut read_until = async |r: &mut reqwest::Response, want: &str| {
        while !seen.contains(want) {
            let chunk = tokio::time::timeout(Duration::from_secs(5), r.chunk()).await.expect(want);
            seen.push_str(&String::from_utf8_lossy(&chunk.unwrap().unwrap()));
        }
    };
    read_until(&mut r, "before").await;
    p.hub.push(LogLevel::Warn, "after".into());
    read_until(&mut r, "after").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn panel_starts_stops_and_saves_its_settings() {
    let bot = bot(&[]);
    let file = bot.dir.join("web.json");
    let web = Web::new(file.clone(), bot.admin.clone(), LogHub::default());
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();

    // Off unless asked for, and never without a password
    assert_eq!(web.status(), WebStatus::Off);
    let config = WebConfig { enabled: true, port, ..Default::default() };
    web.apply(config.clone(), None).await;
    assert!(matches!(web.status(), WebStatus::Failed(_)));
    web.apply(config.clone(), Some("short".into())).await;
    assert!(matches!(web.status(), WebStatus::Failed(_)));

    web.apply(config, Some(PASSWORD.into())).await;
    let WebStatus::Running(url) = web.status() else { panic!("{:?}", web.status()) };
    assert_eq!(reqwest::get(&url).await.unwrap().status(), StatusCode::OK);
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(!saved.contains(PASSWORD) && saved.contains("$argon2id$"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }

    // Applying again reuses the port straight away
    web.apply(web.config(), None).await;
    assert!(matches!(web.status(), WebStatus::Running(_)));
    web.stop().await;
    assert!(reqwest::get(&url).await.is_err());
    assert_eq!(Web::new(file, bot.admin.clone(), LogHub::default()).config(), web.config());
}
