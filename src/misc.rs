use crate::auth::*;
use crate::server::*;
use crate::store::*;
use crate::util::*;
use rusqlite::params;
use serde_json::{json, Value};

/* ---------- users ---------- */

#[allow(clippy::too_many_arguments)]
fn user_row_json(
    id: String,
    email: String,
    name: Option<String>,
    role: String,
    status: String,
    team: Option<String>,
    created: String,
    last_login: Option<String>,
    has_password: i64,
) -> Value {
    json!({
        "id": id, "email": email, "name": name, "role": role, "status": status,
        "team": team, "createdAt": created, "lastLoginAt": last_login,
        "authSource": if has_password != 0 { "local" } else { "oidc" },
    })
}

const USER_SELECT: &str = "SELECT id, email, name, role, status, team, created_at, last_login_at, \
                           (password_hash IS NOT NULL) FROM users";

fn map_user(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(user_row_json(
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
    ))
}

pub fn list_users(app: &App, req: &Req) -> ApiResult<Resp> {
    require_role(req, "admin")?;
    let items = app.query_all(
        &format!("{USER_SELECT} ORDER BY created_at"),
        params![],
        map_user,
    )?;
    Ok(Resp::json(200, json!({"items": items})))
}

pub fn create_user(app: &App, req: &Req) -> ApiResult<Resp> {
    require_role(req, "admin")?;
    let body = req.json()?;
    let email = body["email"].as_str().unwrap_or("").trim().to_lowercase();
    let name = opt_trimmed(body["name"].as_str());
    let role_in = body["role"].as_str().unwrap_or("");
    let role = if role_in.is_empty() {
        "member"
    } else {
        role_in
    };
    let password = body["password"].as_str().unwrap_or("").to_string();
    if !valid_email(&email) {
        return err(422, "Enter a valid email address");
    }
    if !matches!(role, "admin" | "publisher" | "member") {
        return err(422, "Unknown role");
    }
    if password.len() < 12 {
        return err(422, "Use a password of at least 12 characters");
    }
    if app.count(
        "SELECT count(*) FROM users WHERE email = ?1",
        params![email],
    ) > 0
    {
        return err(409, "Someone already uses that email address");
    }
    let id = new_uuid();
    let hash = hash_password(&password)?;
    app.exec(
        "INSERT INTO users (id, email, name, password_hash, role, status, auth_source, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, 'active', 'local', ?6)",
        params![id, email, name, hash, role, now_iso()],
    )?;
    let created = app.query_one(
        &format!("{USER_SELECT} WHERE id = ?1"),
        params![id],
        map_user,
    )?;
    Ok(Resp::json(201, created.unwrap_or(json!({}))))
}

pub fn patch_user(app: &App, req: &Req) -> ApiResult<Resp> {
    let actor = require_role(req, "admin")?;
    let id = req.param("id").to_string();
    let body = req.json_map()?;
    if (body.contains_key("role") || body.contains_key("status")) && id == actor.id {
        return err(422, "You can't change your own role or disable yourself");
    }
    if let Some(role) = body.get("role").and_then(|v| v.as_str()) {
        if !matches!(role, "admin" | "publisher" | "member") {
            return err(422, "Unknown role");
        }
        app.exec(
            "UPDATE users SET role = ?1 WHERE id = ?2",
            params![role, id],
        )?;
    }
    if let Some(status) = body.get("status").and_then(|v| v.as_str()) {
        if !matches!(status, "active" | "disabled") {
            return err(422, "Unknown status");
        }
        app.exec(
            "UPDATE users SET status = ?1 WHERE id = ?2",
            params![status, id],
        )?;
        if status == "disabled" {
            app.exec("DELETE FROM sessions WHERE user_id = ?1", params![id])?;
        }
    }
    if let Some(team) = body.get("team") {
        app.exec(
            "UPDATE users SET team = ?1 WHERE id = ?2",
            params![opt_trimmed(team.as_str()), id],
        )?;
    }
    Ok(Resp::json(200, json!({"ok": true})))
}

/* ---------- announcements ---------- */

