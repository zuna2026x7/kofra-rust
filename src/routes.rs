use crate::auth;
use crate::catalogue;
use crate::files::*;
use crate::misc;
use crate::server::*;
use crate::store;
use crate::theme;
use crate::util::*;
use rusqlite::params;
use serde_json::json;
use std::collections::HashMap;
use std::io::Read;

fn not_implemented() -> HttpError {
    HttpError::with_detail(
        501,
        "Not available in Kofra Lite",
        "This enterprise feature was cut from the lightweight core version.",
    )
}

fn seg(path: &str) -> Vec<&str> {
    path.split('/').filter(|s| !s.is_empty()).collect()
}

fn prepare(app: &App, req: &mut Req) -> ApiResult<()> {
    let user = auth::resolve_user(app, req)?;
    auth::check_write_allowed(req, &user)?;
    req.user = user;
    Ok(())
}

pub fn dispatch(app: &App, req: &mut Req) -> Resp {
    match prepare(app, req).and_then(|_| route(app, req)) {
        Ok(r) => r,
        Err(e) => problem(&e),
    }
}

fn route(app: &App, req: &mut Req) -> ApiResult<Resp> {
    let m = req.method.as_str();
    let path = req.path.clone();
    let p = seg(&path);
    macro_rules! p {
        ($i:expr) => {
            p.get($i).copied().unwrap_or("")
        };
    }
    match (m, p.len()) {
        ("GET", 1) if p[0] == "healthz" => {
            return Ok(Resp::json(200, json!({"ok": true, "database": "sqlite"})))
        }
        ("GET", 2) if p == ["brand", "logo"] => return store::brand_logo(app, req),
        ("GET", 1) if p[0] == "theme.css" => return theme::theme_css(app, req),
        _ => {}
    }
    if p.first() == Some(&"media") {
        match (m, p.len(), p!(1)) {
            ("GET", 3, "banner") => {
                req.params.insert("file".into(), p[2].into());
                return store::serve_banner(app, req);
            }
            ("GET", 3, "icon") => {
                req.params.insert("slug".into(), p[2].into());
                return catalogue::serve_icon(app, req);
            }
            ("GET", 3, "screenshot") => {
                req.params.insert("id".into(), p[2].into());
                return catalogue::serve_screenshot(app, req);
            }
            _ => return err(404, format!("No route for {m} {path}")),
        }
    }
    if p.first() == Some(&"download") && m == "GET" && (p.len() == 2 || p.len() == 3) {
        req.params.insert("id".into(), p[1].into());
        return catalogue::download(app, req);
    }
    if p.first() == Some(&"api") {
        return api_route(app, req, &p);
    }
    if m == "GET" {
        return web_route(app, req, &path, &p);
    }
    err(404, format!("No route for {m} {path}"))
}

