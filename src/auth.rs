use crate::server::*;
use crate::util::*;
use base64::Engine;
use rusqlite::params;
use serde_json::{json, Value};
use unicode_normalization::UnicodeNormalization;

pub const SESSION_COOKIE: &str = "kofra_session";
pub const PERMISSION_KEYS: &[&str] = &[
    "releases.review",
    "releases.withdraw",
    "apps.manage",
    "insights.view",
    "people.manage",
    "teams.manage",
    "developers.review",
    "access.review",
    "announcements.manage",
    "audit.view",
];

pub fn role_rank(role: &str) -> i64 {
    match role {
        "member" => 0,
        "publisher" => 1,
        "admin" => 2,
        _ => 0,
    }
}

pub fn require_user(req: &Req) -> ApiResult<User> {
    req.user
        .clone()
        .ok_or_else(|| HttpError::new(401, "Sign in required"))
}

pub fn require_role(req: &Req, role: &str) -> ApiResult<User> {
    let u = require_user(req)?;
    if role_rank(&u.role) < role_rank(role) {
        return err(403, "You don't have permission to do that");
    }
    if role == "admin" && u.via == "token" {
        return err(
            403,
            "API tokens can't be used for admin actions. Sign in instead.",
        );
    }
    Ok(u)
}

pub fn require_scope(u: &User, scope: &str) -> ApiResult<()> {
    if u.via != "token" || u.scopes.iter().any(|s| s == scope) {
        return Ok(());
    }
    err(403, format!("This token lacks the {scope:?} scope"))
}

/* ---------- passwords: same scrypt format as Go/Node versions ---------- */

fn scrypt_key(password: &str, salt: &[u8], n: u32, r: u32, p: u32, len: usize) -> Option<Vec<u8>> {
    let log_n = (31 - n.leading_zeros()) as u8;
    if n == 0 || (1u64 << log_n) != n as u64 {
        return None;
    }
    let params = scrypt::Params::new(log_n, r, p, len).ok()?;
    let normalized: String = password.nfkc().collect();
    let mut out = vec![0u8; len];
    let result = scrypt::scrypt(normalized.as_bytes(), salt, &params, &mut out);
    // Return scrypt's ~32 MB work buffer pages to the OS, like the Go version.
    malloc_trim();
    result.ok()?;
    Some(out)
}

pub fn hash_password(password: &str) -> ApiResult<String> {
    let salt = random_bytes(16);
    let key = scrypt_key(password, &salt, 32768, 8, 1, 32)
        .ok_or_else(|| HttpError::new(500, "Something went wrong"))?;
    let enc = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    Ok(format!(
        "scrypt$32768$8$1${}${}",
        enc.encode(&salt),
        enc.encode(&key)
    ))
}

pub fn verify_password(password: &str, stored: &str) -> bool {
    let parts: Vec<&str> = stored.split('$').collect();
    if parts.len() != 6 || parts[0] != "scrypt" {
        return false;
    }
    let (Ok(n), Ok(r), Ok(p)) = (
        parts[1].parse::<u32>(),
        parts[2].parse::<u32>(),
        parts[3].parse::<u32>(),
    ) else {
        return false;
    };
    let dec = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let (Ok(salt), Ok(expected)) = (dec.decode(parts[4]), dec.decode(parts[5])) else {
        return false;
    };
    if expected.is_empty() {
        return false;
    }
    match scrypt_key(password, &salt, n, r, p, expected.len()) {
        Some(key) => {
            let mut diff = 0u8;
            for (a, b) in key.iter().zip(expected.iter()) {
                diff |= a ^ b;
            }
            diff == 0 && key.len() == expected.len()
        }
        None => false,
    }
}

/* ---------- user resolution + CSRF ---------- */

