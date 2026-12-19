use crate::util::*;
use include_dir::{include_dir, Dir};
use rusqlite::{params_from_iter, Connection, ToSql};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

pub static WEB: Dir = include_dir!("$CARGO_MANIFEST_DIR/web");

pub const SCHEMA: &str = include_str!("schema.sql");

#[derive(Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub data_dir: PathBuf,
    pub files_dir: PathBuf,
    pub database_path: String,
    pub setup_token: String,
    pub session_days: i64,
    #[allow(dead_code)] // parsed for Go env parity; no demo seeding in lite core
    pub demo: bool,
}

fn env_get(k: &str, def: &str) -> String {
    match std::env::var(k) {
        Ok(v) if !v.trim().is_empty() => v.trim().to_string(),
        _ => def.to_string(),
    }
}

fn absolutize(p: PathBuf) -> PathBuf {
    if p.is_absolute() {
        p
    } else {
        std::env::current_dir().map(|c| c.join(&p)).unwrap_or(p)
    }
}

pub fn resolve_database_path(value: &str, data_dir: &Path) -> String {
    let raw = value.trim();
    if raw.is_empty() {
        return data_dir.join("kofra.db").to_string_lossy().into_owned();
    }
    let lower = raw.to_lowercase();
    if lower.starts_with("postgres://") || lower.starts_with("postgresql://") {
        eprintln!("DATABASE_URL points at PostgreSQL, which Kofra no longer uses. Remove it to use kofra.db in the data folder, or set it to the path of a SQLite file.");
        std::process::exit(1);
    }
    if raw == "memory://" || raw == ":memory:" {
        return ":memory:".to_string();
    }
    let mut p = raw;
    for prefix in ["sqlite://", "sqlite:", "file://", "file:"] {
        if lower.starts_with(prefix) {
            p = &raw[prefix.len()..];
            break;
        }
    }
    let path = Path::new(p);
    if path.is_absolute() {
        p.to_string()
    } else {
        data_dir.join(path).to_string_lossy().into_owned()
    }
}

impl Config {
    pub fn from_env() -> Config {
        let data_dir = absolutize(PathBuf::from(env_get("KOFRA_DATA_DIR", "./.kofra-data")));
        let port: u16 = env_get("KOFRA_PORT", "8080").parse().unwrap_or(0);
        let session_days: i64 = env_get("KOFRA_SESSION_DAYS", "14").parse().unwrap_or(0);
        let files_dir = absolutize(PathBuf::from(env_get(
            "KOFRA_FILES_DIR",
            &data_dir.join("files").to_string_lossy(),
        )));
        Config {
            host: env_get("KOFRA_HOST", "0.0.0.0"),
            port: if port == 0 { 8080 } else { port },
            database_path: resolve_database_path(
                &std::env::var("DATABASE_URL").unwrap_or_default(),
                &data_dir,
            ),
            data_dir,
            files_dir,
            setup_token: std::env::var("KOFRA_SETUP_TOKEN")
                .unwrap_or_default()
                .trim()
                .to_string(),
            session_days: if session_days == 0 { 14 } else { session_days },
            demo: matches!(
                std::env::var("KOFRA_DEMO")
                    .unwrap_or_default()
                    .trim()
                    .to_lowercase()
                    .as_str(),
                "1" | "true" | "yes" | "on"
            ),
        }
    }
}

#[derive(Debug)]
pub struct HttpError {
    pub status: u16,
    pub title: String,
    pub detail: Value,
}

impl HttpError {
    pub fn new(status: u16, title: impl Into<String>) -> Self {
        HttpError {
            status,
            title: title.into(),
            detail: Value::Null,
        }
    }
    pub fn with_detail(status: u16, title: impl Into<String>, detail: &str) -> Self {
        HttpError {
            status,
            title: title.into(),
            detail: Value::String(detail.to_string()),
        }
    }
}

impl From<rusqlite::Error> for HttpError {
    fn from(e: rusqlite::Error) -> Self {
        eprintln!("kofra-rust: db error: {e}");
        HttpError::new(500, "Something went wrong")
    }
}
impl From<io::Error> for HttpError {
    fn from(e: io::Error) -> Self {
        eprintln!("kofra-rust: io error: {e}");
        HttpError::new(500, "Something went wrong")
    }
}

