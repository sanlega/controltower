//! Integration tests: run the real binary against a temporary database and drive the HTTP API.
//! No AMT hardware is involved; hardware validation is documented in docs/troubleshooting.md.

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use reqwest::StatusCode;
use serde_json::{Value, json};

const ADMIN_PW: &str = "integration-pw-123";
const AMT_PW: &str = "amt-secret-Zq81";

struct Server {
    child: Child,
    base: String,
    _dir: TempDir,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_dir() -> TempDir {
    let p = std::env::temp_dir().join(format!("amt-it-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(p.join("static")).unwrap();
    std::fs::write(
        p.join("static/index.html"),
        "<!doctype html><title>t</title>",
    )
    .unwrap();
    TempDir(p)
}

fn base_cmd(dir: &TempDir, port: u16) -> Command {
    let d = dir.0.to_string_lossy().replace('\\', "/");
    let mut c = Command::new(env!("CARGO_BIN_EXE_amt-control"));
    c.env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env(
            "SYSTEMROOT",
            std::env::var("SYSTEMROOT").unwrap_or_default(),
        )
        .env("APP_BIND", format!("127.0.0.1:{port}"))
        .env("APP_BASE_URL", format!("http://127.0.0.1:{port}"))
        .env("DATABASE_URL", format!("sqlite://{d}/amt.db"))
        .env("STATIC_DIR", format!("{d}/static"))
        .env("MEDIA_STORAGE_PATH", format!("{d}/images"))
        .env("ADMIN_USERNAME", "admin")
        .env("ADMIN_PASSWORD", ADMIN_PW)
        // 32 zero bytes, test only.
        .env(
            "ENCRYPTION_KEY",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        )
        .env("AMT_ALLOWED_CIDRS", "10.250.0.0/24")
        .env("AMT_POLL_INTERVAL_SECONDS", "3600")
        .env("RUST_LOG", "warn")
        .env("PXE_LISTEN", "false")
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    c
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

async fn start() -> Server {
    start_with(&[]).await
}

async fn start_with(env: &[(&str, String)]) -> Server {
    let dir = temp_dir();
    let port = free_port();
    let mut cmd = base_cmd(&dir, port);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let child = cmd.spawn().unwrap();
    let base = format!("http://127.0.0.1:{port}");
    let s = Server {
        child,
        base,
        _dir: dir,
    };
    for _ in 0..100 {
        if reqwest::get(format!("{}/healthz", s.base)).await.is_ok() {
            return s;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("server did not start");
}

struct Client {
    http: reqwest::Client,
    base: String,
    cookie: String,
    csrf: String,
}

impl Client {
    async fn login(base: &str) -> Client {
        Self::login_as(base, "admin", ADMIN_PW).await
    }

    async fn login_as(base: &str, user: &str, pw: &str) -> Client {
        let http = reqwest::Client::new();
        let r = http
            .post(format!("{base}/api/v1/auth/login"))
            .header("origin", base)
            .header("content-type", "application/json")
            .body(json!({"username": user, "password": pw}).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let set_cookie = r.headers()["set-cookie"].to_str().unwrap().to_string();
        assert!(
            set_cookie.contains("HttpOnly"),
            "session cookie must be HttpOnly"
        );
        assert!(set_cookie.contains("SameSite=Strict"));
        let cookie = set_cookie.split(';').next().unwrap().to_string();
        let body: Value = serde_json::from_str(&r.text().await.unwrap()).unwrap();
        let csrf = body["csrf_token"].as_str().unwrap().to_string();
        Client {
            http,
            base: base.to_string(),
            cookie,
            csrf,
        }
    }

    async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
        csrf: bool,
    ) -> (StatusCode, Value) {
        let mut rq = self
            .http
            .request(method, format!("{}/api/v1{path}", self.base))
            .header("cookie", &self.cookie)
            .header("origin", &self.base);
        if csrf {
            rq = rq.header("x-csrf-token", &self.csrf);
        }
        if let Some(b) = body {
            rq = rq
                .header("content-type", "application/json")
                .body(b.to_string());
        }
        let r = rq.send().await.unwrap();
        let st = r.status();
        let text = r.text().await.unwrap();
        (
            st,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }
}

#[tokio::test]
async fn auth_csrf_devices_and_policy() {
    let s = start().await;
    let http = reqwest::Client::new();

    // SPA deep links serve index.html with 200, not 404.
    let r = http
        .get(format!("{}/devices/some-id", s.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    // Anonymous access is rejected everywhere, including WebSockets.
    for p in [
        "/api/v1/devices",
        "/api/v1/overview",
        "/api/v1/audit",
        "/api/v1/ws/events",
    ] {
        let r = http.get(format!("{}{p}", s.base)).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "{p}");
    }

    // Wrong password.
    let r = http
        .post(format!("{}/api/v1/auth/login", s.base))
        .header("content-type", "application/json")
        .body(json!({"username": "admin", "password": "nope-nope-nope"}).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

    let c = Client::login(&s.base).await;

    // Mutations need the CSRF header.
    let dev =
        json!({"name": "pc-1", "host": "192.168.77.5", "username": "admin", "password": AMT_PW});
    let (st, _) = c
        .send(reqwest::Method::POST, "/devices", Some(dev.clone()), false)
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Destination outside AMT_ALLOWED_CIDRS is refused (also re-checked at connect time).
    let (st, err) = c
        .send(reqwest::Method::POST, "/devices", Some(dev), true)
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{err}");
    assert!(
        err.to_string().contains("fuera de las redes permitidas"),
        "{err}"
    );

    let dev =
        json!({"name": "pc-1", "host": "10.250.0.9", "username": "admin", "password": AMT_PW});
    let (st, created) = c
        .send(reqwest::Method::POST, "/devices", Some(dev), true)
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let id = created["id"].as_str().unwrap().to_string();

    // The AMT password is never returned.
    let (st, list) = c.send(reqwest::Method::GET, "/devices", None, false).await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        !list.to_string().contains(AMT_PW),
        "password leaked in device list"
    );

    // Destructive power actions need explicit confirmation.
    let (st, _) = c
        .send(
            reqwest::Method::POST,
            &format!("/devices/{id}/power"),
            Some(json!({"action": "off"})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // KVM WebSocket requires a valid single-use token.
    let r = http
        .get(format!("{}/api/v1/ws/kvm/nope?token=bad", s.base))
        .header("cookie", &c.cookie)
        .send()
        .await
        .unwrap();
    assert!(r.status().is_client_error());

    // Audit trail records the device creation, without secrets.
    let (st, audit) = c.send(reqwest::Method::GET, "/audit", None, false).await;
    assert_eq!(st, StatusCode::OK);
    let a = audit.to_string();
    assert!(a.contains("device.create"), "{a}");
    assert!(!a.contains(AMT_PW) && !a.contains(ADMIN_PW));

    // Logout invalidates the session.
    let (st, _) = c
        .send(reqwest::Method::POST, "/auth/logout", Some(json!({})), true)
        .await;
    assert!(st.is_success());
    let (st, _) = c.send(reqwest::Method::GET, "/devices", None, false).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn chunked_image_upload_resumes_and_checks_hash() {
    use sha2::{Digest, Sha256};
    let s = start().await;
    let c = Client::login(&s.base).await;
    let iso: Vec<u8> = (0..3 * 2048).map(|i| (i % 251) as u8).collect();
    let sha = hex::encode(Sha256::digest(&iso));
    let put = |id: &str, off: usize, len: usize| {
        c.http
            .put(format!(
                "{}/api/v1/images/uploads/{id}?offset={off}",
                c.base
            ))
            .header("cookie", &c.cookie)
            .header("origin", &c.base)
            .header("x-csrf-token", &c.csrf)
            .body(iso[off..off + len].to_vec())
            .send()
    };

    // Bad declared hash is rejected only at complete, and the upload is discarded.
    let (st, b) = c
        .send(
            reqwest::Method::POST,
            "/images/uploads",
            Some(json!({"filename": "bad.iso", "size": iso.len(), "sha256": "0".repeat(64)})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{b}");
    let bad = b["upload_id"].as_str().unwrap().to_string();
    assert!(put(&bad, 0, iso.len()).await.unwrap().status().is_success());
    let (st, b) = c
        .send(
            reqwest::Method::POST,
            &format!("/images/uploads/{bad}/complete"),
            Some(json!({})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert_eq!(b["error"]["code"], "hash_mismatch");

    // Good upload in chunks, with a wrong offset and a resume in between.
    let (st, b) = c
        .send(
            reqwest::Method::POST,
            "/images/uploads",
            Some(json!({"filename": "good.iso", "size": iso.len(), "sha256": sha})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{b}");
    assert_eq!(b["chunk_size"], 50 * 1024 * 1024);
    let id = b["upload_id"].as_str().unwrap().to_string();
    assert!(put(&id, 0, 2048).await.unwrap().status().is_success());
    assert_eq!(
        put(&id, 4096, 2048).await.unwrap().status(),
        StatusCode::CONFLICT
    );
    let (st, b) = c
        .send(
            reqwest::Method::GET,
            &format!("/images/uploads/{id}"),
            None,
            false,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(b["offset"], 2048);
    let (st, _) = c
        .send(
            reqwest::Method::POST,
            &format!("/images/uploads/{id}/complete"),
            Some(json!({})),
            true,
        )
        .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "incomplete upload must not finish"
    );
    assert!(put(&id, 2048, 4096).await.unwrap().status().is_success());
    let (st, b) = c
        .send(
            reqwest::Method::POST,
            &format!("/images/uploads/{id}/complete"),
            Some(json!({})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{b}");
    assert_eq!(b["sha256"], sha);
    let (_, list) = c.send(reqwest::Method::GET, "/images", None, false).await;
    assert_eq!(list["images"][0]["filename"], "good.iso");
    assert_eq!(list["images"][0]["size"], iso.len());

    // Path traversal through the id is impossible.
    let (st, _) = c
        .send(
            reqwest::Method::GET,
            "/images/uploads/..%2F..%2Fetc",
            None,
            false,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn image_download_rejects_unsafe_targets() {
    let s = start().await;
    let c = Client::login(&s.base).await;
    let cases = [
        ("http://127.0.0.1:1/x.iso", StatusCode::FORBIDDEN),
        (
            "http://169.254.169.254/latest/meta-data/x.iso",
            StatusCode::FORBIDDEN,
        ),
        ("http://localhost:1/x.iso", StatusCode::FORBIDDEN),
        ("file:///etc/passwd.iso", StatusCode::BAD_REQUEST),
        ("http://example.invalid/readme.txt", StatusCode::BAD_REQUEST),
        ("not a url", StatusCode::BAD_REQUEST),
    ];
    for (url, want) in cases {
        let (st, b) = c
            .send(
                reqwest::Method::POST,
                "/images/downloads",
                Some(json!({ "url": url })),
                true,
            )
            .await;
        assert_eq!(st, want, "{url}: {b}");
    }
    let (st, b) = c
        .send(reqwest::Method::GET, "/images/downloads", None, false)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(b["downloads"], json!([]));
}

#[tokio::test]
async fn wake_on_lan_uses_device_mac_and_allowed_network() {
    let s = start().await;
    let c = Client::login(&s.base).await;
    let dev = |mac: &str| json!({"name": "pc-wol", "host": "10.250.0.20", "username": "admin", "password": AMT_PW, "wol_mac": mac});
    let (st, _) = c
        .send(
            reqwest::Method::POST,
            "/devices",
            Some(dev("not-a-mac")),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, d) = c
        .send(reqwest::Method::POST, "/devices", Some(dev("")), true)
        .await;
    assert_eq!(st, StatusCode::CREATED, "{d}");
    let id = d["id"].as_str().unwrap().to_string();
    // No MAC set and no inventory yet: clear error.
    let (st, b) = c
        .send(
            reqwest::Method::POST,
            &format!("/devices/{id}/wol"),
            Some(json!({})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{b}");
    let (st, d) = c
        .send(
            reqwest::Method::PATCH,
            &format!("/devices/{id}"),
            Some(json!({"wol_mac": "02-00-00-AA-BB-CC"})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{d}");
    assert_eq!(d["settings"]["wol_mac"], "02:00:00:aa:bb:cc");
    let (st, b) = c
        .send(
            reqwest::Method::POST,
            &format!("/devices/{id}/wol"),
            Some(json!({})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{b}");
    assert_eq!(b["mac"], "02:00:00:aa:bb:cc");
    assert!(b["sent_to"].to_string().contains("10.250.0.255:9"), "{b}");
}

#[tokio::test]
async fn status_history_shape_and_validation() {
    let s = start().await;
    let c = Client::login(&s.base).await;
    let (_, d) = c
        .send(
            reqwest::Method::POST,
            "/devices",
            Some(json!({"name": "pc-h", "host": "10.250.0.30", "username": "admin", "password": AMT_PW})),
            true,
        )
        .await;
    let id = d["id"].as_str().unwrap().to_string();
    let (st, h) = c
        .send(
            reqwest::Method::GET,
            &format!("/devices/{id}/history?hours=24"),
            None,
            false,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{h}");
    assert!(h["buckets"].is_array() && h["changes"].is_array());
    assert_eq!(h["bucket_secs"], 720);
    let (st, _) = c
        .send(
            reqwest::Method::GET,
            &format!("/devices/{id}/history?hours=0"),
            None,
            false,
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _) = c
        .send(reqwest::Method::GET, "/devices/nope/history", None, false)
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn notification_webhook_test_and_secret_handling() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let s = start().await;
    let c = Client::login(&s.base).await;
    // Minimal HTTP receiver: capture one request, answer 200.
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hook = format!("http://{}/hook", l.local_addr().unwrap());
    let got = tokio::spawn(async move {
        let (mut sock, _) = l.accept().await.unwrap();
        let mut buf = vec![0u8; 8192];
        let mut req = Vec::new();
        loop {
            let n = sock.read(&mut buf).await.unwrap();
            req.extend_from_slice(&buf[..n]);
            let txt = String::from_utf8_lossy(&req);
            if let Some(h) = txt.find("\r\n\r\n") {
                let len = txt[..h]
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if req.len() >= h + 4 + len {
                    break;
                }
            }
        }
        sock.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n")
            .await
            .unwrap();
        String::from_utf8_lossy(&req).to_string()
    });

    let (st, _) = c
        .send(
            reqwest::Method::POST,
            "/notifications/channels",
            Some(json!({"kind": "sms", "name": "x", "target": hook})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _) = c
        .send(
            reqwest::Method::POST,
            "/notifications/channels",
            Some(json!({"kind": "telegram", "name": "tg", "target": "123"})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "telegram needs a bot token");

    let (st, ch) = c
        .send(
            reqwest::Method::POST,
            "/notifications/channels",
            Some(json!({"kind": "webhook", "name": "hook", "target": hook, "secret": "s3cr3t-token", "events": ["device_down"]})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{ch}");
    assert_eq!(ch["has_secret"], true);
    let id = ch["id"].as_str().unwrap().to_string();
    let (st, b) = c
        .send(
            reqwest::Method::POST,
            &format!("/notifications/channels/{id}/test"),
            Some(json!({})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{b}");
    let req = got.await.unwrap();
    assert!(req.starts_with("POST /hook "), "{req}");
    assert!(
        req.to_ascii_lowercase()
            .contains("authorization: bearer s3cr3t-token")
    );
    assert!(req.contains("Notificación de prueba"));

    let (_, list) = c
        .send(reqwest::Method::GET, "/notifications/channels", None, false)
        .await;
    assert!(
        !list.to_string().contains("s3cr3t-token"),
        "secret must never be returned"
    );
    let (_, audit) = c.send(reqwest::Method::GET, "/audit", None, false).await;
    assert!(!audit.to_string().contains("s3cr3t-token"));
}

#[tokio::test]
async fn invalid_config_fails_with_clear_error() {
    let dir = temp_dir();
    let out = base_cmd(&dir, free_port())
        .env_remove("ENCRYPTION_KEY")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("ENCRYPTION_KEY"));
}

#[tokio::test]
async fn scheduled_tasks_validate_and_run_now() {
    let s = start().await;
    let c = Client::login(&s.base).await;
    let (_, d) = c
        .send(
            reqwest::Method::POST,
            "/devices",
            Some(json!({"name": "pc-t", "host": "10.250.0.40", "username": "admin", "password": AMT_PW, "wol_mac": "02:00:00:00:00:01"})),
            true,
        )
        .await;
    let dev = d["id"].as_str().unwrap().to_string();
    let task = |action: &str, confirm: bool| json!({"name": "Encender oficina", "action": action, "device_ids": [dev], "time": "08:00", "days": [1,2,3,4,5], "tz": "Europe/Madrid", "confirm": confirm});
    let post = |body: Value| c.send(reqwest::Method::POST, "/tasks", Some(body), true);
    // Destructive actions need explicit confirmation; bad input is rejected.
    assert_eq!(
        post(task("power.off", false)).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        post(task("format.disk", true)).await.0,
        StatusCode::BAD_REQUEST
    );
    let mut bad = task("wol", false);
    bad["tz"] = json!("Mars/Base");
    assert_eq!(post(bad).await.0, StatusCode::BAD_REQUEST);
    let mut bad = task("wol", false);
    bad["days"] = json!([]);
    assert_eq!(post(bad).await.0, StatusCode::BAD_REQUEST);

    let (st, t) = post(task("wol", false)).await;
    assert_eq!(st, StatusCode::CREATED, "{t}");
    let id = t["id"].as_str().unwrap().to_string();
    assert!(t["next_run"].as_str().is_some(), "{t}");
    let (st, r) = c
        .send(
            reqwest::Method::POST,
            &format!("/tasks/{id}/run"),
            Some(json!({})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{r}");
    let op = r["operation_id"].as_str().unwrap().to_string();
    // The bulk operation completes and the task reports it.
    let mut done = false;
    for _ in 0..50 {
        let (_, b) = c
            .send(
                reqwest::Method::GET,
                &format!("/bulk/operations/{op}"),
                None,
                false,
            )
            .await;
        if b["status"] == "completed" {
            assert_eq!(b["succeeded"], 1, "{b}");
            done = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(done);
    let (_, l) = c.send(reqwest::Method::GET, "/tasks", None, false).await;
    assert_eq!(l[0]["last_operation_id"], op.as_str(), "{l}");
    assert_eq!(l[0]["last_result"]["succeeded"], 1, "{l}");

    // Disable: no next run.
    let mut upd = task("wol", false);
    upd["enabled"] = json!(false);
    let (st, t) = c
        .send(
            reqwest::Method::PATCH,
            &format!("/tasks/{id}"),
            Some(upd),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{t}");
    assert!(t["next_run"].is_null());
    let (st, _) = c
        .send(reqwest::Method::DELETE, &format!("/tasks/{id}"), None, true)
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn discovery_scan_stays_inside_allowed_networks() {
    let s = start().await;
    let c = Client::login(&s.base).await;
    let scan = |cidr: &'static str| {
        c.send(
            reqwest::Method::POST,
            "/discovery/scan",
            Some(json!({ "cidr": cidr })),
            true,
        )
    };
    let (st, _) = scan("192.168.50.0/24").await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "outside AMT_ALLOWED_CIDRS");
    let (st, _) = scan("10.250.0.0/16").await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "wider than the allowed network"
    );
    let (st, r) = scan("10.250.0.0/30").await;
    assert_eq!(st, StatusCode::OK, "{r}");
    assert_eq!(r["scanned"], 2);
    assert!(r["found"].as_array().unwrap().is_empty());
    let (st, _) = c
        .send(
            reqwest::Method::POST,
            "/discovery/scan",
            Some(json!({})),
            false,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "CSRF required");
}

#[tokio::test]
async fn roles_limit_what_each_user_can_do() {
    use reqwest::Method as M;
    let s = start().await;
    let admin = Client::login(&s.base).await;
    let (st, me) = admin.send(M::GET, "/auth/me", None, false).await;
    assert_eq!((st, me["role"].as_str()), (StatusCode::OK, Some("admin")));
    let admin_id = admin.send(M::GET, "/users", None, false).await.1[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    for (u, r) in [("ope", "operator"), ("lec", "viewer")] {
        let (st, b) = admin
            .send(
                M::POST,
                "/users",
                Some(json!({"username": u, "password": "password-123", "role": r})),
                true,
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{b}");
    }
    let (st, _) = admin
        .send(
            M::POST,
            "/users",
            Some(json!({"username": "x", "password": "short", "role": "viewer"})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "short password");
    let (_, d) = admin
        .send(M::POST, "/devices", Some(json!({"name": "pc-r", "host": "10.250.0.40", "username": "admin", "password": AMT_PW})), true)
        .await;
    let id = d["id"].as_str().unwrap().to_string();

    let ope = Client::login_as(&s.base, "ope", "password-123").await;
    assert_eq!(
        ope.send(M::GET, "/devices", None, false).await.0,
        StatusCode::OK
    );
    assert_eq!(
        ope.send(M::GET, "/users", None, false).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        ope.send(M::DELETE, &format!("/devices/{id}"), None, true)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        ope.send(M::POST, "/discovery/scan", Some(json!({})), true)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    // Allowed by role (fails later because the AMT host does not exist, not with 403).
    let (st, _) = ope
        .send(
            M::POST,
            &format!("/devices/{id}/power"),
            Some(json!({"action": "on", "confirm": true})),
            true,
        )
        .await;
    assert_ne!(st, StatusCode::FORBIDDEN);

    let lec = Client::login_as(&s.base, "lec", "password-123").await;
    assert_eq!(
        lec.send(M::GET, &format!("/devices/{id}"), None, false)
            .await
            .0,
        StatusCode::OK
    );
    let (st, _) = lec
        .send(
            M::POST,
            &format!("/devices/{id}/power"),
            Some(json!({"action": "on", "confirm": true})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        lec.send(M::GET, "/audit", None, false).await.0,
        StatusCode::FORBIDDEN
    );
    // Account endpoints under /auth work for every role (regression: nested-router paths).
    let (st, _) = lec.send(M::POST, "/auth/2fa/setup", None, true).await;
    assert_eq!(st, StatusCode::OK);

    // The last admin cannot be demoted or deleted; nobody deletes themselves.
    let (st, _) = admin
        .send(
            M::PATCH,
            &format!("/users/{admin_id}"),
            Some(json!({"role": "viewer"})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        admin
            .send(M::DELETE, &format!("/users/{admin_id}"), None, true)
            .await
            .0,
        StatusCode::CONFLICT
    );

    // Changing a role signs that user out.
    let users = admin.send(M::GET, "/users", None, false).await.1;
    let lec_id = users
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "lec")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, _) = admin
        .send(
            M::PATCH,
            &format!("/users/{lec_id}"),
            Some(json!({"role": "operator"})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        lec.send(M::GET, "/devices", None, false).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        admin
            .send(M::DELETE, &format!("/users/{lec_id}"), None, true)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn two_factor_setup_login_and_disable() {
    use amt_control::auth::totp;
    use reqwest::Method as M;
    let s = start().await;
    let c = Client::login(&s.base).await;
    let (st, setup) = c.send(M::POST, "/auth/2fa/setup", None, true).await;
    assert_eq!(st, StatusCode::OK, "{setup}");
    let key = totp::base32_decode(setup["secret"].as_str().unwrap()).unwrap();
    assert!(
        setup["otpauth_uri"]
            .as_str()
            .unwrap()
            .starts_with("otpauth://totp/")
    );
    let code = |step: u64| format!("{:06}", totp::code_at(&key, step));
    let now = totp::now_step();
    let (st, _) = c
        .send(
            M::POST,
            "/auth/2fa/enable",
            Some(json!({"code": "000000"})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "wrong code keeps 2FA off");
    let (st, _) = c
        .send(
            M::POST,
            "/auth/2fa/enable",
            Some(json!({"code": code(now)})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    assert_eq!(
        c.send(M::GET, "/auth/me", None, false).await.1["totp_enabled"],
        true
    );

    let login = |body: Value| {
        let base = s.base.clone();
        async move {
            let r = reqwest::Client::new()
                .post(format!("{base}/api/v1/auth/login"))
                .header("content-type", "application/json")
                .body(body.to_string())
                .send()
                .await
                .unwrap();
            let st = r.status();
            (
                st,
                serde_json::from_str::<Value>(&r.text().await.unwrap()).unwrap(),
            )
        }
    };
    let (st, b) = login(json!({"username": "admin", "password": ADMIN_PW})).await;
    assert_eq!(
        (st, b["error"]["code"].as_str()),
        (StatusCode::UNAUTHORIZED, Some("totp_required"))
    );
    let (st, b) =
        login(json!({"username": "admin", "password": ADMIN_PW, "code": code(now)})).await;
    assert_eq!(
        (st, b["error"]["code"].as_str()),
        (StatusCode::UNAUTHORIZED, Some("invalid_totp")),
        "replayed code"
    );
    let (st, _) =
        login(json!({"username": "admin", "password": ADMIN_PW, "code": code(now + 1)})).await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = c
        .send(
            M::POST,
            "/auth/2fa/disable",
            Some(json!({"password": "wrong-password", "code": code(now + 1)})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    // Admin reset (lost phone) also turns it off.
    let id = c.send(M::GET, "/users", None, false).await.1[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, _) = c
        .send(
            M::PATCH,
            &format!("/users/{id}"),
            Some(json!({"reset_2fa": true})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = login(json!({"username": "admin", "password": ADMIN_PW})).await;
    assert_eq!(st, StatusCode::OK);
}

#[tokio::test]
async fn tailscale_login_is_off_without_socket() {
    let s = start().await;
    let r: Value = reqwest::get(format!("{}/api/v1/auth/methods", s.base))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r["tailscale"], false);
    let st = reqwest::Client::new()
        .post(format!("{}/api/v1/auth/tailscale", s.base))
        .header("content-type", "application/json")
        .body("{}")
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(st, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn api_tokens_act_with_capped_role() {
    use reqwest::Method as M;
    let s = start().await;
    let c = Client::login(&s.base).await;
    let (st, t) = c
        .send(
            M::POST,
            "/tokens",
            Some(json!({"name": "Home Assistant", "role": "operator"})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{t}");
    let token = t["token"].as_str().unwrap().to_string();
    assert!(token.starts_with("amtc_"));
    let list = c.send(M::GET, "/tokens", None, false).await.1;
    assert!(
        list[0].get("token").is_none() && list[0].get("token_hash").is_none(),
        "never listed again"
    );

    let call = |m: M, path: &str, body: Option<Value>| {
        let rq = reqwest::Client::new()
            .request(m, format!("{}/api/v1{path}", s.base))
            .bearer_auth(&token);
        let rq = match body {
            Some(b) => rq
                .header("content-type", "application/json")
                .body(b.to_string()),
            None => rq,
        };
        async move { rq.send().await.unwrap().status() }
    };
    assert_eq!(call(M::GET, "/devices", None).await, StatusCode::OK);
    assert_eq!(
        call(
            M::POST,
            "/devices",
            Some(
                json!({"name": "x", "host": "10.250.0.9", "username": "admin", "password": AMT_PW})
            )
        )
        .await,
        StatusCode::FORBIDDEN,
        "operator token cannot add devices"
    );
    assert_eq!(call(M::GET, "/auth/me", None).await, StatusCode::FORBIDDEN);
    assert_eq!(
        call(
            M::POST,
            "/tokens",
            Some(json!({"name": "n", "role": "admin"}))
        )
        .await,
        StatusCode::FORBIDDEN
    );
    let bad = reqwest::Client::new()
        .get(format!("{}/api/v1/devices", s.base))
        .bearer_auth("amtc_nope")
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(bad, StatusCode::UNAUTHORIZED);

    // A viewer cannot mint a stronger token.
    c.send(
        M::POST,
        "/users",
        Some(json!({"username": "lec2", "password": "password-123", "role": "viewer"})),
        true,
    )
    .await;
    let v = Client::login_as(&s.base, "lec2", "password-123").await;
    let (st, _) = v
        .send(
            M::POST,
            "/tokens",
            Some(json!({"name": "n", "role": "operator"})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = v
        .send(
            M::POST,
            "/tokens",
            Some(json!({"name": "n", "role": "viewer"})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let id = t["id"].as_str().unwrap();
    assert_eq!(
        c.send(M::DELETE, &format!("/tokens/{id}"), None, true)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(M::GET, "/devices", None).await,
        StatusCode::UNAUTHORIZED,
        "revoked"
    );
}

#[tokio::test]
async fn live_settings_and_own_sessions() {
    use reqwest::Method as M;
    let s = start().await;
    let admin = Client::login(&s.base).await;
    let (st, v) = admin.send(M::GET, "/settings", None, false).await;
    assert_eq!(st, StatusCode::OK);
    let env_poll = v["defaults"]["poll_interval_seconds"].as_u64().unwrap();
    // Change at runtime, read back, reject bad ranges and unknown (network policy) keys.
    let (st, v) = admin
        .send(
            M::PUT,
            "/settings",
            Some(json!({"poll_interval_seconds": 7, "kvm_max_sessions": 2})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["values"]["poll_interval_seconds"], 7);
    let (_, ov) = admin.send(M::GET, "/overview", None, false).await;
    assert_eq!(ov["kvm_max_sessions"], 2);
    for bad in [
        json!({"poll_interval_seconds": 1}),
        json!({"allowed_cidrs": ["0.0.0.0/0"]}),
    ] {
        let (st, _) = admin.send(M::PUT, "/settings", Some(bad), true).await;
        assert!(st.is_client_error(), "{st}");
    }
    let (_, v) = admin.send(M::PUT, "/settings", Some(json!({})), true).await;
    assert_eq!(
        v["values"]["poll_interval_seconds"].as_u64(),
        Some(env_poll)
    );
    let (st, _) = admin
        .send(
            M::POST,
            "/users",
            Some(json!({"username": "ope", "password": "password-123", "role": "operator"})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
    let ope = Client::login_as(&s.base, "ope", "password-123").await;
    assert_eq!(
        ope.send(M::GET, "/settings", None, false).await.0,
        StatusCode::OK
    );
    assert_eq!(
        ope.send(M::PUT, "/settings", Some(json!({})), true).await.0,
        StatusCode::FORBIDDEN
    );

    // Two browsers for the admin; the second signs the first out.
    let other = Client::login(&s.base).await;
    let (_, list) = other.send(M::GET, "/auth/sessions", None, false).await;
    let list = list.as_array().unwrap().clone();
    assert_eq!(list.len(), 2);
    assert_eq!(list.iter().filter(|x| x["current"] == true).count(), 1);
    assert_eq!(list[0]["method"], "password");
    // The operator cannot see or end the admin's sessions.
    assert_eq!(
        ope.send(M::GET, "/auth/sessions", None, false)
            .await
            .1
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let theirs = list[0]["id"].as_str().unwrap();
    assert_eq!(
        ope.send(M::DELETE, &format!("/auth/sessions/{theirs}"), None, true)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let (st, r) = other
        .send(M::POST, "/auth/sessions/revoke-others", None, true)
        .await;
    assert_eq!((st, r["revoked"].as_u64()), (StatusCode::OK, Some(1)));
    assert_eq!(
        admin.send(M::GET, "/auth/me", None, false).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        other.send(M::GET, "/auth/me", None, false).await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn pxe_assignment_serves_keyed_boot_script_once() {
    use reqwest::Method as M;
    use sha2::{Digest, Sha256};
    let pxe_port = free_port();
    let s = start_with(&[
        ("PXE_LISTEN", "true".into()),
        ("PXE_HTTP_BIND", format!("127.0.0.1:{pxe_port}")),
        ("AMT_ALLOWED_CIDRS", "10.250.0.0/24,127.0.0.0/8".into()),
    ])
    .await;
    let c = Client::login(&s.base).await;
    let pxe = format!("http://127.0.0.1:{pxe_port}");
    // Disabled by default: the boot server answers nothing.
    let r = reqwest::get(format!("{pxe}/pxe/boot.ipxe")).await.unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    let (st, v) = c
        .send(
            M::PUT,
            "/pxe/settings",
            Some(json!({"enabled": true, "server_ip": "127.0.0.1", "unknown_clients": "ignore", "efi_binary": "snponly.efi", "menu_timeout_seconds": 20})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["service"]["http_url"], pxe);
    assert_eq!(v["running"], true);
    let (st, _) = c
        .send(
            M::PUT,
            "/pxe/settings",
            Some(json!({"unknown_clients": "everyone"})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Upload a small (non-ISO) image: PXE falls back to sanboot of the whole file.
    let img: Vec<u8> = (0..4096).map(|i| (i % 253) as u8).collect();
    let (st, b) = c
        .send(
            M::POST,
            "/images/uploads",
            Some(json!({"filename": "tiny.iso", "size": img.len(), "sha256": hex::encode(Sha256::digest(&img))})),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{b}");
    let up = b["upload_id"].as_str().unwrap().to_string();
    let r = c
        .http
        .put(format!("{}/api/v1/images/uploads/{up}?offset=0", c.base))
        .header("cookie", &c.cookie)
        .header("origin", &c.base)
        .header("x-csrf-token", &c.csrf)
        .body(img.clone())
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success());
    let (st, b) = c
        .send(
            M::POST,
            &format!("/images/uploads/{up}/complete"),
            Some(json!({})),
            true,
        )
        .await;
    assert!(st.is_success(), "{b}");
    let (_, imgs) = c.send(M::GET, "/pxe/images", None, false).await;
    assert_eq!(imgs[0]["effective"]["kind"], "sanboot", "{imgs}");
    let image_id = imgs[0]["id"].as_str().unwrap().to_string();

    let (st, b) = c
        .send(
            M::POST,
            "/pxe/assignments",
            Some(
                json!({"image_id": image_id, "macs": ["10:E7:C6:00:00:01", "nope"], "once": true}),
            ),
            true,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{b}");
    assert_eq!(b["results"][0]["ok"], true);
    assert_eq!(b["results"][1]["ok"], false);

    // Unknown MAC: no image. Assigned MAC: chain to the keyed image script, only once.
    let text = |u: String| async move { reqwest::get(u).await.unwrap().text().await.unwrap() };
    assert!(
        text(format!("{pxe}/pxe/boot.ipxe?mac=aa-bb-cc-dd-ee-ff"))
            .await
            .contains("exit 1")
    );
    let first = text(format!("{pxe}/pxe/boot.ipxe?mac=10-e7-c6-00-00-01")).await;
    let url = first
        .lines()
        .find_map(|l| l.strip_prefix("chain "))
        .and_then(|l| l.split_whitespace().next())
        .unwrap_or_else(|| panic!("{first}"))
        .to_string();
    assert!(
        url.starts_with(&format!("{pxe}/pxe/i/{image_id}/")),
        "{url}"
    );
    let script = text(url.clone()).await;
    assert!(
        script.starts_with("#!ipxe") && script.contains("sanboot"),
        "{script}"
    );
    let again = text(format!("{pxe}/pxe/boot.ipxe?mac=10-e7-c6-00-00-01")).await;
    assert!(again.contains("exit 1"), "once: {again}");

    // The ISO is served with Range; a wrong key is a 404.
    let iso_url = url.replace("/boot.ipxe", "/image.iso");
    let r = reqwest::Client::new()
        .get(&iso_url)
        .header("range", "bytes=10-19")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(r.bytes().await.unwrap().as_ref(), &img[10..20]);
    let bad = format!("{pxe}/pxe/i/{image_id}/{}/image.iso", "0".repeat(32));
    assert_eq!(
        reqwest::get(bad).await.unwrap().status(),
        StatusCode::NOT_FOUND
    );

    let (_, log) = c.send(M::GET, "/pxe/log", None, false).await;
    assert!(log.as_array().is_some_and(|l| !l.is_empty()), "{log}");
    let (_, a) = c.send(M::GET, "/pxe/assignments", None, false).await;
    assert!(a[0]["consumed_at"].is_string(), "{a}");
    let (st, _) = c
        .send(
            M::DELETE,
            &format!("/pxe/assignments/{}", a[0]["id"].as_str().unwrap()),
            None,
            true,
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn mcp_tools_run_through_the_api_with_the_token_role() {
    let s = start().await;
    let c = Client::login(&s.base).await;
    let token = |role: &'static str| {
        let c = &c;
        async move {
            let t = c
                .send(
                    reqwest::Method::POST,
                    "/tokens",
                    Some(json!({"name": role, "role": role})),
                    true,
                )
                .await
                .1;
            t["token"].as_str().unwrap().to_string()
        }
    };
    let (op, viewer) = (token("operator").await, token("viewer").await);
    let rpc = |tok: Option<String>, body: Value| {
        let mut rq = reqwest::Client::new()
            .post(format!("{}/mcp", s.base))
            .header("content-type", "application/json")
            .body(body.to_string());
        if let Some(t) = tok {
            rq = rq.bearer_auth(t);
        }
        async move {
            let r = rq.send().await.unwrap();
            let st = r.status();
            (st, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let call = |name: &str, args: Value| json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": name, "arguments": args}});

    assert_eq!(
        rpc(None, json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        rpc(
            Some("amtc_wrong".into()),
            json!({"jsonrpc": "2.0", "id": 1, "method": "ping"})
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );

    let (st, init) = rpc(Some(op.clone()), json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}})).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    let (st, _) = rpc(
        Some(op.clone()),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED);

    let list = rpc(
        Some(op.clone()),
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
    )
    .await
    .1;
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(
        names.contains(&"list_devices")
            && names.contains(&"power")
            && names.contains(&"pxe_assign")
    );

    let r = rpc(Some(op.clone()), call("list_devices", json!({})))
        .await
        .1;
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert!(
        r["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with('[')
    );

    // Missing confirm is refused by the API itself; unknown device is an error result.
    let r = rpc(
        Some(op.clone()),
        call("power", json!({"device_id": "nope", "action": "off"})),
    )
    .await
    .1;
    assert_eq!(r["result"]["isError"], true, "{r}");
    // A viewer token cannot change power, through MCP either.
    let r = rpc(
        Some(viewer.clone()),
        call("power", json!({"device_id": "nope", "action": "on"})),
    )
    .await
    .1;
    assert_eq!(r["result"]["isError"], true);
    assert!(
        r["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("rol"),
        "{r}"
    );
    // Tokens can't manage the account through the generic tool.
    let r = rpc(
        Some(op.clone()),
        call("api", json!({"method": "GET", "path": "/tokens"})),
    )
    .await
    .1;
    assert_eq!(r["result"]["isError"], true);
    let r = rpc(
        Some(op),
        call("api", json!({"method": "GET", "path": "/overview"})),
    )
    .await
    .1;
    assert_eq!(r["result"]["isError"], false, "{r}");
}