pub fn resolve_user(app: &App, req: &Req) -> ApiResult<Option<User>> {
    let auth = req.header("authorization");
    let mut raw = String::new();
    if let Some(rest) = auth.strip_prefix("Bearer ") {
        raw = rest.trim().to_string();
    } else if let Some(rest) = auth.strip_prefix("Basic ") {
        if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(rest.trim()) {
            let text = String::from_utf8_lossy(&decoded);
            let pass = match text.split_once(':') {
                Some((_, p)) => p,
                None => &text,
            };
            if pass.starts_with("kfr_") {
                raw = pass.to_string();
            }
        }
    }
    if !raw.is_empty() {
        let found = app.query_one(
            "SELECT u.id, u.email, u.name, u.role, u.status, t.id, t.scopes \
             FROM api_tokens t JOIN users u ON u.id = t.user_id \
             WHERE t.token_hash = ?1 AND t.expires_at > ?2",
            params![sha256_hex(&raw), now_iso()],
            |row| {
                Ok(User {
                    id: row.get(0)?,
                    email: row.get(1)?,
                    name: row.get(2)?,
                    role: row.get(3)?,
                    status: row.get(4)?,
                    via: "token".into(),
                    session_id: String::new(),
                    token_id: row.get(5)?,
                    scopes: serde_json::from_str(&row.get::<_, String>(6)?).unwrap_or_default(),
                })
            },
        )?;
        match found {
            Some(u) if u.status == "active" => {
                let _ = app.exec(
                    "UPDATE api_tokens SET last_used_at = ?1 WHERE id = ?2",
                    params![now_iso(), u.token_id],
                );
                return Ok(Some(u));
            }
            _ => return err(401, "Invalid or expired API token"),
        }
    }
    let cookie = req
        .header("cookie")
        .split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find(|(k, _)| *k == SESSION_COOKIE)
        .map(|(_, v)| v.trim().to_string())
        .unwrap_or_default();
    if cookie.is_empty() {
        return Ok(None);
    }
    let found = app.query_one(
        "SELECT u.id, u.email, u.name, u.role, u.status, s.id \
         FROM sessions s JOIN users u ON u.id = s.user_id \
         WHERE s.id = ?1 AND s.expires_at > ?2",
        params![sha256_hex(&cookie), now_iso()],
        |row| {
            Ok(User {
                id: row.get(0)?,
                email: row.get(1)?,
                name: row.get(2)?,
                role: row.get(3)?,
                status: row.get(4)?,
                via: "session".into(),
                session_id: row.get(5)?,
                token_id: String::new(),
                scopes: Vec::new(),
            })
        },
    )?;
    Ok(found.filter(|u| u.status == "active"))
}

pub fn check_write_allowed(req: &Req, user: &Option<User>) -> ApiResult<()> {
    let Some(u) = user else { return Ok(()) };
    let write = !matches!(req.method.as_str(), "GET" | "HEAD" | "OPTIONS");
    if u.via == "token" && write {
        let has_publish = u.scopes.iter().any(|s| s == "publish");
        if !has_publish && !(req.method == "DELETE" && req.path == "/api/v1/tokens/current") {
            return err(403, "This token is read-only");
        }
        return Ok(());
    }
    if u.via != "session" || !write {
        return Ok(());
    }
    let mut origin = req.header("origin").to_string();
    if origin.is_empty() && !req.header("referer").is_empty() {
        if let Some((scheme, rest)) = req.header("referer").split_once("://") {
            let host = rest.split('/').next().unwrap_or("");
            origin = format!("{scheme}://{host}");
        }
    }
    let host = if !req.header("x-forwarded-host").is_empty() {
        req.header("x-forwarded-host")
    } else {
        req.header("host")
    };
    let bare = |h: &str| {
        h.to_lowercase()
            .trim_end_matches(":80")
            .trim_end_matches(":443")
            .to_string()
    };
    let origin_host = origin
        .split_once("://")
        .map(|(_, rest)| rest.split('/').next().unwrap_or(""))
        .unwrap_or("");
    if origin_host.is_empty() || bare(origin_host) != bare(host) {
        return err(403, "Cross-site request blocked");
    }
    Ok(())
}