pub type ApiResult<T> = Result<T, HttpError>;
pub fn err<T>(status: u16, title: impl Into<String>) -> ApiResult<T> {
    Err(HttpError::new(status, title))
}

#[derive(Clone, Debug)]
pub struct User {
    pub id: String,
    pub email: String,
    pub name: Option<String>,
    pub role: String,
    pub status: String,
    pub via: String,
    pub session_id: String,
    pub token_id: String,
    pub scopes: Vec<String>,
}

pub struct Req {
    pub method: String,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    pub remote: String,
    pub user: Option<User>,
    pub params: HashMap<String, String>,
}

impl Req {
    pub fn header(&self, name: &str) -> &str {
        self.headers.get(name).map(|s| s.as_str()).unwrap_or("")
    }
    pub fn query_get(&self, name: &str) -> &str {
        self.query
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
            .unwrap_or("")
    }
    pub fn param(&self, name: &str) -> &str {
        self.params.get(name).map(|s| s.as_str()).unwrap_or("")
    }
    pub fn json(&self) -> ApiResult<Value> {
        if self.body.len() > 1 << 20 {
            return err(422, "Invalid request");
        }
        serde_json::from_slice(&self.body).map_err(|_| HttpError::new(422, "Invalid request"))
    }
    pub fn json_map(&self) -> ApiResult<Map<String, Value>> {
        if self.body.is_empty() {
            return Ok(Map::new());
        }
        match self.json()? {
            Value::Object(m) => Ok(m),
            _ => err(422, "Invalid request"),
        }
    }
}

pub enum RespBody {
    Bytes(Vec<u8>),
    Reader(Box<dyn Read + Send>, Option<usize>),
}

pub struct Resp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: RespBody,
}

impl Resp {
    pub fn json(status: u16, v: Value) -> Resp {
        Resp {
            status,
            headers: vec![(
                "content-type".into(),
                "application/json; charset=utf-8".into(),
            )],
            body: RespBody::Bytes(serde_json::to_vec(&v).unwrap_or_default()),
        }
    }
    pub fn bytes(status: u16, content_type: &str, body: Vec<u8>) -> Resp {
        Resp {
            status,
            headers: vec![("content-type".into(), content_type.into())],
            body: RespBody::Bytes(body),
        }
    }
    pub fn header(mut self, k: &str, v: impl Into<String>) -> Resp {
        self.headers.push((k.to_string(), v.into()));
        self
    }
}

pub fn problem(e: &HttpError) -> Resp {
    let mut r = Resp::json(
        e.status,
        json!({"type":"about:blank","title":e.title,"status":e.status,"detail":e.detail}),
    );
    r.headers[0].1 = "application/problem+json".into();
    r
}

pub struct LoginLimiter {
    attempts: Mutex<HashMap<String, (i64, i64)>>, // key -> (count, until_millis)
}

impl LoginLimiter {
    pub fn new() -> Self {
        LoginLimiter {
            attempts: Mutex::new(HashMap::new()),
        }
    }
    pub fn check(&self, key: &str, name: &str) -> ApiResult<()> {
        let now = now_millis();
        let map = self.attempts.lock().unwrap();
        let busy = |k: &str, max: i64| {
            map.get(k)
                .map(|(c, until)| *until > now && *c >= max)
                .unwrap_or(false)
        };
        if busy(key, 10) || busy(&format!("name|{name}"), 50) {
            return err(
                429,
                "Too many sign-in attempts. Try again in a few minutes.",
            );
        }
        Ok(())
    }
    pub fn fail(&self, key: &str, name: &str) {
        let now = now_millis();
        let mut map = self.attempts.lock().unwrap();
        for k in [key.to_string(), format!("name|{name}")] {
            match map.get_mut(&k) {
                Some((count, until)) if *until > now => *count += 1,
                _ => {
                    map.insert(k, (1, now + 15 * 60_000));
                }
            }
        }
        if map.len() > 10_000 {
            map.retain(|_, (_, until)| *until > now);
        }
    }
    pub fn succeed(&self, key: &str) {
        self.attempts.lock().unwrap().remove(key);
    }
}

pub struct App {
    pub cfg: Config,
    pub db: Mutex<Connection>,
    pub setup_token: String,
    pub limiter: LoginLimiter,
}

