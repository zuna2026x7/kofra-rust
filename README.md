# Kofra Rust

A lightweight, single-binary rewrite of [Kofra](https://github.com/vineetjk/kofra)
(a self-hosted, white-label internal app store) in Rust, aimed at running on a
home NAS where memory is precious.

Provenance: upstream **vineetjk/kofra** (Node.js) → **kofra-lite** (a Go core
rewrite, [zuna2026x7/kofra-lite](https://github.com/zuna2026x7/kofra-lite)) →
this **Rust** version. The original web frontend is kept unchanged; the core
API it calls is reimplemented in Rust with an embedded SQLite database, so the
whole store is one binary plus a data folder. The scope, API shapes, cut list
and SQLite schema match the Go version.

> Data note: this version uses the same simplified schema and the same scrypt
> password format (`scrypt$32768$8$1$…`) as the Go version, and that was
> verified both ways on 2026-12-19: the Rust binary opens a Go-created data
> folder (login + catalogue work), and the Go binary opens a Rust-created
> one. It does **not** read the Node version's database; for that, start with
> a fresh data folder and run setup again. Demo seeding (`KOFRA_DEMO`) is
> accepted but not implemented, same as the Go version.

## What's in

- First-run setup (`/setup`, setup token), store settings, theme presets and
  custom theme CSS, logo, home banners. The leaderboard (Top charts page,
  on by default) can be turned off under Console → Settings → Store →
  "Show the leaderboard"; when off, its navigation entry disappears and
  direct visits to `/top` show a turned-off notice
- Password sign-in (scrypt hashes, NFKC-normalized, same format as upstream
  and the Go version), sessions, CSRF origin checks, login throttling,
  profile, password change
- API tokens (read / publish scopes) for CI publishing
- Catalogue: app list/search/detail, categories, icons, screenshots,
  ratings/reviews, likes, promoted apps. Admins can define their own
  categories under Console → Settings → Categories (add, rename, reorder,
  delete): they appear in the sidebar under `/group/<name>`, separate from
  the built-in platform-type pages under `/category/<type>`, and publishers
  pick from the list when publishing or editing an app. Renaming a category
  moves its apps to the new name; deleting one only removes it from the
  list and sidebar — apps keep their category text. With no categories
  defined, the category field stays free text as before
- Publishing: create apps, upload releases (streaming multipart,
  content-addressed file storage under `data/files/<sha256-prefix>/<sha256>`),
  yank/restore, rollback, permanent release deletion (record + files)
- Downloads with counting and HTTP Range support; anonymous browsing and
  downloading when `requireSignIn` is off
- Admin: overview stats (+ CSV), apps, people, announcements, tokens, settings
- Multiple UI languages: English and Simplified Chinese (简体中文)

## Languages

The UI ships in English and Simplified Chinese. Switch with the language
selector in the top bar (also shown on the sign-in and setup pages); the
choice is remembered in `localStorage`, and a first visit follows the
browser language (`zh*` → 简体中文, anything else → English). Dates, relative
times and numbers are formatted with `Intl` for the chosen locale, and
common server error messages are translated too. Store and app names,
descriptions and other user content are never translated.

There is no build step: `web/i18n.js` is a small runtime that maps the
English source strings in the page modules through a language pack in
`web/i18n/<locale>.js` (exact strings in `messages`, dynamic strings like
"3 downloads" as regex `patterns` with `$1` placeholders). Anything missing
from a pack falls back to English. To add a language, copy
`web/i18n/zh-CN.js`, translate the values, and register the pack in
`web/i18n.js` (one import + one `PACKS` entry).

## Publishing via API

Scripts and CI can publish without the web UI. Create an API token with the
`publish` scope on your account page (or `POST /api/v1/tokens` from a
signed-in browser session), then send it as `Authorization: Bearer <token>`.

Colleagues don't need accounts of their own: an admin can issue tokens for
them under **Console → Tokens** (name it after the colleague, pick publish or
read-only and an expiry; the token is shown once, copy it then). That page
lists every token in the store — name, prefix, scopes, owner, created,
expires, last used — and can revoke any of them. An issued token belongs to
the issuing admin and acts as that admin, so hand out publish tokens only to
people you trust to publish, and revoke them when they leave. The same
operations exist as admin-only API endpoints (`GET`/`POST
/api/v1/admin/tokens`, `DELETE /api/v1/admin/tokens/<id>`); API tokens
themselves cannot call them. With just the token, a colleague can list
categories, create apps and upload releases as below — no username or
password involved.

List the admin-defined categories first, so `category` below matches one
exactly:

```sh
BASE=http://<nas>:8080
TOKEN=kfr_...

curl -H "Authorization: Bearer $TOKEN" $BASE/api/v1/categories
# {"items":[{"name":"上位机","count":1},{"name":"固件","count":0},{"name":"工具","count":2}]}
```

`GET /api/v1/categories` returns the categories in display order with the
number of apps in each. It follows the catalogue's visibility: anonymous
when `requireSignIn` is off, signed-in (session or token) otherwise. The
plain name list is also in `GET /api/v1/store` as `"categories": [...]`.

Create the app (skip if it already exists), then upload a release:

```sh
curl -X POST $BASE/api/v1/apps \
  -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" \
  -d '{"slug":"my-app","name":"My App","type":"windows","summary":"One-line summary","category":"上位机"}'

curl -X POST $BASE/api/v1/apps/my-app/releases \
  -H "Authorization: Bearer $TOKEN" \
  -F version=1.2.0 -F channel=stable -F notes="What changed" \
  -F "os:my-app-1.2.0.msi=windows" -F "arch:my-app-1.2.0.msi=amd64" \
  -F files=@my-app-1.2.0.msi
```

A release can carry several files: repeat `-F files=@...` and give each
file its own `os:<filename>` / `arch:<filename>` fields (omitted ones are
guessed from the file name). Version numbers cannot be reused; channels are
free-form (`stable`, `beta`, `nightly`, …).

Note on `category`: it is stored as given. If the name is not one of the
admin-defined categories, the app keeps the text (shown on its detail page
and in filters) but does not appear under a sidebar category group until an
admin defines a category with exactly that name.

To permanently delete a release (not just withdraw it with
`POST /api/v1/releases/<id>/yank`), use its id from the app detail
response (`GET /api/v1/apps/<slug>` → `releases[].id`):

```sh
curl -X DELETE $BASE/api/v1/releases/<release-id> \
  -H "Authorization: Bearer $TOKEN"
```

This needs the same rights as withdrawing (admin or app owner; a `publish`
token works, a `read` token and anonymous calls are refused; unknown ids
return 404). The release record, its artifacts and their download records
are removed, and files are deleted from disk once no other artifact,
screenshot or app icon references the same content hash. Deleting the
latest release makes the next published one the latest; deleting the only
release leaves the app with no downloads. The manage page has the same
action as a Delete button beside Withdraw, with a confirmation prompt.

## What's cut

Enterprise features from upstream are intentionally not implemented, same
list as the Go version. Their API endpoints return an explicit `501` problem
JSON (a few read endpoints return benign empty results), and since v0.4.0
their pages and navigation entries are removed from the UI entirely — the
console keeps only Overview, Apps, People, Announcements and Settings, and
old links to removed pages (review queue, developer/access requests, teams,
roles, approval flows, code scanning, server settings, audit log, insights)
redirect to the console overview or the store home:

- OIDC / SAML / LDAP single sign-on
- AI assistant
- Source-code scanning and SBOM
- Telemetry / insights
- apt / rpm / PyPI / VS Code extension repositories and gallery
- Approval flows, teams, private-app access requests, developer requests
- SMTP email (including password-reset mail and announcement email)
- S3 storage, server settings / self-update, sandbox tokens
- Private/team/request app visibility (everyone-visible only)

## Run it (NAS)

Build or take the binary for your NAS architecture, then:

> **Old NAS / old glibc?** The plain `kofra-rust-linux-amd64` /
> `kofra-rust-linux-arm64` release binaries link glibc dynamically and need a
> reasonably recent glibc (the amd64 one needs GLIBC_2.34). On older systems
> (e.g. Synology DSM 6, glibc 2.20) they will not start. Use the
> **`-musl` static binaries** instead (`kofra-rust-linux-amd64-musl` /
> `kofra-rust-linux-arm64-musl`): fully static, no glibc dependency at all,
> same features and data folder.

```sh
mkdir -p /volume1/kofra/data
KOFRA_DATA_DIR=/volume1/kofra/data KOFRA_PORT=8080 ./kofra-rust
```

On first start the server writes `setup-link.txt` into the data folder with
a one-time setup link (or set `KOFRA_SETUP_TOKEN` yourself and open
`/setup?token=…`). Create the store and admin account there; the file is
deleted when setup completes.

Put it behind your NAS reverse proxy / HTTPS as usual. Back up the data
folder (it contains `kofra.db` and `files/`); stop the server or copy the
WAL files together for a consistent snapshot.

### Configuration (environment)

Same variables as the Go version:

| Variable | Default | Meaning |
| --- | --- | --- |
| `KOFRA_HOST` | `0.0.0.0` | Listen address |
| `KOFRA_PORT` | `8080` | Listen port |
| `KOFRA_DATA_DIR` | `./.kofra-data` | Data folder (database + files) |
| `KOFRA_FILES_DIR` | `<data>/files` | Uploaded file storage |
| `DATABASE_URL` | `<data>/kofra.db` | SQLite file path (relative to data dir), or `memory://`; PostgreSQL URLs are refused |
| `KOFRA_SETUP_TOKEN` | generated | First-run setup token |
| `KOFRA_SESSION_DAYS` | `14` | Session lifetime |
| `KOFRA_DEMO` | off | Accepted for compatibility; demo seeding not implemented |

## Build

Requires a Rust toolchain (built and tested with rustc/cargo 1.100.1):

```sh
cargo build --release
cargo test
cargo clippy --all-targets && cargo fmt --check
```

The frontend in `web/` is embedded into the binary (`include_dir`), so there
is nothing else to deploy. The gnu binaries link glibc dynamically (the only
system dependency); the `-musl` release binaries are fully static
(`x86_64-unknown-linux-musl` / `aarch64-unknown-linux-musl`, with zig 0.15.1
`zig cc -target <arch>-linux-musl` as the C compiler for `rusqlite`'s bundled
SQLite; glibc-only `malloc_trim`/`mallopt` tuning is cfg-gated to gnu targets
and skipped on musl). The arm64 binary was cross-compiled on amd64 with zig 0.15.1 as
the C compiler/linker for `rusqlite`'s bundled SQLite
(`CC_aarch64_unknown_linux_gnu` / linker set to a `zig cc -target
aarch64-linux-gnu` wrapper, after `rustup target add
aarch64-unknown-linux-gnu`); `cargo-zigbuild` does the same with less manual
wiring. It has not been run on arm64 hardware yet.

### Design notes

- HTTP is synchronous `tiny_http`, thread-per-request capped at 16 concurrent
  threads with 1 MiB stacks — no async runtime. axum/tokio was considered and
  rejected for this use: the dependency tree and runtime buy throughput a
  home app store does not need, at a resident-memory cost it cannot afford.
  Trade-off: no HTTP/2, and a slow client holds a thread (bounded by the cap).
- SQLite via `rusqlite` with the `bundled` feature (SQLite C source compiled
  in, statically linked). One connection behind a mutex, WAL mode, ~2 MB
  page cache — same tuning as the Go version.
- Release profile: `opt-level=3`, fat LTO, one codegen unit, stripped,
  `panic="abort"`. Trade-off of panic-abort: a handler panic kills the
  process instead of failing one request; handlers return `Result` instead
  of unwrapping on request data, and a NAS service manager restarting the
  binary is the recovery path.
- Uploads stream through a hand-written multipart parser into
  content-addressed storage; files are never held whole in memory.
- glibc malloc is tuned (`M_ARENA_MAX=2`, eager trim, `malloc_trim` after
  scrypt) so the ~32 MB scrypt work buffer returns to the OS instead of
  staying resident.
- Schema conventions follow upstream: TEXT UUID primary keys, INTEGER
  booleans, JSON as TEXT, ISO 8601 UTC timestamps.

## Measured footprint

Measured 2026-12-19 on linux/amd64, same procedure for both binaries: fresh
data folder, idle RSS, then setup + login, then 200 mixed requests (shell
pages, assets, catalogue, download), RSS from `/proc/<pid>/status`:

| | Kofra Rust | Kofra Lite (Go) | Upstream (Node 24) |
| --- | --- | --- | --- |
| Idle RSS | **5.5 MB** | 11.2 MB | ~110 MB |
| RSS after setup + login | **5.8 MB** | 13.4 MB | — |
| RSS after 200 mixed requests | **6.9 MB** | 16.5 MB | ~112 MB |
| Peak RSS (VmHWM, scrypt hashing) | 37.2 MB transient | 45.2 MB transient | ~142 MB |
| Binary size (stripped) | **4.3 MB** amd64 / **3.8 MB** arm64 | 12.6 MB amd64 / 12.0 MB arm64 | ~6.4 MB app + ~202 MB Node runtime |

## License

MIT, same as upstream. The frontend and design come from
[vineetjk/kofra](https://github.com/vineetjk/kofra) via the Go kofra-lite
rewrite; see `LICENSE` for the original copyright notice.
