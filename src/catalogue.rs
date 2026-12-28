use crate::auth::*;
use crate::files::*;
use crate::server::*;
use crate::store::*;
use crate::util::*;
use rusqlite::params;
use serde_json::{json, Value};
use std::collections::HashMap;

/* ---------- platform detection (ported from upstream detect.ts) ---------- */

pub fn detect_os(file_name: &str) -> &'static str {
    let n = file_name.to_lowercase();
    for (exts, os) in [
        (
            &[".msi", ".msix", ".msixbundle", ".appx", ".exe"][..],
            "windows",
        ),
        (
            &[".deb", ".rpm", ".appimage", ".snap", ".flatpak"][..],
            "linux",
        ),
        (&[".dmg", ".pkg"][..], "macos"),
        (&[".apk", ".aab"][..], "android"),
        (&[".ipa"][..], "ios"),
        (
            &[".bin", ".hex", ".img", ".elf", ".uf2", ".fw", ".dfu"][..],
            "firmware",
        ),
    ] {
        if exts.iter().any(|e| n.ends_with(e)) {
            return os;
        }
    }
    let has_token = |tokens: &[&str]| {
        tokens.iter().any(|t| {
            n.match_indices(t).any(|(i, _)| {
                n[i + t.len()..]
                    .chars()
                    .next()
                    .map(|c| matches!(c, '-' | '_' | '.'))
                    .unwrap_or(false)
            })
        })
    };
    if has_token(&["windows", "win32", "win64", "win"]) {
        return "windows";
    }
    if has_token(&["macos", "mac", "darwin", "osx"]) {
        return "macos";
    }
    if has_token(&["linux"]) {
        return "linux";
    }
    if n.ends_with(".whl") && n.contains("win") {
        return "windows";
    }
    if n.ends_with(".whl") && n.contains("macosx") {
        return "macos";
    }
    if n.ends_with(".whl") && n.contains("linux") {
        return "linux";
    }
    "any"
}

pub fn detect_arch(file_name: &str) -> &'static str {
    let n = file_name.to_lowercase();
    if n.contains("arm64") || n.contains("aarch64") {
        return "arm64";
    }
    if n.contains("armv7") || n.contains("armhf") || n.contains("arm32") {
        return "armv7";
    }
    if n.contains("x86_64") || n.contains("amd64") || n.contains("x64") || n.contains("win64") {
        return "x64";
    }
    if n.contains("universal") || n.contains("fat") {
        return "universal";
    }
    let x86 = ["i386", "i486", "i586", "i686", "x86", "win32"]
        .iter()
        .any(|t| n.contains(t));
    if x86 {
        return "x86";
    }
    "any"
}

pub fn valid_os(v: &str) -> bool {
    matches!(
        v,
        "windows" | "macos" | "linux" | "android" | "ios" | "web" | "firmware" | "any"
    )
}
pub fn valid_arch(v: &str) -> bool {
    matches!(v, "x64" | "arm64" | "x86" | "armv7" | "universal" | "any")
}

pub fn detect_client(req: &Req) -> (String, String) {
    let ua = req.header("user-agent").to_lowercase();
    let hint_platform = req
        .header("sec-ch-ua-platform")
        .to_lowercase()
        .replace('"', "");
    let hint_arch = req.header("sec-ch-ua-arch").to_lowercase().replace('"', "");
    let p = if hint_platform.is_empty() {
        &ua
    } else {
        &hint_platform
    };
    let mut os_name = "any";
    if p.contains("android") {
        os_name = "android";
    } else if p.contains("iphone") || p.contains("ipad") || p.contains("ios") {
        os_name = "ios";
    } else if p.contains("windows") {
        os_name = "windows";
    } else if p.contains("mac os") || p.contains("macos") || p.contains("macintosh") {
        os_name = "macos";
    } else if p.contains("linux")
        || p.contains("x11")
        || p.contains("cros")
        || p.contains("ubuntu")
        || p.contains("debian")
    {
        os_name = "linux";
    }
    let mut arch = "any";
    if hint_arch == "arm" || ua.contains("aarch64") || ua.contains("arm64") {
        arch = "arm64";
    } else if hint_arch == "x86"
        || ua.contains("x86_64")
        || ua.contains("win64")
        || ua.contains("wow64")
        || ua.contains("amd64")
        || ua.contains("x64")
        || os_name == "windows"
        || os_name == "linux"
    {
        arch = "x64";
    }
    if valid_os(req.query_get("os")) {
        os_name = match req.query_get("os") {
            "windows" => "windows",
            "macos" => "macos",
            "linux" => "linux",
            "android" => "android",
            "ios" => "ios",
            "web" => "web",
            "firmware" => "firmware",
            _ => "any",
        };
    }
    if valid_arch(req.query_get("arch")) {
        arch = match req.query_get("arch") {
            "x64" => "x64",
            "arm64" => "arm64",
            "x86" => "x86",
            "armv7" => "armv7",
            "universal" => "universal",
            _ => "any",
        };
    }
    (os_name.into(), arch.into())
}

#[derive(Clone)]
pub struct Artifact {
    pub id: String,
    pub file_name: String,
    pub os: String,
    pub arch: String,
    pub size: i64,
    pub sha256: String,
}

impl Artifact {
    fn json(&self) -> Value {
        json!({
            "id": self.id, "fileName": self.file_name, "os": self.os, "arch": self.arch,
            "size": self.size, "sha256": self.sha256, "signed": false,
        })
    }
}