impl App {
    pub fn new(cfg: Config) -> Result<App, Box<dyn std::error::Error>> {
        std::fs::create_dir_all(&cfg.data_dir)?;
        std::fs::create_dir_all(&cfg.files_dir)?;
        let conn = open_db(&cfg.database_path)?;
        let mut setup_token = cfg.setup_token.clone();
        if setup_token.is_empty() {
            if let Ok(s) = std::fs::read_to_string(cfg.data_dir.join("setup-token")) {
                setup_token = s.trim().to_string();
            }
        }
        if setup_token.is_empty() {
            setup_token = new_token(24);
        }
        let app = App {
            cfg,
            db: Mutex::new(conn),
            setup_token,
            limiter: LoginLimiter::new(),
        };
        if app.setup_required() {
            let link = format!(
                "Open this link to finish setting up Kofra:\n\nhttp://localhost:{}/setup?token={}\n\nThis file is deleted when setup is complete.\n",
                app.cfg.port, app.setup_token
            );
            let path = app.cfg.data_dir.join("setup-link.txt");
            let _ = std::fs::write(&path, link);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            }
        }
        Ok(app)
    }

    pub fn setup_required(&self) -> bool {
        let db = self.db.lock().unwrap();
        db.query_row("SELECT count(*) FROM store", [], |r| r.get::<_, i64>(0))
            .map(|n| n == 0)
            .unwrap_or(true)
    }

    // --- small DB helpers; one connection behind a mutex, like the Go version ---

    pub fn exec(&self, sql: &str, params: &[&dyn ToSql]) -> ApiResult<usize> {
        let db = self.db.lock().unwrap();
        Ok(db.execute(sql, params_from_iter(params.iter().copied()))?)
    }

    pub fn query_one<T, F>(&self, sql: &str, params: &[&dyn ToSql], f: F) -> ApiResult<Option<T>>
    where
        F: FnOnce(&rusqlite::Row) -> rusqlite::Result<T>,
    {
        let db = self.db.lock().unwrap();
        let mut stmt = db.prepare(sql)?;
        let mut rows = stmt.query(params_from_iter(params.iter().copied()))?;
        match rows.next()? {
            Some(row) => Ok(Some(f(row)?)),
            None => Ok(None),
        }
    }

    pub fn query_all<T, F>(&self, sql: &str, params: &[&dyn ToSql], mut f: F) -> ApiResult<Vec<T>>
    where
        F: FnMut(&rusqlite::Row) -> rusqlite::Result<T>,
    {
        let db = self.db.lock().unwrap();
        let mut stmt = db.prepare(sql)?;
        let mut rows = stmt.query(params_from_iter(params.iter().copied()))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(f(row)?);
        }
        Ok(out)
    }

    pub fn count(&self, sql: &str, params: &[&dyn ToSql]) -> i64 {
        self.query_one(sql, params, |r| r.get::<_, i64>(0))
            .ok()
            .flatten()
            .unwrap_or(0)
    }
}

pub fn open_db(path: &str) -> Result<Connection, Box<dyn std::error::Error>> {
    if path != ":memory:" {
        if let Some(parent) = Path::new(path).parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
    }
    let conn = if path == ":memory:" {
        Connection::open_in_memory()?
    } else {
        Connection::open(path)?
    };
    for pragma in [
        "PRAGMA journal_mode=WAL",
        "PRAGMA foreign_keys=ON",
        "PRAGMA busy_timeout=5000",
        "PRAGMA synchronous=NORMAL",
        "PRAGMA cache_size=-2000",
    ] {
        conn.execute_batch(pragma)?;
    }
    conn.execute_batch(SCHEMA)?;
    conn.execute(
        "INSERT OR IGNORE INTO schema_migrations (name, applied_at) VALUES ('0001_lite_init.sql', ?1)",
        [now_iso()],
    )?;
    Ok(conn)
}

/* ---------- HTTP plumbing (tiny_http, thread per request with a cap) ---------- */

struct Semaphore {
    state: Mutex<usize>,
    cond: Condvar,
    max: usize,
}
impl Semaphore {
    fn acquire(&self) {
        let mut n = self.state.lock().unwrap();
        while *n >= self.max {
            n = self.cond.wait(n).unwrap();
        }
        *n += 1;
    }
    fn release(&self) {
        let mut n = self.state.lock().unwrap();
        *n -= 1;
        self.cond.notify_one();
    }
}