pub fn create_session(app: &App, req: &Req, user_id: &str) -> ApiResult<String> {
    let token = new_token(32);
    let expires = now_millis() + app.cfg.session_days * 86_400_000;
    let mut ua = req.header("user-agent").to_string();
    ua.truncate(300);
    app.exec(
        "INSERT INTO sessions (id, user_id, user_agent, expires_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![sha256_hex(&token), user_id, ua, iso(expires), now_iso()],
    )?;
    let _ = app.exec(
        "UPDATE users SET last_login_at = ?1 WHERE id = ?2",
        params![now_iso(), user_id],
    );
    ensure_username(app, user_id);
    let secure = req
        .header("x-forwarded-proto")
        .eq_ignore_ascii_case("https");
    Ok(format!(
        "{SESSION_COOKIE}={token}; Path=/; Max-Age={}; HttpOnly; SameSite=Lax{}",
        app.cfg.session_days * 86_400,
        if secure { "; Secure" } else { "" }
    ))
}

pub fn public_user(u: &User, auth_source: &str) -> Value {
    json!({
        "id": u.id, "email": u.email, "name": u.name,
        "role": u.role, "authSource": auth_source,
    })
}

pub fn client_ip(req: &Req) -> String {
    let xff = req.header("x-forwarded-for");
    if !xff.is_empty() {
        return xff.split(',').next().unwrap_or("").trim().to_string();
    }
    match req.remote.rfind(':') {
        Some(i) => req.remote[..i].to_string(),
        None => req.remote.clone(),
    }
}

/* ---------- auth routes ---------- */

pub fn auth_methods(_app: &App, _req: &Req) -> ApiResult<Resp> {
    Ok(Resp::json(
        200,
        json!({"password": true, "passwordReset": false, "ldap": null, "oidc": null, "saml": null}),
    ))
}

pub fn login(app: &App, req: &Req) -> ApiResult<Resp> {
    let body = req.json()?;
    let username = body["username"].as_str().unwrap_or("").trim().to_string();
    let password = body["password"].as_str().unwrap_or("").to_string();
    if username.is_empty() || password.is_empty() {
        return err(422, "Invalid request");
    }
    crate::store::store(app)?;
    let name = username.to_lowercase();
    let key = format!("{}|{}", client_ip(req), name);
    app.limiter.check(&key, &name)?;
    let found = app.query_one(
        "SELECT id, email, name, role, status, password_hash FROM users WHERE lower(email) = lower(?1)",
        params![username],
        |row| {
            Ok((
                User {
                    id: row.get(0)?,
                    email: row.get(1)?,
                    name: row.get(2)?,
                    role: row.get(3)?,
                    status: row.get(4)?,
                    via: "session".into(),
                    session_id: String::new(),
                    token_id: String::new(),
                    scopes: Vec::new(),
                },
                row.get::<_, Option<String>>(5)?,
            ))
        },
    )?;
    let ok = match &found {
        Some((u, Some(hash))) if u.status == "active" => verify_password(&password, hash),
        _ => false,
    };
    if !ok {
        app.limiter.fail(&key, &name);
        return err(401, "Wrong username or password");
    }
    let (u, _) = found.unwrap();
    app.limiter.succeed(&key);
    let cookie = create_session(app, req, &u.id)?;
    Ok(Resp::json(200, json!({"user": public_user(&u, "local")})).header("set-cookie", cookie))
}

pub fn logout(app: &App, req: &Req) -> ApiResult<Resp> {
    if let Some(u) = &req.user {
        if !u.session_id.is_empty() {
            let _ = app.exec("DELETE FROM sessions WHERE id = ?1", params![u.session_id]);
        }
    }
    Ok(Resp::json(200, json!({"ok": true})).header(
        "set-cookie",
        format!("{SESSION_COOKIE}=; Path=/; Max-Age=-1; HttpOnly"),
    ))
}

