use crate::auth::*;
use crate::files::*;
use crate::server::*;
use crate::theme::*;
use crate::util::*;
use base64::Engine;
use rusqlite::params;
use serde_json::{json, Map, Value};
use std::io::Read;

pub const BUILT_IN_APP_TYPES: &[&str] = &[
    "generic",
    "windows",
    "macos",
    "linux",
    "android",
    "ios",
    "vscode-extension",
    "python",
    "firmware",
    "web",
    "mcp-server",
    "browser-extension",
];

pub fn default_policy() -> Map<String, Value> {
    json!({
        "reviewMode": "new-apps",
        "whoCanPublish": "invited",
        "allowedEmailDomains": [],
        "maxUploadBytes": 4_294_967_296u64,
        "requireTwoFactorForPublishers": false,
        "requireSignIn": true,
        "telemetryRetentionDays": 90,
        "allowedHosts": []
    })
    .as_object()
    .unwrap()
    .clone()
}

#[derive(Clone)]
pub struct Store {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub tagline: Option<String>,
    pub support_email: Option<String>,
    pub settings: Map<String, Value>,
    pub theme: Map<String, Value>,
    pub policy: Map<String, Value>,
}

fn parse_map(raw: &str) -> Map<String, Value> {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

pub fn store(app: &App) -> ApiResult<Store> {
    let row = app.query_one(
        "SELECT id, slug, name, tagline, support_email, settings, theme, policy FROM store ORDER BY created_at LIMIT 1",
        params![],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
            ))
        },
    )?;
    let Some((id, slug, name, tagline, support_email, settings, theme, policy)) = row else {
        return err(503, "Store is not set up yet");
    };
    let mut pol = default_policy();
    for (k, v) in parse_map(&policy) {
        pol.insert(k, v);
    }
    Ok(Store {
        id,
        slug,
        name,
        tagline,
        support_email,
        settings: parse_map(&settings),
        theme: merge_theme(&parse_map(&theme), &default_theme()),
        policy: pol,
    })
}