fn pick_artifact<'a>(files: &'a [Artifact], os_name: &str, arch: &str) -> Option<&'a Artifact> {
    let score = |f: &Artifact| {
        if f.os == os_name && f.arch == arch {
            4
        } else if f.os == os_name && (f.arch == "any" || f.arch == "universal") {
            3
        } else if f.os == os_name && arch == "any" {
            2
        } else if f.os == "any" {
            1
        } else {
            0
        }
    };
    let mut best = None;
    let mut best_score = 0;
    for f in files {
        let sc = score(f);
        if sc > best_score {
            best = Some(f);
            best_score = sc;
        }
    }
    best
}

fn match_json(files: &[Artifact], os_name: &str, arch: &str) -> Value {
    match pick_artifact(files, os_name, arch) {
        None => Value::Null,
        Some(m) => json!({
            "id": m.id, "fileName": m.file_name, "os": m.os, "arch": m.arch,
            "size": m.size, "sha256": m.sha256, "url": format!("/download/{}", m.id),
        }),
    }
}

/* ---------- apps ---------- */

#[derive(Clone)]
pub struct AppRow {
    pub id: String,
    pub slug: String,
    pub typ: String,
    pub name: String,
    pub summary: String,
    pub description: String,
    pub category: Option<String>,
    pub homepage: Option<String>,
    pub owner_id: Option<String>,
    pub icon_key: Option<String>,
    pub icon_type: Option<String>,
    pub visibility: String,
    pub promoted_at: Option<String>,
    pub promo_headline: Option<String>,
    pub promo_tone: i64,
}

pub fn viewer(app: &App, req: &Req) -> ApiResult<(Store, Option<User>)> {
    let st = store(app)?;
    if st.require_sign_in() && req.user.is_none() {
        return err(401, "Sign in required");
    }
    Ok((st, req.user.clone()))
}

pub fn load_app(app: &App, slug: &str) -> ApiResult<AppRow> {
    let row = app.query_one(
        "SELECT id, slug, type, name, summary, description, category, homepage, owner_id, \
                icon_key, icon_type, visibility, promoted_at, promo_headline, promo_tone \
         FROM apps WHERE slug = ?1 AND archived_at IS NULL",
        params![slug],
        |row| {
            Ok(AppRow {
                id: row.get(0)?,
                slug: row.get(1)?,
                typ: row.get(2)?,
                name: row.get(3)?,
                summary: row.get(4)?,
                description: row.get(5)?,
                category: row.get(6)?,
                homepage: row.get(7)?,
                owner_id: row.get(8)?,
                icon_key: row.get(9)?,
                icon_type: row.get(10)?,
                visibility: row.get(11)?,
                promoted_at: row.get(12)?,
                promo_headline: row.get(13)?,
                promo_tone: row.get(14)?,
            })
        },
    )?;
    row.ok_or_else(|| HttpError::new(404, "App not found"))
}

pub fn can_manage(u: &Option<User>, a: &AppRow) -> bool {
    match u {
        Some(u) => u.role == "admin" || a.owner_id.as_deref().map(|o| o == u.id).unwrap_or(false),
        None => false,
    }
}

pub fn require_manage(req: &Req, a: &AppRow) -> ApiResult<User> {
    let u = require_role(req, "publisher")?;
    require_scope(&u, "publish")?;
    if !can_manage(&Some(u.clone()), a) {
        return err(403, "Only the app's owner or an admin can change it");
    }
    Ok(u)
}

pub fn release_files(app: &App, release_id: &str) -> ApiResult<Vec<Artifact>> {
    app.query_all(
        "SELECT id, file_name, os, arch, size, sha256 FROM artifacts WHERE release_id = ?1 ORDER BY file_name",
        params![release_id],
        |row| {
            Ok(Artifact {
                id: row.get(0)?,
                file_name: row.get(1)?,
                os: row.get(2)?,
                arch: row.get(3)?,
                size: row.get(4)?,
                sha256: row.get(5)?,
            })
        },
    )
}

/// Admin-defined custom categories, in display order, each with how many
/// (non-archived) apps are assigned to it. Same visibility as the catalogue:
/// anonymous when `requireSignIn` is off, signed-in otherwise.
pub fn list_categories(app: &App, req: &Req) -> ApiResult<Resp> {
    let (st, _u) = viewer(app, req)?;
    let counts: std::collections::HashMap<String, i64> = app
        .query_all(
            "SELECT category, count(*) FROM apps \
             WHERE archived_at IS NULL AND category IS NOT NULL GROUP BY category",
            params![],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        )?
        .into_iter()
        .collect();
    let items: Vec<Value> = st
        .categories()
        .into_iter()
        .map(|name| {
            let count = counts.get(&name).copied().unwrap_or(0);
            json!({"name": name, "count": count})
        })
        .collect();
    Ok(Resp::json(200, json!({"items": items})))
}

