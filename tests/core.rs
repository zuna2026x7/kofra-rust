// End-to-end core flow against the real binary (mirrors the Go test suite).
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Server {
    child: Child,
    port: u16,
    dir: std::path::PathBuf,
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

impl Server {
    fn start(tag: &str) -> Server {
        let port = free_port();
        let dir =
            std::env::temp_dir().join(format!("kofra-rust-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_kofra-rust"))
            .env("KOFRA_HOST", "127.0.0.1")
            .env("KOFRA_PORT", port.to_string())
            .env("KOFRA_DATA_DIR", &dir)
            .env("KOFRA_SETUP_TOKEN", "test-setup-token")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let srv = Server { child, port, dir };
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if srv.raw("GET", "/healthz", &[], &[]).0 == 200 {
                break;
            }
            assert!(Instant::now() < deadline, "server did not start");
            std::thread::sleep(Duration::from_millis(50));
        }
        srv
    }
    fn raw(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> (u16, String, Vec<u8>) {
        let mut stream = match TcpStream::connect(("127.0.0.1", self.port)) {
            Ok(s) => s,
            Err(_) => return (0, String::new(), Vec::new()),
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nhost: 127.0.0.1:{}\r\nconnection: close\r\ncontent-length: {}\r\n",
            self.port,
            body.len()
        );
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        let _ = stream.write_all(req.as_bytes());
        let _ = stream.write_all(body);
        let mut out = Vec::new();
        let _ = stream.read_to_end(&mut out);
        let text = String::from_utf8_lossy(&out).into_owned();
        let status: u16 = text
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let (head, body) = match text.find("\r\n\r\n") {
            Some(i) => (text[..i].to_string(), out[i + 4..].to_vec()),
            None => (text, Vec::new()),
        };
        (status, head, body)
    }
    fn json(&self, method: &str, path: &str, cookie: &str, body: &str) -> (u16, String, String) {
        let origin = format!("http://127.0.0.1:{}", self.port);
        let mut headers = vec![
            ("content-type", "application/json"),
            ("origin", origin.as_str()),
        ];
        if !cookie.is_empty() {
            headers.push(("cookie", cookie));
        }
        let (s, h, b) = self.raw(method, path, &headers, body.as_bytes());
        (s, h, String::from_utf8_lossy(&b).into_owned())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn cookie_from(head: &str) -> String {
    for line in head.lines() {
        if line.to_lowercase().starts_with("set-cookie:") {
            return line
                .split(':')
                .nth(1)
                .unwrap()
                .trim()
                .split(';')
                .next()
                .unwrap()
                .to_string();
        }
    }
    String::new()
}

fn setup(srv: &Server) -> String {
    let (s, h, b) = srv.raw(
        "POST",
        "/api/v1/setup",
        &[
            ("content-type", "application/json"),
            ("x-setup-token", "test-setup-token"),
            ("origin", &format!("http://127.0.0.1:{}", srv.port)),
        ],
        br#"{"store":{"name":"Test Store"},"admin":{"email":"admin@test.local","password":"correct-horse-1","name":"Admin"}}"#,
    );
    assert_eq!(s, 201, "setup: {}", String::from_utf8_lossy(&b));
    cookie_from(&h)
}

#[test]
fn core_flow() {
    let srv = Server::start("core");
    let (s, _, b) = srv.raw("GET", "/api/v1/setup/status", &[], &[]);
    assert_eq!(s, 200);
    assert!(String::from_utf8_lossy(&b).contains("\"setupRequired\":true"));
    // Wrong setup token rejected.
    let (s, _, _) = srv.raw(
        "POST",
        "/api/v1/setup",
        &[
            ("content-type", "application/json"),
            ("x-setup-token", "wrong"),
        ],
        b"{}",
    );
    assert_eq!(s, 401);
    let cookie = setup(&srv);
    assert!(!cookie.is_empty());

    // Anonymous blocked while requireSignIn (default on).
    let (s, _, _) = srv.raw("GET", "/api/v1/apps?os=linux&arch=x64", &[], &[]);
    assert_eq!(s, 401);

    // Login wrong / right.
    let (s, _, _) = srv.json(
        "POST",
        "/api/v1/auth/login",
        "",
        r#"{"username":"admin@test.local","password":"wrong-password"}"#,
    );
    assert_eq!(s, 401);
    let (s, h, _) = srv.json(
        "POST",
        "/api/v1/auth/login",
        "",
        r#"{"username":"admin@test.local","password":"correct-horse-1"}"#,
    );
    assert_eq!(s, 200);
    let cookie = cookie_from(&h);

    // Create app + multipart release upload (streaming path).
    let (s, _, b) = srv.json(
        "POST",
        "/api/v1/apps",
        &cookie,
        r#"{"slug":"hello","name":"Hello","type":"generic","summary":"A test app"}"#,
    );
    assert_eq!(s, 201, "{b}");
    let boundary = "----kofratestboundary";
    let payload = "hello kofra payload bytes 0123456789";
    let mut mp = Vec::new();
    mp.extend(
        format!(
            "--{boundary}\r\ncontent-disposition: form-data; name=\"version\"\r\n\r\n1.0.0\r\n"
        )
        .bytes(),
    );
    mp.extend(format!("--{boundary}\r\ncontent-disposition: form-data; name=\"files\"; filename=\"hello-linux-x64.txt\"\r\ncontent-type: text/plain\r\n\r\n{payload}\r\n--{boundary}--\r\n").bytes());
    let origin = format!("http://127.0.0.1:{}", srv.port);
    let (s, _, b) = srv.raw(
        "POST",
        "/api/v1/apps/hello/releases",
        &[
            (
                "content-type",
                &format!("multipart/form-data; boundary={boundary}"),
            ),
            ("cookie", &cookie),
            ("origin", &origin),
        ],
        &mp,
    );
    assert_eq!(s, 201, "release: {}", String::from_utf8_lossy(&b));

    // Anonymous detail still blocked, then open the store.
    let (s, _, _) = srv.raw("GET", "/api/v1/apps/hello", &[], &[]);
    assert_eq!(s, 401);
    let (s, _, b) = srv.json(
        "PATCH",
        "/api/v1/store",
        &cookie,
        r#"{"policy":{"requireSignIn":false}}"#,
    );
    assert_eq!(s, 200, "{b}");

    // Anonymous list/detail/download/Range.
    let (s, _, b) = srv.raw("GET", "/api/v1/apps?os=linux&arch=x64", &[], &[]);
    assert_eq!(s, 200);
    let list = String::from_utf8_lossy(&b).into_owned();
    assert!(list.contains("\"slug\":\"hello\""), "{list}");
    let artifact_id = list
        .split("\"match\":{")
        .nth(1)
        .unwrap()
        .split("\"id\":\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_string();
    let (s, _, b) = srv.raw("GET", &format!("/download/{artifact_id}"), &[], &[]);
    assert_eq!(s, 200);
    assert_eq!(String::from_utf8_lossy(&b), payload);
    let (s, h, b) = srv.raw(
        "GET",
        &format!("/download/{artifact_id}"),
        &[("range", "bytes=6-10")],
        &[],
    );
    assert_eq!(s, 206);
    assert_eq!(String::from_utf8_lossy(&b), "kofra");
    assert!(
        h.to_lowercase().contains("content-range: bytes 6-10/"),
        "{h}"
    );

    // Cut feature 501 + benign empty read.
    let (s, _, _) = srv.raw("GET", "/api/v1/ai/assistant", &[], &[]);
    assert_eq!(s, 501);
    let (s, _, b) = srv.raw("GET", "/api/v1/approvals/summary", &[], &[]);
    assert_eq!(s, 200);
    assert!(String::from_utf8_lossy(&b).contains("\"waiting\":0"));

    // Re-enable requireSignIn.
    let (s, _, _) = srv.json(
        "PATCH",
        "/api/v1/store",
        &cookie,
        r#"{"policy":{"requireSignIn":true}}"#,
    );
    assert_eq!(s, 200);
    let (s, _, _) = srv.raw("GET", "/api/v1/apps?os=linux&arch=x64", &[], &[]);
    assert_eq!(s, 401);
}

#[test]
fn tokens_users_announcements_stats() {
    let srv = Server::start("tokens");
    let cookie = setup(&srv);

    // Publish token can create an app; read token cannot write.
    let (s, _, b) = srv.json(
        "POST",
        "/api/v1/tokens",
        &cookie,
        r#"{"name":"ci","scopes":["publish"]}"#,
    );
    assert_eq!(s, 201, "{b}");
    let pub_token = b
        .split("\"token\":\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_string();
    let (s, _, b) = srv.json(
        "POST",
        "/api/v1/tokens",
        &cookie,
        r#"{"name":"ro","scopes":["read"]}"#,
    );
    assert_eq!(s, 201, "{b}");
    let read_token = b
        .split("\"token\":\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_string();

    let (s, _, b) = srv.raw(
        "POST",
        "/api/v1/apps",
        &[
            ("content-type", "application/json"),
            ("authorization", &format!("Bearer {pub_token}")),
        ],
        br#"{"slug":"ci-app","name":"CI App","type":"generic","summary":"from token"}"#,
    );
    assert_eq!(s, 201, "{}", String::from_utf8_lossy(&b));
    let (s, _, _) = srv.raw(
        "POST",
        "/api/v1/apps",
        &[
            ("content-type", "application/json"),
            ("authorization", &format!("Bearer {read_token}")),
        ],
        br#"{"slug":"ro-app","name":"RO","type":"generic","summary":"nope"}"#,
    );
    assert_eq!(s, 403);
    // Invalid token rejected even on public routes.
    let (s, _, _) = srv.raw(
        "GET",
        "/healthz",
        &[("authorization", "Bearer kfr_bogus")],
        &[],
    );
    assert_eq!(s, 401);

    // Users: anonymous rejected, admin creates + lists.
    let (s, _, _) = srv.raw("GET", "/api/v1/users", &[], &[]);
    assert_eq!(s, 401);
    let (s, _, b) = srv.json(
        "POST",
        "/api/v1/users",
        &cookie,
        r#"{"email":"dev@test.local","name":"Dev","role":"publisher","password":"dev-password-1"}"#,
    );
    assert_eq!(s, 201, "{b}");
    let (s, _, b) = srv.json("GET", "/api/v1/users", &cookie, "");
    assert_eq!(s, 200);
    assert!(b.contains("dev@test.local"), "{b}");

    // Announcement visible to anonymous once store is open.
    let (s, _, b) = srv.json(
        "POST",
        "/api/v1/announcements",
        &cookie,
        r#"{"title":"Hello","body":"Welcome","audience":"everyone"}"#,
    );
    assert_eq!(s, 201, "{b}");
    srv.json(
        "PATCH",
        "/api/v1/store",
        &cookie,
        r#"{"policy":{"requireSignIn":false}}"#,
    );
    let (s, _, b) = srv.raw("GET", "/api/v1/announcements/current", &[], &[]);
    assert_eq!(s, 200);
    assert!(String::from_utf8_lossy(&b).contains("Hello"));

    // Stats + CSV header (admin).
    let (s, _, b) = srv.json("GET", "/api/v1/stats", &cookie, "");
    assert_eq!(s, 200, "{b}");
    assert!(b.contains("\"totals\""), "{b}");
    let (s, _, b) = srv.raw("GET", "/api/v1/stats.csv", &[("cookie", &cookie)], &[]);
    assert_eq!(s, 200);
    assert!(String::from_utf8_lossy(&b).starts_with("day,app,downloads"));
}

#[test]
fn leaderboard_toggle() {
    let srv = Server::start("leaderboard");
    let cookie = setup(&srv);

    // Default: leaderboard on, visible in the public store payload.
    let (s, _, b) = srv.json("GET", "/api/v1/store", &cookie, "");
    assert_eq!(s, 200, "{b}");
    assert!(b.contains("\"leaderboard\":true"), "{b}");

    // Anonymous cannot change it.
    let (s, _, _) = srv.json("PATCH", "/api/v1/store", "", r#"{"leaderboard":false}"#);
    assert!(s == 401 || s == 403, "anon patch: {s}");

    // Admin turns it off; public payload and admin settings reflect it.
    let (s, _, b) = srv.json(
        "PATCH",
        "/api/v1/store",
        &cookie,
        r#"{"leaderboard":false}"#,
    );
    assert_eq!(s, 200, "{b}");
    assert!(b.contains("\"leaderboard\":false"), "{b}");
    let (s, _, b) = srv.json("GET", "/api/v1/store/settings", &cookie, "");
    assert_eq!(s, 200, "{b}");
    assert!(b.contains("\"leaderboard\":false"), "{b}");

    // And back on.
    let (s, _, b) = srv.json("PATCH", "/api/v1/store", &cookie, r#"{"leaderboard":true}"#);
    assert_eq!(s, 200, "{b}");
    assert!(b.contains("\"leaderboard\":true"), "{b}");
}

#[test]
fn custom_categories() {
    let srv = Server::start("categories");
    let cookie = setup(&srv);

    // Default: no custom categories.
    let (s, _, b) = srv.json("GET", "/api/v1/store", &cookie, "");
    assert_eq!(s, 200, "{b}");
    assert!(b.contains("\"categories\":[]"), "{b}");

    // Anonymous cannot change them.
    let (s, _, _) = srv.json("PATCH", "/api/v1/store", "", r#"{"categories":["Tools"]}"#);
    assert!(s == 401 || s == 403, "anon patch: {s}");

    // Admin defines categories; duplicates are rejected.
    let (s, _, b) = srv.json(
        "PATCH",
        "/api/v1/store",
        &cookie,
        r#"{"categories":["Tools","tools"]}"#,
    );
    assert_eq!(s, 422, "{b}");
    let (s, _, b) = srv.json(
        "PATCH",
        "/api/v1/store",
        &cookie,
        r#"{"categories":["Consoles","Tools"]}"#,
    );
    assert_eq!(s, 200, "{b}");
    assert!(b.contains("\"categories\":[\"Consoles\",\"Tools\"]"), "{b}");

    // An app in a category follows a rename.
    let (s, _, b) = srv.json(
        "POST",
        "/api/v1/apps",
        &cookie,
        r#"{"slug":"cat-app","name":"Cat App","type":"generic","summary":"x","category":"Tools"}"#,
    );
    assert_eq!(s, 201, "{b}");
    let (s, _, b) = srv.json(
        "PATCH",
        "/api/v1/store",
        &cookie,
        r#"{"categories":["Consoles","Utilities"],"categoryRenames":{"Tools":"Utilities"}}"#,
    );
    assert_eq!(s, 200, "{b}");
    let (s, _, b) = srv.json("GET", "/api/v1/apps/cat-app", &cookie, "");
    assert_eq!(s, 200, "{b}");
    assert!(b.contains("\"category\":\"Utilities\""), "{b}");

    // Deleting a category keeps the app's category text.
    let (s, _, b) = srv.json(
        "PATCH",
        "/api/v1/store",
        &cookie,
        r#"{"categories":["Consoles"]}"#,
    );
    assert_eq!(s, 200, "{b}");
    let (s, _, b) = srv.json("GET", "/api/v1/apps/cat-app", &cookie, "");
    assert_eq!(s, 200, "{b}");
    assert!(b.contains("\"category\":\"Utilities\""), "{b}");
}