struct Announcement {
    id: String,
    kind: String,
    title: String,
    body: String,
    app_id: Option<String>,
    cta_label: Option<String>,
    cta_url: Option<String>,
    audience: String,
    starts_at: String,
    ends_at: Option<String>,
    created_at: String,
    updated_at: String,
    emailed_at: Option<String>,
    email_recipients: Option<i64>,
}

const ANN_COLS: &str = "id, kind, title, body, app_id, cta_label, cta_url, audience, \
                        starts_at, ends_at, created_at, updated_at, emailed_at, email_recipients";

fn map_ann(row: &rusqlite::Row<'_>) -> rusqlite::Result<Announcement> {
    Ok(Announcement {
        id: row.get(0)?,
        kind: row.get(1)?,
        title: row.get(2)?,
        body: row.get(3)?,
        app_id: row.get(4)?,
        cta_label: row.get(5)?,
        cta_url: row.get(6)?,
        audience: row.get(7)?,
        starts_at: row.get(8)?,
        ends_at: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
        emailed_at: row.get(12)?,
        email_recipients: row.get(13)?,
    })
}

fn announcement_json(app: &App, n: &Announcement, with_stats: bool) -> Value {
    let now = now_iso();
    let status = if n.starts_at > now {
        "scheduled"
    } else if n
        .ends_at
        .as_deref()
        .map(|e| e <= now.as_str())
        .unwrap_or(false)
    {
        "ended"
    } else {
        "live"
    };
    let mut app_json = Value::Null;
    if let Some(app_id) = &n.app_id {
        if let Ok(Some((slug, name, summary, typ, icon_key))) = app.query_one(
            "SELECT slug, name, summary, type, icon_key FROM apps WHERE id = ?1 AND archived_at IS NULL",
            params![app_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            },
        ) {
            let version = app
                .query_one(
                    "SELECT version FROM releases WHERE app_id = ?1 AND state = 'published' ORDER BY published_at DESC LIMIT 1",
                    params![app_id],
                    |row| row.get::<_, Option<String>>(0),
                )
                .ok()
                .flatten()
                .flatten();
            app_json = json!({
                "slug": slug, "name": name, "summary": summary, "type": typ,
                "iconUrl": icon_key.map(|_| format!("/media/icon/{slug}")),
                "version": version,
            });
        }
    }
    let mut out = json!({
        "id": n.id, "kind": n.kind, "title": n.title, "body": n.body,
        "ctaLabel": n.cta_label, "ctaUrl": n.cta_url,
        "audience": n.audience, "startsAt": n.starts_at, "endsAt": n.ends_at,
        "createdAt": n.created_at, "updatedAt": n.updated_at,
        "emailedAt": n.emailed_at, "app": app_json, "status": status,
        "emailRecipients": n.email_recipients,
    });
    if with_stats {
        out["reads"] = json!(app.count(
            "SELECT count(*) FROM announcement_reads WHERE announcement_id = ?1",
            params![n.id],
        ));
        let created_by = app
            .query_one(
                "SELECT coalesce(u.name, u.email) FROM announcements a JOIN users u ON u.id = a.created_by WHERE a.id = ?1",
                params![n.id],
                |row| row.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten()
            .flatten();
        out["createdBy"] = json!(created_by);
    }
    out
}

pub fn current_announcements(app: &App, req: &Req) -> ApiResult<Resp> {
    let st = match store(app) {
        Ok(st) => st,
        Err(_) => return Ok(Resp::json(200, json!({"items": []}))),
    };
    if req.user.is_none() && st.require_sign_in() {
        return err(401, "Sign in required");
    }
    let allowed: &[&str] = match req.user.as_ref().map(|u| u.role.as_str()) {
        Some("admin") => &["everyone", "publishers", "admins"],
        Some("publisher") => &["everyone", "publishers"],
        _ => &["everyone"],
    };
    let now = now_iso();
    let all = app.query_all(
        &format!("SELECT {ANN_COLS} FROM announcements WHERE starts_at <= ?1 AND (ends_at IS NULL OR ends_at > ?2) ORDER BY (kind = 'important') DESC, starts_at DESC"),
        params![now, now],
        map_ann,
    )?;
    let mut items = Vec::new();
    for n in all {
        if !allowed.contains(&n.audience.as_str()) {
            continue;
        }
        if let Some(u) = &req.user {
            if app.count(
                "SELECT count(*) FROM announcement_reads WHERE announcement_id = ?1 AND user_id = ?2",
                params![n.id, u.id],
            ) > 0
            {
                continue;
            }
        }
        items.push(announcement_json(app, &n, false));
        if items.len() >= 5 {
            break;
        }
    }
    Ok(Resp::json(200, json!({"items": items})))
}

pub fn read_announcement(app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_user(req)?;
    if app.count(
        "SELECT count(*) FROM announcements WHERE id = ?1",
        params![req.param("id")],
    ) == 0
    {
        return err(404, "Announcement not found");
    }
    app.exec(
        "INSERT OR IGNORE INTO announcement_reads (announcement_id, user_id) VALUES (?1, ?2)",
        params![req.param("id"), u.id],
    )?;
    Ok(Resp::bytes(204, "text/plain", Vec::new()))
}

pub fn list_announcements(app: &App, req: &Req) -> ApiResult<Resp> {
    require_role(req, "admin")?;
    let all = app.query_all(
        &format!("SELECT {ANN_COLS} FROM announcements ORDER BY starts_at DESC"),
        params![],
        map_ann,
    )?;
    let items: Vec<Value> = all
        .iter()
        .map(|n| announcement_json(app, n, true))
        .collect();
    let everyone = app.count(
        "SELECT count(*) FROM users WHERE status = 'active'",
        params![],
    );
    let publishers = app.count(
        "SELECT count(*) FROM users WHERE status = 'active' AND role IN ('publisher','admin')",
        params![],
    );
    let admins = app.count(
        "SELECT count(*) FROM users WHERE status = 'active' AND role = 'admin'",
        params![],
    );
    Ok(Resp::json(
        200,
        json!({"items": items, "people": {"everyone": everyone, "publishers": publishers, "admins": admins}}),
    ))
}

fn announcement_app_id(app: &App, slug: Option<&str>) -> ApiResult<Option<String>> {
    match slug {
        None | Some("") => Ok(None),
        Some(slug) => {
            let id = app.query_one(
                "SELECT id FROM apps WHERE slug = ?1 AND archived_at IS NULL",
                params![slug],
                |row| row.get::<_, String>(0),
            )?;
            match id {
                Some(id) => Ok(Some(id)),
                None => err(422, format!("No app with the short name {slug:?}")),
            }
        }
    }
}

fn normalize_time(v: &str) -> ApiResult<String> {
    match parse_rfc3339(v) {
        Some(ms) => Ok(iso(ms)),
        None => err(422, "Invalid date"),
    }
}

pub fn create_announcement(app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_role(req, "admin")?;
    let body = req.json()?;
    if body["email"].as_bool().unwrap_or(false) {
        return err(409, "Email isn't set up in Kofra Lite");
    }
    let kind = body["kind"].as_str().unwrap_or("news").to_string();
    let title = body["title"].as_str().unwrap_or("").trim().to_string();
    let text = body["body"].as_str().unwrap_or("").to_string();
    let audience = body["audience"].as_str().unwrap_or("everyone").to_string();
    if title.is_empty() || title.len() > 120 {
        return err(422, "Give the announcement a title");
    }
    if !matches!(kind.as_str(), "news" | "update" | "important") {
        return err(422, "Unknown announcement kind");
    }
    if !matches!(audience.as_str(), "everyone" | "publishers" | "admins") {
        return err(422, "Unknown audience");
    }
    let mut starts = now_iso();
    if let Some(v) = body["startsAt"].as_str() {
        if !v.is_empty() {
            starts = normalize_time(v)?;
        }
    }
    let mut ends: Option<String> = None;
    if let Some(v) = body["endsAt"].as_str() {
        if !v.is_empty() {
            let e = normalize_time(v)?;
            if e <= starts {
                return err(422, "The end must be after the start");
            }
            ends = Some(e);
        }
    }
    let cta_label = opt_trimmed(body["ctaLabel"].as_str());
    let cta_url = opt_trimmed(body["ctaUrl"].as_str());
    if cta_label.is_some() != cta_url.is_some() {
        return err(422, "A button needs both a label and a link");
    }
    let app_id = announcement_app_id(app, body["app"].as_str())?;
    let id = new_uuid();
    app.exec(
        "INSERT INTO announcements (id, kind, title, body, app_id, cta_label, cta_url, audience, \
                                    starts_at, ends_at, created_by, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            id,
            kind,
            title,
            text,
            app_id,
            cta_label,
            cta_url,
            audience,
            starts,
            ends,
            u.id,
            now_iso(),
            now_iso()
        ],
    )?;
    let _ = app.exec(
        "INSERT OR IGNORE INTO announcement_reads (announcement_id, user_id) VALUES (?1, ?2)",
        params![id, u.id],
    );
    Ok(Resp::json(201, json!({"id": id})))
}