pub fn list_apps(app: &App, req: &Req) -> ApiResult<Resp> {
    let (_st, u) = viewer(app, req)?;
    let mine = req.query_get("mine") == "1";
    let all = req.query_get("all") == "1";
    let downloaded = req.query_get("downloaded") == "1";
    if mine {
        require_role(req, "publisher")?;
    }
    if all {
        let uu = require_user(req)?;
        if uu.role != "admin" {
            return err(403, "Only the store's admins and reviewers see every app");
        }
    }
    if downloaded {
        require_user(req)?;
    }
    let (os_name, arch) = detect_client(req);
    struct Raw {
        a: AppRow,
        publisher: Option<String>,
        team: Option<String>,
    }
    let raw = app.query_all(
        "SELECT a.id, a.slug, a.type, a.category, a.icon_key, a.owner_id, a.name, a.summary, \
                coalesce(u.name, u.email), u.team, a.visibility, a.promoted_at, a.promo_headline, a.promo_tone \
         FROM apps a LEFT JOIN users u ON u.id = a.owner_id \
         WHERE a.archived_at IS NULL ORDER BY a.name",
        params![],
        |row| {
            Ok(Raw {
                a: AppRow {
                    id: row.get(0)?,
                    slug: row.get(1)?,
                    typ: row.get(2)?,
                    category: row.get(3)?,
                    icon_key: row.get(4)?,
                    owner_id: row.get(5)?,
                    name: row.get(6)?,
                    summary: row.get(7)?,
                    description: String::new(),
                    homepage: None,
                    icon_type: None,
                    visibility: row.get(10)?,
                    promoted_at: row.get(11)?,
                    promo_headline: row.get(12)?,
                    promo_tone: row.get(13)?,
                },
                publisher: row.get(8)?,
                team: row.get(9)?,
            })
        },
    )?;
    let mut items: Vec<Value> = Vec::new();
    for ra in raw {
        let a = &ra.a;
        if mine {
            let u = u.as_ref().unwrap();
            if u.role != "admin" && a.owner_id.as_deref() != Some(u.id.as_str()) {
                continue;
            }
        }
        let type_filter = req.query_get("type");
        if !type_filter.is_empty() && a.typ != type_filter {
            continue;
        }
        let needle = req.query_get("q").trim().to_lowercase();
        if !needle.is_empty() {
            let hay = format!(
                "{} {} {}",
                a.name,
                a.summary,
                ra.publisher.clone().unwrap_or_default()
            )
            .to_lowercase();
            if !hay.contains(&needle) {
                continue;
            }
        }
        let latest = app.query_one(
            "SELECT id, version, channel, source, published_at FROM releases \
             WHERE app_id = ?1 AND state = 'published' ORDER BY published_at DESC LIMIT 1",
            params![a.id],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            },
        )?;
        let (release_id, version, channel, source, published_at) =
            latest.unwrap_or((None, None, None, None, None));
        if !all && !mine && release_id.is_none() {
            continue;
        }
        let files = match &release_id {
            Some(id) => release_files(app, id)?,
            None => Vec::new(),
        };
        let downloads = app.count(
            "SELECT count(*) FROM downloads WHERE app_id = ?1",
            params![a.id],
        );
        let downloads30 = app.count(
            "SELECT count(*) FROM downloads WHERE app_id = ?1 AND at > ?2",
            params![a.id, iso(now_millis() - 30 * 86_400_000)],
        );
        let likes = app.count(
            "SELECT count(*) FROM likes WHERE app_id = ?1",
            params![a.id],
        );
        let (rating_avg, rating_count) = app
            .query_one(
                "SELECT avg(rating), count(*) FROM reviews WHERE app_id = ?1",
                params![a.id],
                |row| Ok((row.get::<_, Option<f64>>(0)?, row.get::<_, i64>(1)?)),
            )?
            .unwrap_or((None, 0));
        let first_published = app
            .query_one(
                "SELECT min(published_at) FROM releases WHERE app_id = ?1 AND state IN ('published','deprecated')",
                params![a.id],
                |row| row.get::<_, Option<String>>(0),
            )?
            .flatten();
        let mut platforms: Vec<String> = Vec::new();
        for f in &files {
            if !platforms.contains(&f.os) {
                platforms.push(f.os.clone());
            }
        }
        let icon_url = a
            .icon_key
            .as_ref()
            .map(|_| format!("/media/icon/{}", a.slug));
        let mut item = json!({
            "id": a.id, "slug": a.slug, "type": a.typ, "category": a.category,
            "ownerId": a.owner_id, "name": a.name, "summary": a.summary,
            "publisher": ra.publisher, "team": ra.team,
            "version": version, "channel": channel,
            "updatedAt": published_at, "releaseId": release_id,
            "source": source,
            "files": files.iter().map(|f| f.json()).collect::<Vec<_>>(),
            "downloads": downloads,
            "rating": rating_avg.unwrap_or(0.0), "ratingCount": rating_count, "likes": likes,
            "pendingReleases": 0, "firstPublishedAt": first_published,
            "downloads30d": downloads30, "promotedAt": a.promoted_at,
            "promoHeadline": a.promo_headline, "promoTone": a.promo_tone,
            "visibility": a.visibility, "locked": false,
            "iconUrl": icon_url, "platforms": platforms,
            "match": match_json(&files, &os_name, &arch),
        });
        if downloaded {
            let u = u.as_ref().unwrap();
            let last = app
                .query_one(
                    "SELECT max(at) FROM downloads WHERE app_id = ?1 AND user_id = ?2",
                    params![a.id, u.id],
                    |row| row.get::<_, Option<String>>(0),
                )?
                .flatten();
            match last {
                Some(last) => item["downloadedAt"] = json!(last),
                None => continue,
            }
        }
        items.push(item);
    }
    items.sort_by(|x, y| {
        let mx = !x["match"].is_null();
        let my = !y["match"].is_null();
        if mx != my {
            return my.cmp(&mx);
        }
        if downloaded {
            return y["downloadedAt"]
                .as_str()
                .unwrap_or("")
                .cmp(x["downloadedAt"].as_str().unwrap_or(""));
        }
        y["updatedAt"]
            .as_str()
            .unwrap_or("")
            .cmp(x["updatedAt"].as_str().unwrap_or(""))
    });
    let total = items.len();
    Ok(Resp::json(
        200,
        json!({
            "client": {"os": os_name, "arch": arch},
            "items": items, "total": total,
        }),
    ))
}