pub fn session(app: &App, req: &Req) -> ApiResult<Resp> {
    let Some(u) = &req.user else {
        return Ok(Resp::json(200, json!({"user": null})));
    };
    let extra = app
        .query_one(
            "SELECT username, team, profile_done_at FROM users WHERE id = ?1",
            params![u.id],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            },
        )?
        .unwrap_or((None, None, None));
    let perms: Vec<&str> = if u.role == "admin" && u.via == "session" {
        PERMISSION_KEYS.to_vec()
    } else {
        Vec::new()
    };
    let mut user = public_user(u, "local");
    user["username"] = json!(extra.0);
    user["team"] = json!(extra.1);
    user["profileComplete"] = json!(extra.2.is_some());
    user["permissions"] = json!(perms);
    user["roles"] = json!([]);
    user["approver"] = json!(false);
    user["console"] = json!(u.role == "admin");
    Ok(Resp::json(200, json!({"user": user})))
}

pub fn me(_app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_user(req)?;
    Ok(Resp::json(200, json!({"user": public_user(&u, "local")})))
}

/* ---------- profile ---------- */

fn suggest_username(email: &str) -> String {
    let base = email.split('@').next().unwrap_or("");
    let mut cleaned: String = base
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    cleaned = cleaned.trim_start_matches(['.', '_', '-']).to_string();
    cleaned.truncate(32);
    if cleaned.len() < 2 {
        format!("user{cleaned}")
    } else {
        cleaned
    }
}

pub fn ensure_username(app: &App, user_id: &str) {
    let found = app
        .query_one(
            "SELECT username, email FROM users WHERE id = ?1",
            params![user_id],
            |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, String>(1)?)),
        )
        .ok()
        .flatten();
    let Some((username, email)) = found else {
        return;
    };
    if username.as_deref().map(|s| !s.is_empty()).unwrap_or(false) {
        return;
    }
    let wanted = suggest_username(&email);
    for i in 0..50 {
        let candidate = if i == 0 {
            wanted.clone()
        } else {
            format!("{}{}", wanted, i + 1)
        };
        let n = app.count(
            "SELECT count(*) FROM users WHERE lower(username) = lower(?1) AND id <> ?2",
            params![candidate, user_id],
        );
        if n == 0 {
            let _ = app.exec(
                "UPDATE users SET username = ?1 WHERE id = ?2 AND (username IS NULL OR username = '')",
                params![candidate, user_id],
            );
            return;
        }
    }
}

pub fn get_profile(app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_user(req)?;
    ensure_username(app, &u.id);
    let row = app
        .query_one(
            "SELECT name, email, username, team, profile_done_at FROM users WHERE id = ?1",
            params![u.id],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            },
        )?
        .ok_or_else(|| HttpError::new(500, "Something went wrong"))?;
    let teams = app
        .query_all(
            "SELECT DISTINCT team FROM users WHERE team IS NOT NULL AND team <> '' ORDER BY lower(team) LIMIT 200",
            params![],
            |row| row.get::<_, String>(0),
        )
        .unwrap_or_default();
    Ok(Resp::json(
        200,
        json!({
            "name": row.0, "email": row.1, "username": row.2, "team": row.3,
            "completed": row.4.is_some(), "teams": teams, "authSource": "local",
        }),
    ))
}

pub fn put_profile(app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_user(req)?;
    if u.via == "token" {
        return err(403, "Change your profile from the store, signed in");
    }
    let body = req.json()?;
    let name = body["name"].as_str().unwrap_or("").trim().to_string();
    let team = body["team"].as_str().unwrap_or("").trim().to_string();
    if name.is_empty() || name.len() > 80 {
        return err(422, "Enter your name");
    }
    if team.is_empty() || team.len() > 80 {
        return err(422, "Enter your team");
    }
    ensure_username(app, &u.id);
    let username = app.query_one(
        "UPDATE users SET name = ?1, team = ?2, profile_done_at = coalesce(profile_done_at, ?3) WHERE id = ?4 RETURNING username",
        params![name, team, now_iso(), u.id],
        |row| row.get::<_, Option<String>>(0),
    )?;
    Ok(Resp::json(
        200,
        json!({"ok": true, "name": name, "username": username.flatten(), "team": team}),
    ))
}