fn api_route(app: &App, req: &mut Req, p: &[&str]) -> ApiResult<Resp> {
    let m = req.method.clone();
    if p.len() < 3 || p[1] != "v1" {
        return Err(not_implemented());
    }
    let rest = &p[2..];
    let r = |i: usize| rest.get(i).copied().unwrap_or("");
    // Benign empty reads for cut features (Go parity).
    if m == "GET" {
        match rest {
            ["ai", "settings"] | ["admin", "smtp"] => {
                return Ok(Resp::json(200, serde_json::Value::Null))
            }
            ["roles"] | ["teams"] => return Ok(Resp::json(200, json!({"items": []}))),
            ["access-requests"] | ["developer-requests"] => {
                return Ok(Resp::json(200, json!({"items": [], "pending": 0})))
            }
            // The admin Settings page mounts the developer-application form;
            // without this empty read the whole page fails to load.
            ["developer-requests", "form"] => {
                return Ok(Resp::json(200, json!({"fields": [], "defaults": []})))
            }
            ["approvals", "summary"] => return Ok(Resp::json(200, json!({"waiting": 0}))),
            ["approval-flows", "preview"] => return Ok(Resp::json(200, json!({"review": false}))),
            ["source", "options"] => {
                return Ok(Resp::json(
                    200,
                    json!({"required": false, "zip": false, "gitlab": null, "svn": null,
                           "scanning": {"on": false}}),
                ))
            }
            ["admin", "update"] => {
                auth::require_role(req, "admin")?;
                return Ok(Resp::json(
                    200,
                    json!({"current": "lite", "latest": null, "available": false,
                           "canApply": false, "method": "manual", "status": null,
                           "checkedAt": now_iso()}),
                ));
            }
            ["apps", _, "rollout-teams"] | ["apps", _, "access"] => {
                return Ok(Resp::json(200, json!({"items": []})))
            }
            ["apps", _, "access-requests", "mine"] => {
                return Ok(Resp::json(200, serde_json::Value::Null))
            }
            _ => {}
        }
    }
    let param = |req: &mut Req, k: &str, v: &str| {
        req.params.insert(k.into(), v.into());
    };
    match (m.as_str(), rest) {
        ("GET", ["setup", "status"]) => store::setup_status(app, req),
        ("POST", ["setup"]) => store::setup(app, req),
        ("GET", ["store"]) => store::get_store(app, req),
        ("GET", ["store", "settings"]) => store::store_settings(app, req),
        ("PATCH", ["store"]) => store::patch_store(app, req),
        ("DELETE", ["store", "logo"]) => store::delete_logo(app, req),
        ("POST", ["theme", "preview"]) => theme::theme_preview(app, req),
        ("GET", ["theme", "presets"]) => theme::theme_presets(app, req),
        ("GET", ["home"]) => store::home(app, req),
        ("PUT", ["store", "home"]) => store::put_home(app, req),
        ("GET", ["auth", "methods"]) => auth::auth_methods(app, req),
        ("POST", ["auth", "login"]) => auth::login(app, req),
        ("POST", ["auth", "logout"]) => auth::logout(app, req),
        ("GET", ["auth", "session"]) => auth::session(app, req),
        ("GET", ["me"]) => auth::me(app, req),
        ("GET", ["me", "profile"]) => auth::get_profile(app, req),
        ("PUT", ["me", "profile"]) => auth::put_profile(app, req),
        ("GET", ["me", "email"]) => auth::get_email_pref(app, req),
        ("PUT", ["me", "email"]) => auth::put_email_pref(app, req),
        ("POST", ["me", "password"]) => auth::change_password(app, req),
        ("GET", ["tokens"]) => auth::list_tokens(app, req),
        ("POST", ["tokens"]) => auth::create_token(app, req),
        ("DELETE", ["tokens", "current"]) => auth::delete_current_token(app, req),
        ("DELETE", ["tokens", id]) => {
            param(req, "id", id);
            auth::delete_token(app, req)
        }
        ("GET", ["admin", "tokens"]) => auth::admin_list_tokens(app, req),
        ("POST", ["admin", "tokens"]) => auth::admin_create_token(app, req),
        ("DELETE", ["admin", "tokens", id]) => {
            param(req, "id", id);
            auth::admin_delete_token(app, req)
        }
        ("GET", ["categories"]) => catalogue::list_categories(app, req),
        ("GET", ["apps"]) => catalogue::list_apps(app, req),
        ("POST", ["apps"]) => catalogue::create_app(app, req),
        ("GET", ["apps", slug]) => {
            param(req, "slug", slug);
            catalogue::get_app(app, req)
        }
        ("PATCH", ["apps", slug]) => {
            param(req, "slug", slug);
            catalogue::patch_app(app, req)
        }
        ("DELETE", ["apps", slug]) => {
            param(req, "slug", slug);
            catalogue::delete_app(app, req)
        }
        ("PUT", ["apps", slug, "promote"]) => {
            param(req, "slug", slug);
            catalogue::promote_app(app, req)
        }
        ("DELETE", ["apps", slug, "promote"]) => {
            param(req, "slug", slug);
            catalogue::unpromote_app(app, req)
        }
        ("DELETE", ["apps", slug, "screenshots", id]) => {
            param(req, "slug", slug);
            param(req, "id", id);
            catalogue::delete_screenshot(app, req)
        }
        ("GET", ["apps", slug, "reviews"]) => {
            param(req, "slug", slug);
            catalogue::list_reviews(app, req)
        }
        ("PUT", ["apps", slug, "review"]) => {
            param(req, "slug", slug);
            catalogue::put_review(app, req)
        }
        ("DELETE", ["apps", slug, "review"]) => {
            param(req, "slug", slug);
            catalogue::delete_my_review(app, req)
        }
        ("DELETE", ["reviews", id]) => {
            param(req, "id", id);
            catalogue::delete_review(app, req)
        }
        ("PUT", ["apps", slug, "like"]) => {
            param(req, "slug", slug);
            catalogue::like_app(app, req)
        }
        ("DELETE", ["apps", slug, "like"]) => {
            param(req, "slug", slug);
            catalogue::unlike_app(app, req)
        }
        ("POST", ["releases", id, "yank"]) => {
            param(req, "id", id);
            catalogue::yank_release(app, req)
        }
        ("POST", ["releases", id, "restore"]) => {
            param(req, "id", id);
            catalogue::restore_release(app, req)
        }
        ("DELETE", ["releases", id]) => {
            param(req, "id", id);
            catalogue::delete_release(app, req)
        }
        ("POST", ["apps", slug, "rollback"]) => {
            param(req, "slug", slug);
            catalogue::rollback_app(app, req)
        }
        ("GET", ["users"]) => misc::list_users(app, req),
        ("POST", ["users"]) => misc::create_user(app, req),
        ("PATCH", ["users", id]) => {
            param(req, "id", id);
            misc::patch_user(app, req)
        }
        ("GET", ["announcements", "current"]) => misc::current_announcements(app, req),
        ("POST", ["announcements", id, "read"]) => {
            param(req, "id", id);
            misc::read_announcement(app, req)
        }
        ("GET", ["announcements"]) => misc::list_announcements(app, req),
        ("POST", ["announcements"]) => misc::create_announcement(app, req),
        ("PATCH", ["announcements", id]) => {
            param(req, "id", id);
            misc::patch_announcement(app, req)
        }
        ("DELETE", ["announcements", id]) => {
            param(req, "id", id);
            misc::delete_announcement(app, req)
        }
        ("GET", ["stats"]) => misc::stats(app, req),
        ("GET", ["stats.csv"]) => misc::stats_csv(app, req),
        _ => {
            let _ = r(0);
            Err(not_implemented())
        }
    }
}