fn valid_slug(s: &str) -> bool {
    // ^[a-z0-9](?:[a-z0-9-]{0,62}[a-z0-9])?$
    let b = s.as_bytes();
    if b.is_empty() || b.len() > 64 {
        return false;
    }
    let alnum = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    alnum(b[0]) && alnum(b[b.len() - 1]) && b.iter().all(|&c| alnum(c) || c == b'-')
}

fn valid_app_type(s: &str) -> bool {
    // ^[a-z][a-z0-9-]{1,40}$
    let b = s.as_bytes();
    b.len() >= 2
        && b.len() <= 41
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

pub fn create_app(app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_role(req, "publisher")?;
    require_scope(&u, "publish")?;
    let st = store(app)?;
    let body = req.json()?;
    let slug = body["slug"].as_str().unwrap_or("").to_string();
    let name = body["name"].as_str().unwrap_or("").trim().to_string();
    let typ = body["type"].as_str().unwrap_or("").to_string();
    let summary = body["summary"].as_str().unwrap_or("").trim().to_string();
    let description = body["description"].as_str().unwrap_or("").to_string();
    if !valid_slug(&slug) {
        return err(
            422,
            "Use lowercase letters, numbers and dashes for the short name",
        );
    }
    if name.is_empty() || name.len() > 80 {
        return err(422, "Give the app a name");
    }
    if !valid_app_type(&typ) {
        return err(422, "Choose an app type");
    }
    if summary.is_empty() || summary.len() > 140 {
        return err(422, "Give the app a one-line summary");
    }
    if !st.enabled_app_types().contains(&typ) {
        return err(422, format!("This store doesn't accept {typ:?} apps"));
    }
    if app.count("SELECT count(*) FROM apps WHERE slug = ?1", params![slug]) > 0 {
        return err(409, "An app with that short name already exists");
    }
    let id = new_uuid();
    app.exec(
        "INSERT INTO apps (id, slug, type, name, summary, description, category, homepage, owner_id, visibility, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'everyone', ?10, ?11)",
        params![
            id,
            slug,
            typ,
            name,
            summary,
            description,
            opt_trimmed(body["category"].as_str()),
            opt_trimmed(body["homepage"].as_str()),
            u.id,
            now_iso(),
            now_iso()
        ],
    )?;
    Ok(Resp::json(201, json!({"id": id, "slug": slug})))
}

pub fn get_app(app: &App, req: &Req) -> ApiResult<Resp> {
    let (_st, u) = viewer(app, req)?;
    let a = load_app(app, req.param("slug"))?;
    let manage = can_manage(&u, &a);
    let (os_name, arch) = detect_client(req);
    let states = if manage {
        "'published','deprecated','yanked','rolled_back'"
    } else {
        "'published','deprecated'"
    };
    struct RawRelease {
        id: String,
        version: String,
        channel: String,
        state: String,
        notes: Option<String>,
        source: String,
        published: Option<String>,
        created: String,
    }
    let raw = app.query_all(
        &format!(
            "SELECT id, version, channel, state, notes, source, published_at, created_at \
             FROM releases WHERE app_id = ?1 AND state IN ({states}) \
             ORDER BY coalesce(published_at, created_at) DESC"
        ),
        params![a.id],
        |row| {
            Ok(RawRelease {
                id: row.get(0)?,
                version: row.get(1)?,
                channel: row.get(2)?,
                state: row.get(3)?,
                notes: row.get(4)?,
                source: row.get(5)?,
                published: row.get(6)?,
                created: row.get(7)?,
            })
        },
    )?;
    let mut releases: Vec<Value> = Vec::new();
    let mut latest: Option<Value> = None;
    let mut latest_files: Vec<Artifact> = Vec::new();
    for rr in raw {
        let files = release_files(app, &rr.id)?;
        let rel = json!({
            "id": rr.id, "version": rr.version, "channel": rr.channel, "state": rr.state,
            "notes": rr.notes, "source": rr.source, "reviewNote": null,
            "approved": true, "publishedAt": rr.published, "createdAt": rr.created,
            "offered": true, "rolledBackAt": null, "rollbackNote": null,
            "files": files.iter().map(|f| f.json()).collect::<Vec<_>>(),
            "sbom": null, "scan": null,
            "rollout": {"percent": 100, "teams": []},
        });
        if latest.is_none() && rr.state == "published" {
            latest = Some(rel.clone());
            latest_files = files;
        }
        releases.push(rel);
    }
    let shots = app
        .query_all(
            "SELECT id, caption FROM screenshots WHERE app_id = ?1 ORDER BY position, created_at",
            params![a.id],
            |row| {
                let id: String = row.get(0)?;
                Ok(json!({
                    "id": id,
                    "caption": row.get::<_, Option<String>>(1)?,
                    "url": format!("/media/screenshot/{id}"),
                }))
            },
        )
        .unwrap_or_default();
    let mut histogram = Vec::new();
    let (mut rating_count, mut rating_sum) = (0i64, 0i64);
    for star in (1..=5).rev() {
        let n = app.count(
            "SELECT count(*) FROM reviews WHERE app_id = ?1 AND rating = ?2",
            params![a.id, star],
        );
        histogram.push(json!({"star": star, "count": n}));
        rating_count += n;
        rating_sum += star * n;
    }
    let average = if rating_count > 0 {
        rating_sum as f64 / rating_count as f64
    } else {
        0.0
    };
    let dl_total = app.count(
        "SELECT count(*) FROM downloads WHERE app_id = ?1",
        params![a.id],
    );
    let dl30 = app.count(
        "SELECT count(*) FROM downloads WHERE app_id = ?1 AND at > ?2",
        params![a.id, iso(now_millis() - 30 * 86_400_000)],
    );
    let mut daily = Vec::new();
    for i in (0..30).rev() {
        let day = date_string(now_millis() - i * 86_400_000);
        let n = app.count(
            "SELECT count(*) FROM downloads WHERE app_id = ?1 AND substr(at,1,10) = ?2",
            params![a.id, day],
        );
        daily.push(json!({"day": day, "n": n}));
    }
    let like_count = app.count(
        "SELECT count(*) FROM likes WHERE app_id = ?1",
        params![a.id],
    );
    let liked_mine = match &u {
        Some(u) => app.count(
            "SELECT count(*) FROM likes WHERE app_id = ?1 AND user_id = ?2",
            params![a.id, u.id],
        ),
        None => 0,
    };
    let my_review = match &u {
        Some(u) => app
            .query_one(
                "SELECT rating, body, version, updated_at FROM reviews WHERE app_id = ?1 AND user_id = ?2",
                params![a.id, u.id],
                |row| {
                    Ok(json!({
                        "rating": row.get::<_, i64>(0)?,
                        "body": row.get::<_, String>(1)?,
                        "version": row.get::<_, Option<String>>(2)?,
                        "updatedAt": row.get::<_, String>(3)?,
                    }))
                },
            )?
            .unwrap_or(Value::Null),
        None => Value::Null,
    };
    let publisher: Value = match &a.owner_id {
        Some(owner) => app
            .query_one(
                "SELECT name, email FROM users WHERE id = ?1",
                params![owner],
                |row| {
                    Ok(row
                        .get::<_, Option<String>>(0)?
                        .unwrap_or_else(|| row.get::<_, String>(1).unwrap_or_default()))
                },
            )?
            .map(Value::String)
            .unwrap_or(Value::Null),
        None => Value::Null,
    };
    let icon_url = a
        .icon_key
        .as_ref()
        .map(|_| format!("/media/icon/{}", a.slug));
    Ok(Resp::json(
        200,
        json!({
            "id": a.id, "slug": a.slug, "type": a.typ, "category": a.category,
            "homepage": a.homepage, "name": a.name, "summary": a.summary,
            "description": a.description, "publisher": publisher, "iconUrl": icon_url,
            "screenshots": shots,
            "client": {"os": os_name, "arch": arch},
            "match": match_json(&latest_files, &os_name, &arch),
            "latest": latest, "releases": releases,
            "rating": {"average": average, "count": rating_count, "histogram": histogram},
            "downloads": {"total": dl_total, "last30Days": dl30, "daily": daily},
            "likes": {"count": like_count, "likedByMe": liked_mine > 0},
            "myReview": my_review, "visibility": "everyone", "teams": [],
            "canManage": manage,
            "isOwner": u.as_ref().map(|u| a.owner_id.as_deref() == Some(u.id.as_str())).unwrap_or(false),
            "promoted": {
                "p": a.promoted_at.is_some(), "headline": a.promo_headline, "tone": a.promo_tone
            },
        }),
    ))
}

pub fn patch_app(app: &App, req: &Req) -> ApiResult<Resp> {
    let a = load_app(app, req.param("slug"))?;
    require_manage(req, &a)?;
    let body = req.json_map()?;
    if let Some(v) = body.get("visibility") {
        let vis = v.as_str().unwrap_or("");
        if !vis.is_empty() && vis != "everyone" {
            return Err(HttpError::new(
                501,
                "Private apps are not available in Kofra Lite",
            ));
        }
    }
    for (field, column) in [
        ("name", "name"),
        ("summary", "summary"),
        ("description", "description"),
        ("category", "category"),
        ("homepage", "homepage"),
    ] {
        if let Some(v) = body.get(field) {
            let value: Option<String> = match v.as_str() {
                Some(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
                _ if matches!(column, "category" | "homepage" | "description") => None,
                _ => continue,
            };
            // Description keeps empty string semantics of Go: it sets NULL there too.
            app.exec(
                &format!("UPDATE apps SET {column} = ?1, updated_at = ?2 WHERE id = ?3"),
                params![value, now_iso(), a.id],
            )?;
        }
    }
    Ok(Resp::json(200, json!({"ok": true})))
}

pub fn delete_app(app: &App, req: &Req) -> ApiResult<Resp> {
    let a = load_app(app, req.param("slug"))?;
    require_manage(req, &a)?;
    app.exec(
        "UPDATE apps SET archived_at = ?1 WHERE id = ?2",
        params![now_iso(), a.id],
    )?;
    Ok(Resp::json(200, json!({"ok": true})))
}

pub fn promote_app(app: &App, req: &Req) -> ApiResult<Resp> {
    require_role(req, "admin")?;
    let a = load_app(app, req.param("slug"))?;
    let body = req.json().unwrap_or(json!({}));
    let headline = opt_trimmed(body["headline"].as_str());
    let tone = body["tone"].as_i64().unwrap_or(0);
    app.exec(
        "UPDATE apps SET promoted_at = coalesce(promoted_at, ?1), promo_headline = ?2, promo_tone = ?3 WHERE id = ?4",
        params![now_iso(), headline, tone, a.id],
    )?;
    Ok(Resp::json(200, json!({"ok": true})))
}

pub fn unpromote_app(app: &App, req: &Req) -> ApiResult<Resp> {
    require_role(req, "admin")?;
    let a = load_app(app, req.param("slug"))?;
    app.exec(
        "UPDATE apps SET promoted_at = NULL, promo_headline = NULL WHERE id = ?1",
        params![a.id],
    )?;
    Ok(Resp::json(200, json!({"ok": true})))
}

/* ---------- icon / screenshots (multipart entry points in routes) ---------- */

pub fn apply_icon(
    app: &App,
    a: &AppRow,
    stored: &StoredFile,
    content_type: &str,
) -> ApiResult<Resp> {
    app.exec(
        "UPDATE apps SET icon_key = ?1, icon_type = ?2 WHERE id = ?3",
        params![stored.key, content_type, a.id],
    )?;
    Ok(Resp::json(
        200,
        json!({"iconUrl": format!("/media/icon/{}", a.slug)}),
    ))
}

pub fn delete_screenshot(app: &App, req: &Req) -> ApiResult<Resp> {
    let a = load_app(app, req.param("slug"))?;
    require_manage(req, &a)?;
    app.exec(
        "DELETE FROM screenshots WHERE id = ?1 AND app_id = ?2",
        params![req.param("id"), a.id],
    )?;
    Ok(Resp::json(200, json!({"ok": true})))
}

pub fn serve_icon(app: &App, req: &Req) -> ApiResult<Resp> {
    viewer(app, req)?;
    let a = load_app(app, req.param("slug"))?;
    let Some(key) = &a.icon_key else {
        return err(404, "Not found");
    };
    let ct = a.icon_type.as_deref().unwrap_or("image/png");
    serve_stored(app, req, key, ct)
}

pub fn serve_screenshot(app: &App, req: &Req) -> ApiResult<Resp> {
    viewer(app, req)?;
    let row = app.query_one(
        "SELECT storage_key, content_type FROM screenshots WHERE id = ?1",
        params![req.param("id")],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )?;
    let Some((key, ct)) = row else {
        return err(404, "Not found");
    };
    serve_stored(app, req, &key, &ct)
}

/* ---------- releases / download ---------- */

pub fn valid_version(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'+' | b'_' | b'-'))
}