pub fn get_email_pref(app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_user(req)?;
    let updates = app.count(
        "SELECT email_updates FROM users WHERE id = ?1",
        params![u.id],
    );
    Ok(Resp::json(
        200,
        json!({"updates": updates != 0, "available": false}),
    ))
}

pub fn put_email_pref(app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_user(req)?;
    let body = req.json()?;
    let updates = body["updates"].as_bool().unwrap_or(false);
    app.exec(
        "UPDATE users SET email_updates = ?1 WHERE id = ?2",
        params![if updates { 1 } else { 0 }, u.id],
    )?;
    Ok(Resp::json(200, json!({"ok": true, "updates": updates})))
}

pub fn change_password(app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_user(req)?;
    if u.via == "token" {
        return err(403, "Change your password from the store, signed in");
    }
    let body = req.json()?;
    let current = body["current"].as_str().unwrap_or("");
    let next = body["next"].as_str().unwrap_or("");
    if next.len() < 12 {
        return err(422, "Use a password of at least 12 characters");
    }
    let hash = app.query_one(
        "SELECT password_hash FROM users WHERE id = ?1",
        params![u.id],
        |row| row.get::<_, Option<String>>(0),
    )?;
    match hash.flatten() {
        Some(h) if verify_password(current, &h) => {}
        _ => return err(401, "Current password is wrong"),
    }
    let hashed = hash_password(next)?;
    app.exec(
        "UPDATE users SET password_hash = ?1 WHERE id = ?2",
        params![hashed, u.id],
    )?;
    let _ = app.exec(
        "DELETE FROM sessions WHERE user_id = ?1 AND id <> ?2",
        params![u.id, u.session_id],
    );
    Ok(Resp::json(200, json!({"ok": true})))
}

/* ---------- API tokens ---------- */

pub fn list_tokens(app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_user(req)?;
    let items = app.query_all(
        "SELECT id, name, token_prefix, scopes, expires_at, last_used_at, created_at \
         FROM api_tokens WHERE user_id = ?1 ORDER BY created_at DESC",
        params![u.id],
        |row| {
            let scopes: Value =
                serde_json::from_str(&row.get::<_, String>(3)?).unwrap_or(json!([]));
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "name": row.get::<_, String>(1)?,
                "prefix": row.get::<_, String>(2)?,
                "scopes": scopes,
                "expiresAt": row.get::<_, String>(4)?,
                "lastUsedAt": row.get::<_, Option<String>>(5)?,
                "createdAt": row.get::<_, String>(6)?,
            }))
        },
    )?;
    Ok(Resp::json(200, json!({"items": items})))
}

pub fn create_token(app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_user(req)?;
    if u.via == "token" {
        return err(403, "Create tokens from a signed-in browser session");
    }
    let body = req.json()?;
    let name = body["name"].as_str().unwrap_or("").trim().to_string();
    if name.is_empty() || name.len() > 80 {
        return err(422, "Give the token a name");
    }
    let mut scopes: Vec<String> = body["scopes"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    if scopes.is_empty() {
        scopes = vec!["publish".into()];
    }
    for sc in &scopes {
        if !matches!(sc.as_str(), "publish" | "read" | "sandbox") {
            return err(422, "Unknown token scope");
        }
    }
    if u.role == "member" {
        scopes = vec!["read".into()];
    }
    if scopes.iter().any(|s| s == "sandbox") {
        return Err(HttpError::new(
            501,
            "Sandbox tokens are not available in Kofra Lite",
        ));
    }
    let mut days = body["expiresInDays"].as_i64().unwrap_or(0);
    if !(1..=366).contains(&days) {
        days = 90;
    }
    let token = format!("kfr_{}", new_token(30));
    let id = new_uuid();
    let expires = iso(now_millis() + days * 86_400_000);
    app.exec(
        "INSERT INTO api_tokens (id, user_id, name, token_hash, token_prefix, scopes, expires_at, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            id,
            u.id,
            name,
            sha256_hex(&token),
            &token[..10],
            serde_json::to_string(&scopes).unwrap(),
            expires,
            now_iso()
        ],
    )?;
    Ok(Resp::json(
        201,
        json!({"id": id, "token": token, "note": "Copy this token now. It will not be shown again."}),
    ))
}