/* ---------- web UI ---------- */

const SHELL_ROUTES: &[&str] = &[
    "/",
    "/browse",
    "/top",
    "/new",
    "/updates",
    "/downloads",
    "/desktop",
    "/installed",
    "/my-apps",
    "/guides/vscode",
    "/guides/chrome",
    "/account",
    "/connect",
    "/publish",
];
const CONSOLE_ROUTES: &[&str] = &[
    "/console",
    "/console/apps",
    "/console/people",
    "/console/settings",
    "/console/announcements",
    "/console/tokens",
];

/// Enterprise pages removed from this edition; old links redirect instead of 404ing.
const REMOVED_CONSOLE: &[&str] = &[
    "/console/review",
    "/console/roles",
    "/console/flows",
    "/console/developers",
    "/console/teams",
    "/console/access-requests",
    "/console/code-scanning",
    "/console/server",
    "/console/audit",
];
const REMOVED_STORE: &[&str] = &["/access-requests", "/developer-access"];
const REMOVED_SETUP: &[&str] = &["/setup/server"];

fn web_route(_app: &App, req: &mut Req, path: &str, p: &[&str]) -> ApiResult<Resp> {
    if REMOVED_CONSOLE.contains(&path) {
        return Ok(
            Resp::bytes(302, "text/html; charset=utf-8", Vec::new()).header("location", "/console")
        );
    }
    if REMOVED_SETUP.contains(&path) {
        return Ok(
            Resp::bytes(302, "text/html; charset=utf-8", Vec::new()).header("location", "/setup")
        );
    }
    if REMOVED_STORE.contains(&path) || matches!(p, ["insights", _]) {
        return Ok(Resp::bytes(302, "text/html; charset=utf-8", Vec::new()).header("location", "/"));
    }
    if SHELL_ROUTES.contains(&path)
        || matches!(
            p,
            ["category", _] | ["group", _] | ["apps", _] | ["manage", _]
        )
    {
        return serve_web(req, "app.html", "no-cache");
    }
    if CONSOLE_ROUTES.contains(&path) {
        match &req.user {
            None => {
                return Ok(Resp::bytes(302, "text/html; charset=utf-8", Vec::new())
                    .header("location", format!("/login?next={}", query_escape(path))))
            }
            Some(u) if u.role != "admin" => {
                return Ok(Resp::bytes(302, "text/html; charset=utf-8", Vec::new())
                    .header("location", "/"))
            }
            _ => {
                return serve_web(req, "app.html", "private, no-cache")
                    .map(|r| r.header("vary", "cookie"))
            }
        }
    }
    match path {
        "/login" => return serve_web(req, "login.html", "no-cache"),
        "/forgot-password" | "/reset-password" => return serve_web(req, "reset.html", "no-cache"),
        "/setup" => return serve_web(req, "setup.html", "no-cache"),
        _ => {}
    }
    if p.first() == Some(&"assets") && p.len() >= 2 {
        let file = p[1..].join("/");
        if file.contains("..") {
            return err(404, "Not found");
        }
        let cache = if file.starts_with("fonts/") {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        let mut resp = serve_web(req, &file, cache)?;
        if file.starts_with("sdk/") {
            resp.headers
                .push(("access-control-allow-origin".into(), "*".into()));
        }
        return Ok(resp);
    }
    err(404, "Not found")
}

fn serve_web(req: &Req, name: &str, cache: &str) -> ApiResult<Resp> {
    let file = WEB
        .get_file(name)
        .ok_or_else(|| HttpError::new(404, "Not found"))?;
    let data = file.contents();
    use sha2::Digest;
    let etag = format!(
        "W/\"{:x}-{}\"",
        data.len(),
        hex(&sha2::Sha256::digest(data))
    );
    if req.header("if-none-match") == etag {
        return Ok(Resp::bytes(304, "text/plain", Vec::new())
            .header("cache-control", cache)
            .header("etag", etag));
    }
    let ct = if name.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if name.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if name.ends_with(".js") {
        "text/javascript; charset=utf-8"
    } else if name.ends_with(".svg") {
        "image/svg+xml"
    } else if name.ends_with(".woff2") {
        "font/woff2"
    } else if name.ends_with(".png") {
        "image/png"
    } else if name.ends_with(".json") {
        "application/json"
    } else {
        "application/octet-stream"
    };
    Ok(Resp::bytes(200, ct, data.to_vec())
        .header("cache-control", cache)
        .header("etag", etag))
}

/* ---------- multipart dispatch (streaming uploads) ---------- */

pub fn dispatch_multipart(app: &App, req: &mut Req, request: &mut tiny_http::Request) -> Resp {
    let result = (|| -> ApiResult<Resp> {
        prepare(app, req)?;
        let ct = req.header("content-type").to_string();
        let mut mp = Multipart::new(request.as_reader(), &ct)
            .ok_or_else(|| HttpError::new(422, "Invalid request"))?;
        multipart_route(app, req, &mut mp)
    })();
    match result {
        Ok(r) => r,
        Err(e) => problem(&e),
    }
}

#[allow(clippy::type_complexity)]
fn read_fields_and_first_file<R: Read>(
    mp: &mut Multipart<R>,
    file_limit: u64,
) -> ApiResult<(HashMap<String, String>, Option<Vec<u8>>)> {
    let mut fields = HashMap::new();
    let mut image = None;
    while let Some(part) = mp.next_part()? {
        if part.filename.is_some() {
            if image.is_none() {
                image = Some(mp.read_part_bytes(file_limit)?);
            } else {
                mp.skip_part()?;
            }
        } else {
            let v = mp.read_part_bytes(10_001)?;
            fields.insert(part.name, String::from_utf8_lossy(&v).into_owned());
        }
    }
    Ok((fields, image))
}

fn multipart_route<R: Read>(app: &App, req: &mut Req, mp: &mut Multipart<R>) -> ApiResult<Resp> {
    let path = req.path.clone();
    let p = seg(&path);
    if req.method != "POST" {
        return Err(not_implemented());
    }
    match p.as_slice() {
        ["api", "v1", "store", "logo"] => {
            auth::require_role(req, "admin")?;
            let (fields, image) = read_fields_and_first_file(mp, 512 * 1024 + 1)?;
            store::apply_logo(app, req, &fields, image)
        }
        ["api", "v1", "store", "banner-image"] => {
            auth::require_role(req, "admin")?;
            let (stored, ct) = store::receive_image(app, mp)?;
            Ok(store::banner_image_result(&stored, &ct))
        }
        ["api", "v1", "apps", slug, "icon"] => {
            let a = catalogue::load_app(app, slug)?;
            catalogue::require_manage(req, &a)?;
            let (stored, ct) = store::receive_image(app, mp)?;
            catalogue::apply_icon(app, &a, &stored, &ct)
        }
        ["api", "v1", "apps", slug, "screenshots"] => {
            let a = catalogue::load_app(app, slug)?;
            catalogue::require_manage(req, &a)?;
            upload_screenshots(app, &a, mp)
        }
        ["api", "v1", "apps", slug, "releases"] => {
            let a = catalogue::load_app(app, slug)?;
            let u = catalogue::require_manage(req, &a)?;
            let st = store::store(app)?;
            upload_release(app, req, &a, &u, st.max_upload_bytes(), mp)
        }
        _ => {
            if p.first() == Some(&"api") {
                Err(not_implemented())
            } else {
                err(404, format!("No route for POST {path}"))
            }
        }
    }
}

fn upload_screenshots<R: Read>(
    app: &App,
    a: &catalogue::AppRow,
    mp: &mut Multipart<R>,
) -> ApiResult<Resp> {
    let existing = app.count(
        "SELECT count(*) FROM screenshots WHERE app_id = ?1",
        params![a.id],
    );
    let mut items = Vec::new();
    let mut caption = String::new();
    while let Some(part) = mp.next_part()? {
        if part.filename.is_none() {
            let v = mp.read_part_bytes(10_001)?;
            if part.name == "caption" {
                caption = String::from_utf8_lossy(&v).trim().to_string();
            }
            continue;
        }
        if existing + items.len() as i64 >= 12 {
            return err(422, "An app can have at most 12 screenshots");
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
        let id = new_uuid();
        app.exec(
            "INSERT INTO screenshots (id, app_id, storage_key, content_type, caption, position, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id,
                a.id,
                stored.key,
                ct,
                if caption.is_empty() { None } else { Some(caption.clone()) },
                existing + items.len() as i64,
                now_iso()
            ],
        )?;
        items.push(json!({"id": id, "url": format!("/media/screenshot/{id}")}));
    }
    if items.is_empty() {
        return err(422, "Attach an image");
    }
    Ok(Resp::json(201, json!({"items": items})))
}

fn upload_release<R: Read>(
    app: &App,
    req: &Req,
    a: &catalogue::AppRow,
    u: &User,
    max_upload: i64,
    mp: &mut Multipart<R>,
) -> ApiResult<Resp> {
    let mut fields: HashMap<String, String> = HashMap::new();
    let mut files: Vec<catalogue::PendingFile> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    while let Some(part) = mp.next_part()? {
        match &part.filename {
            None => {
                let v = mp.read_part_bytes(10_001)?;
                fields.insert(part.name, String::from_utf8_lossy(&v).into_owned());
            }
            Some(filename) => {
                if part.name == "sourceArchive" || part.name == "sbom" {
                    mp.skip_part()?;
                    continue;
                }
                let safe = catalogue::safe_name(filename);
                if seen.contains(&safe) {
                    return err(422, format!("Two files are both named {safe:?}"));
                }
                seen.push(safe.clone());
                let ct = if part.content_type.is_empty() {
                    "application/octet-stream".to_string()
                } else {
                    part.content_type.clone()
                };
                let mut reader = PartReader::new(mp);
                let stored = store_stream(app, &mut reader, max_upload)?;
                files.push(catalogue::PendingFile {
                    stored,
                    file_name: safe,
                    content_type: ct,
                });
            }
        }
    }
    catalogue::finish_release(app, req, a, u, &fields, files)
}