pub fn valid_channel(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 21
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

pub fn safe_name(n: &str) -> String {
    let n = n.replace('\\', "/");
    let base = n.rsplit('/').next().unwrap_or("file");
    let mut out: String = base
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '+' | '@' | ' ' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    out.truncate(200);
    if out.is_empty() {
        "file".into()
    } else {
        out
    }
}

pub struct PendingFile {
    pub stored: StoredFile,
    pub file_name: String,
    pub content_type: String,
}

pub fn finish_release(
    app: &App,
    req: &Req,
    a: &AppRow,
    u: &User,
    fields: &HashMap<String, String>,
    files: Vec<PendingFile>,
) -> ApiResult<Resp> {
    let version = fields
        .get("version")
        .map(|s| s.trim())
        .unwrap_or("")
        .to_string();
    if !valid_version(&version) {
        return err(
            422,
            "Version must be like 1.2.3 (letters, numbers, dots, dashes)",
        );
    }
    if files.is_empty() {
        return err(422, "Attach at least one file");
    }
    let channel_raw = fields.get("channel").cloned().unwrap_or_default();
    let channel = if valid_channel(&channel_raw) {
        channel_raw
    } else {
        "stable".into()
    };
    if app.count(
        "SELECT count(*) FROM releases WHERE app_id = ?1 AND version = ?2",
        params![a.id, version],
    ) > 0
    {
        return err(
            409,
            format!(
                "Version {version} already exists. Published versions can't be replaced; use a new version number."
            ),
        );
    }
    let mut via = "web".to_string();
    if u.via == "token" {
        via = "ci".into();
        if let Some(src) = fields.get("source") {
            if matches!(src.as_str(), "ci" | "cli" | "mcp") {
                via = src.clone();
            }
        }
    }
    let release_id = new_uuid();
    let notes = opt_trimmed(fields.get("notes").map(|s| s.as_str()));
    {
        let mut db = app.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO releases (id, app_id, version, channel, state, notes, source, created_by, published_at, created_at) \
             VALUES (?1, ?2, ?3, ?4, 'published', ?5, ?6, ?7, ?8, ?9)",
            params![release_id, a.id, version, channel, notes, via, u.id, now_iso(), now_iso()],
        )?;
        for f in &files {
            let os_field = fields.get(&format!("os:{}", f.file_name));
            let os_name = if os_field.map(|s| valid_os(s)).unwrap_or(false) {
                os_field.unwrap().clone()
            } else if fields.get("os").map(|s| valid_os(s)).unwrap_or(false) {
                fields["os"].clone()
            } else {
                detect_os(&f.file_name).to_string()
            };
            let arch_field = fields.get(&format!("arch:{}", f.file_name));
            let arch = if arch_field.map(|s| valid_arch(s)).unwrap_or(false) {
                arch_field.unwrap().clone()
            } else if fields.get("arch").map(|s| valid_arch(s)).unwrap_or(false) {
                fields["arch"].clone()
            } else {
                detect_arch(&f.file_name).to_string()
            };
            tx.execute(
                "INSERT INTO artifacts (id, release_id, file_name, size, sha256, os, arch, storage_key, content_type, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    new_uuid(),
                    release_id,
                    f.file_name,
                    f.stored.size,
                    f.stored.sha256,
                    os_name,
                    arch,
                    f.stored.key,
                    f.content_type,
                    now_iso()
                ],
            )?;
        }
        tx.commit()?;
    }
    let _ = req;
    Ok(Resp::json(
        201,
        json!({
            "id": release_id, "version": version, "state": "published",
            "url": format!("/apps/{}", a.slug),
            "rollout": {"percent": 100, "teams": []},
        }),
    ))
}