pub fn serve(app: Arc<App>) -> Result<(), Box<dyn std::error::Error>> {
    let addr = format!("{}:{}", app.cfg.host, app.cfg.port);
    let server = tiny_http::Server::http(&addr).map_err(|e| format!("listen {addr}: {e}"))?;
    let server = Arc::new(server);
    let sem = Arc::new(Semaphore {
        state: Mutex::new(0),
        cond: Condvar::new(),
        max: 16,
    });
    eprintln!("kofra-rust listening on http://{addr}");
    for request in server.incoming_requests() {
        sem.acquire();
        let app = app.clone();
        let sem2 = sem.clone();
        let spawned = std::thread::Builder::new()
            .stack_size(1 << 20)
            .spawn(move || {
                handle(&app, request);
                sem2.release();
            });
        if spawned.is_err() {
            sem.release();
        }
    }
    Ok(())
}

fn handle(app: &App, mut request: tiny_http::Request) {
    let method = request.method().as_str().to_uppercase();
    let url = request.url().to_string();
    let (raw_path, raw_query) = match url.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (url.clone(), String::new()),
    };
    let path = percent_decode_path(&raw_path);
    let query: Vec<(String, String)> = raw_query
        .split('&')
        .filter(|s| !s.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((k, v)) => (percent_decode(k), percent_decode(v)),
            None => (percent_decode(pair), String::new()),
        })
        .collect();
    let mut headers = HashMap::new();
    for h in request.headers() {
        headers.insert(
            h.field.as_str().to_ascii_lowercase().to_string(),
            h.value.as_str().to_string(),
        );
    }
    let remote = request
        .remote_addr()
        .map(|a| a.to_string())
        .unwrap_or_default();
    let content_type = headers.get("content-type").cloned().unwrap_or_default();
    let is_multipart = content_type
        .to_lowercase()
        .starts_with("multipart/form-data");

    let mut req = Req {
        method,
        path,
        query,
        headers,
        body: Vec::new(),
        remote,
        user: None,
        params: HashMap::new(),
    };

    let resp = if is_multipart {
        crate::routes::dispatch_multipart(app, &mut req, &mut request)
    } else {
        // JSON bodies are capped at 1 MiB by the handlers; read a little more
        // so oversized bodies get a clean 422 instead of a hang.
        let mut body = Vec::new();
        let _ = request
            .as_reader()
            .take((1 << 20) + 65536)
            .read_to_end(&mut body);
        req.body = body;
        crate::routes::dispatch(app, &mut req)
    };

    let mut response = match resp.body {
        RespBody::Bytes(b) => {
            let len = b.len();
            let mut r = tiny_http::Response::new(
                tiny_http::StatusCode(resp.status),
                Vec::new(),
                Box::new(std::io::Cursor::new(b)) as Box<dyn Read + Send>,
                Some(len),
                None,
            );
            r.add_header(
                tiny_http::Header::from_bytes(&b"content-length"[..], len.to_string().as_bytes())
                    .unwrap(),
            );
            r
        }
        RespBody::Reader(reader, len) => {
            let mut r = tiny_http::Response::new(
                tiny_http::StatusCode(resp.status),
                Vec::new(),
                reader,
                len,
                None,
            );
            if let Some(len) = len {
                r.add_header(
                    tiny_http::Header::from_bytes(
                        &b"content-length"[..],
                        len.to_string().as_bytes(),
                    )
                    .unwrap(),
                );
            }
            r
        }
    };
    for (k, v) in [
        ("x-frame-options", "DENY"),
        ("referrer-policy", "same-origin"),
        ("x-content-type-options", "nosniff"),
    ] {
        response.add_header(tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap());
    }
    for (k, v) in &resp.headers {
        if let Ok(h) = tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()) {
            response.add_header(h);
        }
    }
    let _ = request.respond(response);
}

pub fn file_range_resp(mut file: std::fs::File, start: u64, len: u64, status: u16) -> Resp {
    let _ = file.seek(SeekFrom::Start(start));
    Resp {
        status,
        headers: Vec::new(),
        body: RespBody::Reader(Box::new(file.take(len)), Some(len as usize)),
    }
}