pub fn patch_announcement(app: &App, req: &Req) -> ApiResult<Resp> {
    require_role(req, "admin")?;
    let mut n = app
        .query_one(
            &format!("SELECT {ANN_COLS} FROM announcements WHERE id = ?1"),
            params![req.param("id")],
            map_ann,
        )?
        .ok_or_else(|| HttpError::new(404, "Announcement not found"))?;
    let body = req.json()?;
    if let Some(v) = body["kind"].as_str() {
        n.kind = v.to_string();
    }
    if let Some(v) = body["title"].as_str() {
        n.title = v.trim().to_string();
    }
    if let Some(v) = body["body"].as_str() {
        n.body = v.to_string();
    }
    if let Some(v) = body["audience"].as_str() {
        n.audience = v.to_string();
    }
    if body.get("ctaLabel").map(|v| v.is_string()).unwrap_or(false) {
        n.cta_label = opt_trimmed(body["ctaLabel"].as_str());
    }
    if body.get("ctaUrl").map(|v| v.is_string()).unwrap_or(false) {
        n.cta_url = opt_trimmed(body["ctaUrl"].as_str());
    }
    if n.cta_label.is_some() != n.cta_url.is_some() {
        return err(422, "A button needs both a label and a link");
    }
    if let Some(v) = body["startsAt"].as_str() {
        n.starts_at = if v.is_empty() {
            now_iso()
        } else {
            normalize_time(v)?
        };
    }
    if let Some(v) = body["endsAt"].as_str() {
        n.ends_at = if v.is_empty() {
            None
        } else {
            Some(normalize_time(v)?)
        };
    }
    if n.ends_at
        .as_deref()
        .map(|e| e <= n.starts_at.as_str())
        .unwrap_or(false)
    {
        return err(422, "The end must be after the start");
    }
    let app_id = if body.get("app").map(|v| v.is_string()).unwrap_or(false) {
        announcement_app_id(app, body["app"].as_str())?
    } else {
        n.app_id.clone()
    };
    app.exec(
        "UPDATE announcements SET kind = ?1, title = ?2, body = ?3, app_id = ?4, cta_label = ?5, \
         cta_url = ?6, audience = ?7, starts_at = ?8, ends_at = ?9, updated_at = ?10 WHERE id = ?11",
        params![
            n.kind, n.title, n.body, app_id, n.cta_label, n.cta_url, n.audience,
            n.starts_at, n.ends_at, now_iso(), n.id
        ],
    )?;
    Ok(Resp::json(200, json!({"ok": true})))
}