pub fn download(app: &App, req: &Req) -> ApiResult<Resp> {
    let (_st, u) = viewer(app, req)?;
    let id = req.param("id");
    let row = app.query_one(
        "SELECT f.file_name, f.storage_key, r.state, r.app_id \
         FROM artifacts f JOIN releases r ON r.id = f.release_id WHERE f.id = ?1",
        params![id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        },
    )?;
    let Some((file_name, key, state, app_id)) = row else {
        return err(404, "File not found");
    };
    let privileged = match &u {
        Some(u) => {
            let owner = app
                .query_one(
                    "SELECT owner_id FROM apps WHERE id = ?1",
                    params![app_id],
                    |row| row.get::<_, Option<String>>(0),
                )?
                .flatten();
            u.role == "admin" || owner.as_deref() == Some(u.id.as_str())
        }
        None => false,
    };
    if state != "published" && state != "deprecated" && !privileged {
        return err(404, "File not found");
    }
    if state == "published" || state == "deprecated" {
        let (os_name, _) = detect_client(req);
        let _ = app.exec(
            "INSERT INTO downloads (id, app_id, artifact_id, user_id, os, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                new_uuid(),
                app_id,
                id,
                u.as_ref().map(|u| u.id.clone()),
                os_name,
                now_iso()
            ],
        );
    }
    if !valid_storage_key(&key) {
        return err(404, "File not found");
    }
    let file = std::fs::File::open(stored_path(app, &key))
        .map_err(|_| HttpError::new(404, "File not found"))?;
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let (start, take, status) = parse_range(req.header("range"), len);
    let (ct, disposition) = if file_name.to_lowercase().ends_with(".crx") {
        ("application/x-chrome-extension", "inline")
    } else {
        ("application/octet-stream", "attachment")
    };
    if status == 416 {
        let mut resp = Resp::bytes(416, ct, Vec::new());
        resp.headers
            .push(("content-range".into(), format!("bytes */{len}")));
        return Ok(resp);
    }
    let mut resp = file_range_resp(file, start, take, status);
    resp.headers.push(("content-type".into(), ct.into()));
    resp.headers.push((
        "content-disposition".into(),
        format!(
            "{}; filename=\"{}\"",
            disposition,
            file_name.replace('"', "")
        ),
    ));
    resp.headers.push(("accept-ranges".into(), "bytes".into()));
    if status == 206 {
        resp.headers.push((
            "content-range".into(),
            format!("bytes {}-{}/{}", start, start + take - 1, len),
        ));
    }
    Ok(resp)
}