impl Store {
    pub fn require_sign_in(&self) -> bool {
        self.policy
            .get("requireSignIn")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }
    pub fn max_upload_bytes(&self) -> i64 {
        match self.policy.get("maxUploadBytes").and_then(|v| v.as_f64()) {
            Some(v) if v > 0.0 => v as i64,
            _ => 4 * 1024 * 1024 * 1024,
        }
    }
    pub fn enabled_app_types(&self) -> Vec<String> {
        if let Some(raw) = self
            .settings
            .get("enabledAppTypes")
            .and_then(|v| v.as_array())
        {
            let out: Vec<String> = raw
                .iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect();
            if !out.is_empty() {
                return out;
            }
        }
        BUILT_IN_APP_TYPES.iter().map(|s| s.to_string()).collect()
    }
    fn logo(&self) -> Value {
        let Some(raw) = self.settings.get("logo").and_then(|v| v.as_object()) else {
            return Value::Null;
        };
        let hash = raw.get("hash").and_then(|v| v.as_str()).unwrap_or("");
        if hash.is_empty() {
            return Value::Null;
        }
        json!({
            "url": format!("/brand/logo?v={hash}"),
            "width": raw.get("width").cloned().unwrap_or(Value::Null),
            "height": raw.get("height").cloned().unwrap_or(Value::Null),
        })
    }
    pub fn leaderboard(&self) -> bool {
        self.settings
            .get("leaderboard")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    }
    /// Admin-defined custom categories, in display order. Empty when the
    /// admin hasn't defined any (apps then keep free-text categories).
    pub fn categories(&self) -> Vec<String> {
        self.settings
            .get("categories")
            .and_then(|v| v.as_array())
            .map(|raw| {
                raw.iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn public(&self) -> Value {
        let powered = self
            .settings
            .get("poweredByFooter")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        json!({
            "id": self.id, "slug": self.slug, "name": self.name, "domain": null,
            "tagline": self.tagline, "supportEmail": self.support_email,
            "enabledAppTypes": self.enabled_app_types(), "poweredByFooter": powered,
            "leaderboard": self.leaderboard(),
            "categories": self.categories(),
            "logo": self.logo(), "theme": self.theme,
            "requireSignIn": self.require_sign_in(), "aiEnabled": false,
        })
    }
    pub fn save(&self, app: &App) -> ApiResult<()> {
        app.exec(
            "UPDATE store SET name = ?1, slug = ?2, tagline = ?3, support_email = ?4, settings = ?5, theme = ?6, policy = ?7 WHERE id = ?8",
            params![
                self.name,
                self.slug,
                self.tagline,
                self.support_email,
                Value::Object(self.settings.clone()).to_string(),
                Value::Object(self.theme.clone()).to_string(),
                Value::Object(self.policy.clone()).to_string(),
                self.id
            ],
        )?;
        Ok(())
    }
}

/* ---------- setup ---------- */

pub fn setup_status(app: &App, _req: &Req) -> ApiResult<Resp> {
    Ok(Resp::json(
        200,
        json!({"setupRequired": app.setup_required()}),
    ))
}

pub fn setup(app: &App, req: &Req) -> ApiResult<Resp> {
    if !app.setup_required() {
        return err(409, "Setup is already complete");
    }
    if !safe_equal(req.header("x-setup-token"), &app.setup_token) {
        return Err(HttpError::with_detail(
            401,
            "Missing or wrong setup token",
            "Use the link or token printed in the server log on first start.",
        ));
    }
    let body = req.json()?;
    let admin_email = body["admin"]["email"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let admin_password = body["admin"]["password"].as_str().unwrap_or("").to_string();
    let admin_name_raw = body["admin"]["name"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_string();
    let store_name = body["store"]["name"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_string();
    if !valid_email(&admin_email) {
        return err(422, "Enter a valid email address");
    }
    if admin_password.len() < 12 || admin_password.len() > 256 {
        return err(422, "Use a password of at least 12 characters");
    }
    if store_name.is_empty() || store_name.len() > 80 {
        return err(422, "Give the store a name");
    }
    let slug_in = body["store"]["slug"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_string();
    let slug = if slug_in.is_empty() {
        slugify(&store_name)
    } else {
        slug_in
    };
    let hash = hash_password(&admin_password)?;
    let theme = merge_theme(
        body["theme"]
            .as_object()
            .cloned()
            .unwrap_or_default()
            .borrow(),
        &default_theme(),
    );
    let mut policy = default_policy();
    if let Some(p) = body["policy"].as_object() {
        for (k, v) in p {
            policy.insert(k.clone(), v.clone());
        }
    }
    let enabled: Vec<String> = body["store"]["enabledAppTypes"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(|s| s.into()))
                .collect()
        })
        .filter(|v: &Vec<String>| !v.is_empty())
        .unwrap_or_else(|| BUILT_IN_APP_TYPES.iter().map(|s| s.to_string()).collect());
    let locales: Vec<String> = body["store"]["locales"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(|s| s.into()))
                .collect()
        })
        .filter(|v: &Vec<String>| !v.is_empty())
        .unwrap_or_else(|| vec!["en".into()]);
    let settings = json!({
        "locales": locales, "enabledAppTypes": enabled, "poweredByFooter": true, "leaderboard": true
    });
    let tagline = opt_trimmed(body["store"]["tagline"].as_str());
    let support = opt_trimmed(body["store"]["supportEmail"].as_str());
    let admin_name = if admin_name_raw.is_empty() {
        None
    } else {
        Some(admin_name_raw)
    };
    let store_id = new_uuid();
    let admin_id = new_uuid();
    {
        let mut db = app.db.lock().unwrap();
        let tx = db.transaction()?;
        let existing: i64 = tx.query_row("SELECT count(*) FROM store", [], |r| r.get(0))?;
        if existing > 0 {
            return err(409, "Setup is already complete");
        }
        tx.execute(
            "INSERT INTO store (id, slug, name, tagline, support_email, settings, theme, policy, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                store_id, slug, store_name, tagline, support,
                settings.to_string(),
                Value::Object(theme.clone()).to_string(),
                Value::Object(policy).to_string(),
                now_iso()
            ],
        )?;
        tx.execute(
            "INSERT INTO users (id, email, name, password_hash, role, status, auth_source, created_at) VALUES (?1, ?2, ?3, ?4, 'admin', 'active', 'local', ?5)",
            params![admin_id, admin_email, admin_name, hash, now_iso()],
        )?;
        tx.commit()?;
    }
    let _ = std::fs::remove_file(app.cfg.data_dir.join("setup-link.txt"));
    let _ = std::fs::remove_file(app.cfg.data_dir.join("setup-token"));
    let cookie = create_session(app, req, &admin_id)?;
    let st = store(app)?;
    let admin = User {
        id: admin_id,
        email: admin_email,
        name: admin_name,
        role: "admin".into(),
        status: "active".into(),
        via: "session".into(),
        session_id: String::new(),
        token_id: String::new(),
        scopes: Vec::new(),
    };
    Ok(Resp::json(
        201,
        json!({
            "store": st.public(),
            "user": public_user(&admin, "local"),
            "contrastWarnings": check_theme(&theme),
        }),
    )
    .header("set-cookie", cookie))
}

trait BorrowMap {
    fn borrow(&self) -> &Map<String, Value>;
}
impl BorrowMap for Map<String, Value> {
    fn borrow(&self) -> &Map<String, Value> {
        self
    }
}

pub fn opt_trimmed(v: Option<&str>) -> Option<String> {
    match v.map(|s| s.trim()) {
        Some(s) if !s.is_empty() => Some(s.to_string()),
        _ => None,
    }
}

/* ---------- store routes ---------- */

pub fn get_store(app: &App, _req: &Req) -> ApiResult<Resp> {
    Ok(Resp::json(200, store(app)?.public()))
}

pub fn home_settings(settings: &Map<String, Value>) -> Map<String, Value> {
    let mut home = json!({"featured": true, "newApps": true, "banners": []})
        .as_object()
        .unwrap()
        .clone();
    if let Some(raw) = settings.get("home").and_then(|v| v.as_object()) {
        for (k, v) in raw {
            home.insert(k.clone(), v.clone());
        }
    }
    if !home.get("banners").map(|v| v.is_array()).unwrap_or(false) {
        home.insert("banners".into(), json!([]));
    }
    home
}

pub fn store_settings(app: &App, req: &Req) -> ApiResult<Resp> {
    require_role(req, "admin")?;
    let st = store(app)?;
    let mut out = st.public();
    out["policy"] = Value::Object(st.policy.clone());
    out["storage"] = json!({"kind": "local"});
    out["home"] = Value::Object(home_settings(&st.settings));
    out["ldapEnabled"] = json!(false);
    out["signInForced"] = json!(false);
    out["database"] = json!("sqlite");
    Ok(Resp::json(200, out))
}

pub fn patch_store(app: &App, req: &Req) -> ApiResult<Resp> {
    require_role(req, "admin")?;
    let mut st = store(app)?;
    let body = req.json_map()?;
    if let Some(v) = body.get("name").and_then(|v| v.as_str()) {
        if !v.trim().is_empty() {
            st.name = v.trim().to_string();
        }
    }
    if let Some(v) = body.get("tagline") {
        st.tagline = opt_trimmed(v.as_str());
    }
    if let Some(v) = body.get("supportEmail") {
        match opt_trimmed(v.as_str()) {
            Some(email) => {
                if !valid_email(&email) {
                    return err(422, "Enter a valid support email");
                }
                st.support_email = Some(email);
            }
            None => st.support_email = None,
        }
    }
    if let Some(v) = body.get("poweredByFooter").and_then(|v| v.as_bool()) {
        st.settings.insert("poweredByFooter".into(), json!(v));
    }
    if let Some(v) = body.get("leaderboard").and_then(|v| v.as_bool()) {
        st.settings.insert("leaderboard".into(), json!(v));
    }
    // Custom categories: the full ordered list replaces the old one.
    // Deleting a category only removes it from the list; apps that had it
    // keep their category text (no silent data loss).
    let mut renames: Vec<(String, String)> = Vec::new();
    if let Some(raw) = body.get("categories") {
        let Some(arr) = raw.as_array() else {
            return err(422, "Categories must be a list of names");
        };
        if arr.len() > 50 {
            return err(422, "At most 50 categories");
        }
        let mut cats: Vec<String> = Vec::new();
        for v in arr {
            let Some(name) = v.as_str().map(|s| s.trim()) else {
                return err(422, "Categories must be a list of names");
            };
            if name.is_empty() {
                continue;
            }
            if name.chars().count() > 40 {
                return err(422, "Category names can be at most 40 characters");
            }
            if name.contains('/') {
                return err(422, "Category names can't contain /");
            }
            if cats.iter().any(|c| c.eq_ignore_ascii_case(name)) {
                return err(422, "Category names must be unique");
            }
            cats.push(name.to_string());
        }
        if let Some(map) = body.get("categoryRenames").and_then(|v| v.as_object()) {
            for (old, new) in map {
                let (old, new) = (old.trim(), new.as_str().unwrap_or("").trim());
                if !old.is_empty() && old != new && cats.iter().any(|c| c == new) {
                    renames.push((old.to_string(), new.to_string()));
                }
            }
        }
        st.settings.insert("categories".into(), json!(cats));
    }
    if let Some(v) = body.get("theme").and_then(|v| v.as_object()) {
        st.theme = merge_theme(v, &st.theme);
    }
    if let Some(v) = body.get("policy").and_then(|v| v.as_object()) {
        for (k, val) in v {
            st.policy.insert(k.clone(), val.clone());
        }
    }
    st.save(app)?;
    // A rename moves the apps that were in the old category along with it.
    for (old, new) in &renames {
        app.exec(
            "UPDATE apps SET category = ?1 WHERE category = ?2",
            params![new, old],
        )?;
    }
    Ok(Resp::json(200, st.public()))
}

/* ---------- logo (multipart, handled in routes) ---------- */

pub fn apply_logo(
    app: &App,
    req: &Req,
    fields: &std::collections::HashMap<String, String>,
    image: Option<Vec<u8>>,
) -> ApiResult<Resp> {
    require_role(req, "admin")?;
    let mut st = store(app)?;
    let Some(buf) = image else {
        return err(422, "Attach an image");
    };
    if buf.len() > 512 * 1024 {
        return err(413, "The logo can be at most 512 KB");
    }
    let mime = sniff_image(&buf);
    if mime.is_empty() {
        return err(415, "Use a PNG, JPEG, WebP or SVG image");
    }
    if mime == "image/svg+xml" {
        let lower = String::from_utf8_lossy(&buf).to_lowercase();
        let has_handler = {
            let bytes = lower.as_bytes();
            let mut found = false;
            for i in 0..bytes.len().saturating_sub(3) {
                if bytes[i].is_ascii_whitespace()
                    && &bytes[i + 1..i + 3] == b"on"
                    && bytes[i + 3].is_ascii_alphabetic()
                {
                    // crude \son\w+\s*= check
                    let rest = &lower[i + 3..];
                    let word_len = rest
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .map(|c| c.len_utf8())
                        .sum::<usize>();
                    if rest[word_len..].trim_start().starts_with('=') {
                        found = true;
                        break;
                    }
                }
            }
            found
        };
        if lower.contains("<script") || lower.contains("<foreignobject") || has_handler {
            return Err(HttpError::with_detail(
                422,
                "That SVG contains scripts",
                "Export it again as a plain SVG.",
            ));
        }
    }
    let mut width: i64 = fields
        .get("width")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut height: i64 = fields
        .get("height")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    if width <= 0 {
        width = 100;
    }
    if height <= 0 {
        height = 100;
    }
    if width > 10000
        || height > 10000
        || width as f64 / height as f64 > 8.0
        || height as f64 / width as f64 > 8.0
    {
        return err(422, "That image's shape isn't supported");
    }
    let hash = {
        use sha2::Digest;
        hex(&sha2::Sha256::digest(&buf))[..12].to_string()
    };
    st.settings.insert(
        "logo".into(),
        json!({
            "mime": mime,
            "data": base64::engine::general_purpose::STANDARD.encode(&buf),
            "hash": hash, "width": width, "height": height,
        }),
    );
    st.save(app)?;
    Ok(Resp::json(200, st.public()))
}

pub fn delete_logo(app: &App, req: &Req) -> ApiResult<Resp> {
    require_role(req, "admin")?;
    let mut st = store(app)?;
    st.settings.remove("logo");
    st.save(app)?;
    Ok(Resp::json(200, st.public()))
}

pub fn brand_logo(app: &App, _req: &Req) -> ApiResult<Resp> {
    let st = store(app).map_err(|_| HttpError::new(404, "No logo"))?;
    let Some(raw) = st.settings.get("logo").and_then(|v| v.as_object()) else {
        return err(404, "No logo");
    };
    let data_str = raw.get("data").and_then(|v| v.as_str()).unwrap_or("");
    let mime = raw.get("mime").and_then(|v| v.as_str()).unwrap_or("");
    let data = base64::engine::general_purpose::STANDARD
        .decode(data_str)
        .map_err(|_| HttpError::new(404, "No logo"))?;
    if data_str.is_empty() {
        return err(404, "No logo");
    }
    let ct = if mime.is_empty() {
        "application/octet-stream"
    } else {
        mime
    };
    Ok(Resp::bytes(200, ct, data)
        .header("cache-control", "public, max-age=31536000, immutable")
        .header(
            "content-security-policy",
            "default-src 'none'; style-src 'unsafe-inline'; sandbox",
        ))
}

/* ---------- home / banners ---------- */

pub fn home(app: &App, req: &Req) -> ApiResult<Resp> {
    let st = store(app)?;
    if st.require_sign_in() {
        require_user(req)?;
    }
    let mut home = home_settings(&st.settings);
    let banners: Vec<Value> = home["banners"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter(|b| {
                    b.as_object()
                        .map(|m| m.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true))
                        .unwrap_or(false)
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    home.insert("banners".into(), Value::Array(banners));
    Ok(Resp::json(200, Value::Object(home)))
}

pub fn put_home(app: &App, req: &Req) -> ApiResult<Resp> {
    require_role(req, "admin")?;
    let mut st = store(app)?;
    let body = req.json_map()?;
    let mut home = home_settings(&st.settings);
    for k in ["featured", "newApps"] {
        if let Some(v) = body.get(k).and_then(|v| v.as_bool()) {
            home.insert(k.into(), json!(v));
        }
    }
    if let Some(raw) = body.get("banners").and_then(|v| v.as_array()) {
        if raw.len() > 10 {
            return err(422, "At most 10 banners");
        }
        let mut banners = Vec::new();
        for b in raw {
            let Some(m) = b.as_object() else { continue };
            let mut m = m.clone();
            if m.get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .is_empty()
            {
                m.insert("id".into(), json!(new_uuid()[..8].to_string()));
            }
            m.entry("tone").or_insert(json!(0));
            m.entry("showText").or_insert(json!(true));
            m.entry("enabled").or_insert(json!(true));
            banners.push(Value::Object(m));
        }
        home.insert("banners".into(), Value::Array(banners));
    }
    st.settings.insert("home".into(), Value::Object(home));
    st.save(app)?;
    Ok(Resp::json(200, Value::Object(home_settings(&st.settings))))
}

pub fn banner_image_result(stored: &StoredFile, content_type: &str) -> Resp {
    let ext = match content_type {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        _ => "webp",
    };
    Resp::json(
        200,
        json!({"imageUrl": format!("/media/banner/{}.{}", stored.key, ext)}),
    )
}

pub fn serve_banner(app: &App, req: &Req) -> ApiResult<Resp> {
    let st = store(app)?;
    if st.require_sign_in() {
        require_user(req)?;
    }
    let file = req.param("file");
    let Some((key, ext)) = file.rsplit_once('.') else {
        return err(404, "Not found");
    };
    if !valid_storage_key(key) || !matches!(ext, "png" | "jpg" | "webp") {
        return err(404, "Not found");
    }
    let used = home_settings(&st.settings)["banners"]
        .as_array()
        .map(|arr| {
            arr.iter().any(|b| {
                b.as_object()
                    .and_then(|m| m.get("imageUrl"))
                    .and_then(|v| v.as_str())
                    == Some(&format!("/media/banner/{file}"))
            })
        })
        .unwrap_or(false);
    if !used {
        match &req.user {
            Some(u) if u.role == "admin" => {}
            _ => return err(404, "Not found"),
        }
    }
    let ct = match ext {
        "png" => "image/png",
        "jpg" => "image/jpeg",
        _ => "image/webp",
    };
    serve_stored(app, req, key, ct)
}

/// Read an uploaded image part with the Go version's rules (png/jpeg/webp,
/// 10 MB) and store it content-addressed. Called from multipart dispatch.
pub fn receive_image<R: Read>(app: &App, mp: &mut Multipart<R>) -> ApiResult<(StoredFile, String)> {
    loop {
        let Some(part) = mp.next_part()? else {
            return err(422, "Attach an image");
        };
        if part.filename.is_none() {
            mp.skip_part()?;
            continue;
        }
        let ct = part.content_type.clone();
        if !matches!(ct.as_str(), "image/png" | "image/jpeg" | "image/webp") {
            return err(415, "Use a PNG, JPEG or WebP image");
        }
        let mut reader = PartReader::new(mp);
        let stored = store_stream(app, &mut reader, 10 * 1024 * 1024).map_err(|e| {
            if e.status == 413 {
                HttpError::new(413, "Images can be at most 10 MB")
            } else {
                e
            }
        })?;
        return Ok((stored, ct));
    }
}