pub fn delete_announcement(app: &App, req: &Req) -> ApiResult<Resp> {
    require_role(req, "admin")?;
    app.exec(
        "DELETE FROM announcements WHERE id = ?1",
        params![req.param("id")],
    )?;
    Ok(Resp::json(200, json!({"ok": true})))
}

/* ---------- stats ---------- */

fn stats_range(range: &str) -> (&'static str, i64, &'static str) {
    match range {
        "90d" => ("90d", 90, "day"),
        "1y" => ("1y", 364, "week"),
        _ => ("30d", 30, "day"),
    }
}

pub fn stats(app: &App, req: &Req) -> ApiResult<Resp> {
    require_role(req, "admin")?;
    let (range, days, step) = stats_range(req.query_get("range"));
    let since = iso(now_millis() - days * 86_400_000);
    let downloads = app.count("SELECT count(*) FROM downloads", params![]);
    let downloads30 = app.count(
        "SELECT count(*) FROM downloads WHERE at > ?1",
        params![iso(now_millis() - 30 * 86_400_000)],
    );
    let in_range = app.count(
        "SELECT count(*) FROM downloads WHERE at >= ?1",
        params![since],
    );
    let apps = app.count(
        "SELECT count(*) FROM apps WHERE archived_at IS NULL",
        params![],
    );
    let releases = app.count(
        "SELECT count(*) FROM releases WHERE state = 'published'",
        params![],
    );
    let users = app.count(
        "SELECT count(*) FROM users WHERE status = 'active'",
        params![],
    );
    let buckets = if step == "week" { 52 } else { days };
    let mut daily = Vec::new();
    for i in (0..buckets).rev() {
        let (start, end) = if step == "week" {
            let end = now_millis() - i * 7 * 86_400_000;
            (end - 7 * 86_400_000, end)
        } else {
            let day = now_millis() - i * 86_400_000;
            let start = day.div_euclid(86_400_000) * 86_400_000;
            (start, start + 86_400_000)
        };
        let n = app.count(
            "SELECT count(*) FROM downloads WHERE at >= ?1 AND at < ?2",
            params![iso(start), iso(end)],
        );
        daily.push(json!({"day": date_string(start), "n": n}));
    }
    let by_os = app
        .query_all(
            "SELECT coalesce(os, 'any'), count(*) FROM downloads WHERE at >= ?1 GROUP BY os ORDER BY count(*) DESC",
            params![since],
            |row| {
                Ok(json!({
                    "os": row.get::<_, String>(0)?,
                    "downloads": row.get::<_, i64>(1)?,
                }))
            },
        )
        .unwrap_or_default();
    let top_apps = app
        .query_all(
            "SELECT a.slug, a.name, count(d.id) AS n FROM apps a \
             LEFT JOIN downloads d ON d.app_id = a.id AND d.at >= ?1 \
             WHERE a.archived_at IS NULL GROUP BY a.id ORDER BY n DESC, a.name LIMIT 10",
            params![since],
            |row| {
                Ok(json!({
                    "slug": row.get::<_, String>(0)?,
                    "name": row.get::<_, String>(1)?,
                    "downloads": row.get::<_, i64>(2)?,
                }))
            },
        )
        .unwrap_or_default();
    Ok(Resp::json(
        200,
        json!({
            "range": range, "step": step,
            "totals": {
                "downloads": downloads, "downloads30d": downloads30,
                "downloadsInRange": in_range, "apps": apps, "releases": releases,
                "users": users, "pendingReview": 0,
            },
            "daily": daily, "byOs": by_os, "topApps": top_apps,
        }),
    ))
}

pub fn stats_csv(app: &App, req: &Req) -> ApiResult<Resp> {
    require_role(req, "admin")?;
    let (range, days, _) = stats_range(req.query_get("range"));
    let since = iso(now_millis() - days * 86_400_000);
    let rows = app
        .query_all(
            "SELECT substr(d.at,1,10), a.slug, count(*) FROM downloads d JOIN apps a ON a.id = d.app_id \
             WHERE d.at >= ?1 GROUP BY substr(d.at,1,10), a.slug ORDER BY 1, 2",
            params![since],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        )
        .unwrap_or_default();
    let mut out = String::from("day,app,downloads\n");
    for (day, slug, n) in rows {
        out.push_str(&format!("{},{},{}\n", csv_field(&day), csv_field(&slug), n));
    }
    Ok(
        Resp::bytes(200, "text/csv; charset=utf-8", out.into_bytes()).header(
            "content-disposition",
            format!("attachment; filename=\"kofra-stats-{range}.csv\""),
        ),
    )
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}