fn set_release_state(app: &App, req: &Req, state: &str) -> ApiResult<Resp> {
    let slug = app.query_one(
        "SELECT a.slug FROM releases r JOIN apps a ON a.id = r.app_id WHERE r.id = ?1",
        params![req.param("id")],
        |row| row.get::<_, String>(0),
    )?;
    let Some(slug) = slug else {
        return err(404, "Release not found");
    };
    let a = load_app(app, &slug)?;
    require_manage(req, &a)?;
    if state == "published" {
        app.exec(
            "UPDATE releases SET state = 'published', published_at = coalesce(published_at, ?1) WHERE id = ?2",
            params![now_iso(), req.param("id")],
        )?;
    } else {
        app.exec(
            "UPDATE releases SET state = ?1 WHERE id = ?2",
            params![state, req.param("id")],
        )?;
    }
    Ok(Resp::json(200, json!({"ok": true})))
}

pub fn yank_release(app: &App, req: &Req) -> ApiResult<Resp> {
    set_release_state(app, req, "yanked")
}
pub fn restore_release(app: &App, req: &Req) -> ApiResult<Resp> {
    set_release_state(app, req, "published")
}

/// Permanently delete a release: its artifacts and download records go with
/// it, and content-addressed files are removed from disk once nothing else
/// (another artifact, a screenshot, an app icon) references the same hash.
pub fn delete_release(app: &App, req: &Req) -> ApiResult<Resp> {
    let id = req.param("id");
    let slug = app.query_one(
        "SELECT a.slug FROM releases r JOIN apps a ON a.id = r.app_id WHERE r.id = ?1",
        params![id],
        |row| row.get::<_, String>(0),
    )?;
    let Some(slug) = slug else {
        return err(404, "Release not found");
    };
    let a = load_app(app, &slug)?;
    require_manage(req, &a)?;
    let artifacts = app.query_all(
        "SELECT id, storage_key FROM artifacts WHERE release_id = ?1",
        params![id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )?;
    let mut orphan_keys: Vec<String> = Vec::new();
    {
        let mut db = app.db.lock().unwrap();
        let tx = db.transaction()?;
        for (artifact_id, _) in &artifacts {
            tx.execute(
                "DELETE FROM downloads WHERE artifact_id = ?1",
                params![artifact_id],
            )?;
        }
        tx.execute("DELETE FROM artifacts WHERE release_id = ?1", params![id])?;
        tx.execute("DELETE FROM releases WHERE id = ?1", params![id])?;
        let mut seen: Vec<String> = Vec::new();
        for (_, key) in &artifacts {
            if seen.contains(key) {
                continue;
            }
            seen.push(key.clone());
            let refs: i64 = tx.query_row(
                "SELECT (SELECT count(*) FROM artifacts WHERE storage_key = ?1) \
                      + (SELECT count(*) FROM screenshots WHERE storage_key = ?1) \
                      + (SELECT count(*) FROM apps WHERE icon_key = ?1)",
                params![key],
                |row| row.get(0),
            )?;
            if refs == 0 {
                orphan_keys.push(key.clone());
            }
        }
        tx.commit()?;
    }
    for key in &orphan_keys {
        if valid_storage_key(key) {
            let _ = std::fs::remove_file(stored_path(app, key));
        }
    }
    Ok(Resp::json(200, json!({"ok": true})))
}

pub fn rollback_app(app: &App, req: &Req) -> ApiResult<Resp> {
    let a = load_app(app, req.param("slug"))?;
    require_manage(req, &a)?;
    let body = req.json()?;
    let version = body["version"].as_str().unwrap_or("");
    let target = app.query_one(
        "SELECT id FROM releases WHERE app_id = ?1 AND version = ?2",
        params![a.id, version],
        |row| row.get::<_, String>(0),
    )?;
    let Some(target_id) = target else {
        return err(404, "Version not found");
    };
    let mut db = app.db.lock().unwrap();
    let tx = db.transaction()?;
    tx.execute(
        "UPDATE releases SET state = 'rolled_back' WHERE app_id = ?1 AND state = 'published' AND id <> ?2",
        params![a.id, target_id],
    )?;
    tx.execute(
        "UPDATE releases SET state = 'published', published_at = ?1 WHERE id = ?2",
        params![now_iso(), target_id],
    )?;
    tx.commit()?;
    Ok(Resp::json(200, json!({"ok": true})))
}

/* ---------- reviews / likes ---------- */

pub fn list_reviews(app: &App, req: &Req) -> ApiResult<Resp> {
    let (_st, viewer_user) = viewer(app, req)?;
    let a = load_app(app, req.param("slug"))?;
    let mut page: i64 = req.query_get("page").parse().unwrap_or(0);
    if page < 1 {
        page = 1;
    }
    let viewer_id = viewer_user.as_ref().map(|u| u.id.clone());
    let items = app.query_all(
        "SELECT rv.user_id, rv.rating, rv.body, rv.version, rv.updated_at, \
                coalesce(u.name, substr(u.email, 1, instr(u.email, '@') - 1)) \
         FROM reviews rv JOIN users u ON u.id = rv.user_id \
         WHERE rv.app_id = ?1 ORDER BY (rv.body <> '') DESC, rv.updated_at DESC LIMIT 20 OFFSET ?2",
        params![a.id, (page - 1) * 20],
        |row| {
            let user_id: String = row.get(0)?;
            Ok(json!({
                "id": user_id,
                "rating": row.get::<_, i64>(1)?,
                "body": row.get::<_, String>(2)?,
                "version": row.get::<_, Option<String>>(3)?,
                "updatedAt": row.get::<_, String>(4)?,
                "author": row.get::<_, String>(5)?,
                "mine": viewer_id.as_deref() == Some(user_id.as_str()),
            }))
        },
    )?;
    Ok(Resp::json(200, json!({"items": items, "page": page})))
}

pub fn put_review(app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_user(req)?;
    let a = load_app(app, req.param("slug"))?;
    if a.owner_id.as_deref() == Some(u.id.as_str()) {
        return err(403, "You can't review your own app");
    }
    let body = req.json()?;
    let rating = body["rating"].as_i64().unwrap_or(0);
    let text = body["body"].as_str().unwrap_or("").trim().to_string();
    if !(1..=5).contains(&rating) {
        return err(422, "Rating must be between 1 and 5");
    }
    let version = app
        .query_one(
            "SELECT version FROM releases WHERE app_id = ?1 AND state = 'published' ORDER BY published_at DESC LIMIT 1",
            params![a.id],
            |row| row.get::<_, Option<String>>(0),
        )?
        .flatten();
    app.exec(
        "INSERT INTO reviews (app_id, user_id, rating, body, version, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT(app_id, user_id) DO UPDATE SET rating = excluded.rating, body = excluded.body, \
           version = excluded.version, updated_at = excluded.updated_at",
        params![a.id, u.id, rating, text, version, now_iso()],
    )?;
    Ok(Resp::json(200, json!({"ok": true})))
}

pub fn delete_my_review(app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_user(req)?;
    let a = load_app(app, req.param("slug"))?;
    app.exec(
        "DELETE FROM reviews WHERE app_id = ?1 AND user_id = ?2",
        params![a.id, u.id],
    )?;
    Ok(Resp::json(200, json!({"ok": true})))
}

pub fn delete_review(app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_user(req)?;
    if u.role != "admin" && u.id != req.param("id") {
        return err(403, "You don't have permission to do that");
    }
    app.exec(
        "DELETE FROM reviews WHERE user_id = ?1",
        params![req.param("id")],
    )?;
    Ok(Resp::json(200, json!({"ok": true})))
}

pub fn like_app(app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_user(req)?;
    let a = load_app(app, req.param("slug"))?;
    app.exec(
        "INSERT OR IGNORE INTO likes (app_id, user_id, created_at) VALUES (?1, ?2, ?3)",
        params![a.id, u.id, now_iso()],
    )?;
    Ok(Resp::json(200, json!({"ok": true})))
}

pub fn unlike_app(app: &App, req: &Req) -> ApiResult<Resp> {
    let u = require_user(req)?;
    let a = load_app(app, req.param("slug"))?;
    app.exec(
        "DELETE FROM likes WHERE app_id = ?1 AND user_id = ?2",
        params![a.id, u.id],
    )?;
    Ok(Resp::json(200, json!({"ok": true})))
}