/* ---------- admin token management ----------
Admins issue tokens for colleagues who publish via the API without an
account of their own. Such a token belongs to the issuing admin and acts
as that admin (publish scope permitting). require_role("admin") already
refuses API tokens, so a colleague's token can never manage tokens. */

pub fn admin_list_tokens(app: &App, req: &Req) -> ApiResult<Resp> {
    require_role(req, "admin")?;
    let items = app.query_all(
        "SELECT t.id, t.name, t.token_prefix, t.scopes, t.expires_at, t.last_used_at, t.created_at, \
                u.id, u.name, u.email, u.role \
         FROM api_tokens t JOIN users u ON u.id = t.user_id \
         ORDER BY t.created_at DESC",
        params![],
        |row| {
            let scopes: Value =
                serde_json::from_str(&row.get::<_, String>(3)?).unwrap_or(json!([]));
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "name": row.get::<_, String>(1)?,
                "prefix": row.get::<_, String>(2)?,
                "scopes": scopes,
                "expiresAt": row.get::<_, String>(4)?,
                "lastUsedAt": row.get::<_, Option<String>>(5)?,
                "createdAt": row.get::<_, String>(6)?,
                "owner": {
                    "id": row.get::<_, String>(7)?,
                    "name": row.get::<_, Option<String>>(8)?,
                    "email": row.get::<_, String>(9)?,
                    "role": row.get::<_, String>(10)?,
                },
            }))
        },
    )?;
    Ok(Resp::json(200, json!({"items": items})))
}

pub fn admin_create_token(app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_role(req, "admin")?;
    let body = req.json()?;
    let name = body["name"].as_str().unwrap_or("").trim().to_string();
    if name.is_empty() || name.len() > 80 {
        return err(422, "Give the token a name");
    }
    let mut scopes: Vec<String> = body["scopes"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    if scopes.is_empty() {
        scopes = vec!["publish".into()];
    }
    for sc in &scopes {
        if !matches!(sc.as_str(), "publish" | "read") {
            return err(422, "Unknown token scope");
        }
    }
    let mut days = body["expiresInDays"].as_i64().unwrap_or(0);
    if !(1..=366).contains(&days) {
        days = 90;
    }
    let token = format!("kfr_{}", new_token(30));
    let id = new_uuid();
    let expires = iso(now_millis() + days * 86_400_000);
    app.exec(
        "INSERT INTO api_tokens (id, user_id, name, token_hash, token_prefix, scopes, expires_at, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            id,
            u.id,
            name,
            sha256_hex(&token),
            &token[..10],
            serde_json::to_string(&scopes).unwrap(),
            expires,
            now_iso()
        ],
    )?;
    Ok(Resp::json(
        201,
        json!({"id": id, "token": token, "note": "Copy this token now. It will not be shown again."}),
    ))
}

pub fn admin_delete_token(app: &App, req: &Req) -> ApiResult<Resp> {
    require_role(req, "admin")?;
    app.exec(
        "DELETE FROM api_tokens WHERE id = ?1",
        params![req.param("id")],
    )?;
    Ok(Resp::json(200, json!({"ok": true})))
}

pub fn delete_current_token(app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_user(req)?;
    if u.via != "token" || u.token_id.is_empty() {
        return err(400, "Send this with the API token to delete");
    }
    app.exec(
        "DELETE FROM api_tokens WHERE id = ?1 AND user_id = ?2",
        params![u.token_id, u.id],
    )?;
    Ok(Resp::json(200, json!({"ok": true})))
}

pub fn delete_token(app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_user(req)?;
    app.exec(
        "DELETE FROM api_tokens WHERE id = ?1 AND user_id = ?2",
        params![req.param("id"), u.id],
    )?;
    Ok(Resp::json(200, json!({"ok": true})))
}
