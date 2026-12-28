import { categoryFieldHTML, ApiError, OS, api, appTile, bytes, can, date, esc, icon, platformLabel, storeOrigin, timeAgo, toast, upload } from "/assets/ui.js";

/* Mirrors the server's file-name rules so publishers see the platform before uploading. */
function guessOs(n) {
  n = n.toLowerCase();
  if (/\.(msi|msix|msixbundle|appx|exe)$/.test(n)) return "windows";
  if (/\.(deb|rpm|appimage|snap|flatpak)$/.test(n)) return "linux";
  if (/\.(dmg|pkg)$/.test(n)) return "macos";
  if (/\.(apk|aab)$/.test(n)) return "android";
  if (/\.ipa$/.test(n)) return "ios";
  if (/\.(bin|hex|img|elf|uf2|fw|dfu)$/.test(n)) return "firmware";
  return "any";
}
function guessArch(n) {
  n = n.toLowerCase();
  if (/(arm64|aarch64)/.test(n)) return "arm64";
  if (/(armv7|armhf)/.test(n)) return "armv7";
  if (/(x86_64|amd64|x64|win64)/.test(n)) return "x64";
  if (/universal/.test(n)) return "universal";
  if (/(i[3-6]86|x86|win32)/.test(n)) return "x86";
  return "any";
}
const OS_OPTIONS = ["windows", "macos", "linux", "android", "ios", "firmware", "web", "any"];
const ARCH_OPTIONS = ["x64", "arm64", "x86", "armv7", "universal", "any"];

export async function render(view, ctx, [slug]) {
  const app = await api(`/api/v1/apps/${slug}`);
  if (!app.canManage) throw new ApiError(404, {});
  ctx.setTitle(`Manage ${app.name}`);
  ctx.setCrumbs([["My apps", "/my-apps"], [app.name, `/apps/${slug}`], ["Manage"]], { showPublish: false });
  const isNew = new URLSearchParams(location.search).has("new");

  view.innerHTML = `
    <div class="page-head">
      <div class="manage-head">${appTile(app, "lg")}<div><h1>${esc(app.name)}</h1><p>${esc(app.summary)}</p></div></div>
      <div class="head-actions"><a class="btn btn-secondary" href="/apps/${esc(slug)}" data-link>${icon("eye")}<span>View in store</span></a></div>
    </div>
    ${isNew ? `<div class="alert alert-success" style="margin:0 0 var(--s-6)">${icon("circle-check")}<span>App created. Upload the first release below — it goes live as soon as it's uploaded.</span></div>` : ""}

    <div class="manage-grid">
      <div class="manage-col">
        <section class="card panel" id="release-panel">
          <div class="panel-head"><h2>New release</h2><p>Upload installers for every platform you support. Each file is matched to visitors' devices.</p></div>
          <form id="release-form" novalidate>
            <div class="row2">
              <div class="field"><label class="label" for="version">Version</label>
                <input class="input ver" id="version" name="version" required pattern="[0-9A-Za-z][0-9A-Za-z.+_\\-]{0,63}" placeholder="${esc(suggestVersion(app.latest?.version))}" spellcheck="false"></div>
              <div class="field"><label class="label" for="channel">Channel</label>
                <select class="select" id="channel" name="channel"><option value="stable">Stable</option><option value="beta">Beta</option><option value="nightly">Nightly</option></select></div>
            </div>
            <div class="field"><label class="label" for="notes">What's new</label>
              <textarea class="input textarea" id="notes" name="notes" rows="3" maxlength="10000" placeholder="Changes people will notice in this version"></textarea></div>
            <div class="field"><span class="label">Files</span>
              <label class="dropzone" id="dropzone">
                <input type="file" id="files" multiple>
                ${icon("upload", "icon-lg")}<b>Drop installers here or browse</b>
                <span>.msi, .exe, .deb, .rpm, .AppImage, .dmg, .apk, .vsix, .whl, firmware images…</span>
              </label>
              <ul class="pending" id="pending"></ul></div>
            <div id="release-msg" role="alert"></div>
            <div class="progress" id="progress" hidden><span></span></div>
            <div class="form-actions">
              <span class="help">It goes live as soon as it's uploaded.</span>
              <button class="btn btn-primary" type="submit" id="release-submit">${icon("upload")}<span>Upload release</span></button></div>
          </form>
        </section>

        <section class="card panel">
          <div class="panel-head"><h2>Listing</h2></div>
          <form id="listing-form">
            <div class="icon-row">${appTile(app, "lg")}<label class="btn btn-secondary btn-sm file-btn">${icon("image")}<span>Change icon</span>
              <input type="file" id="icon-input" accept="image/png,image/jpeg,image/webp"></label><span class="help">Square, at least 256×256.</span></div>
            <div class="field"><label class="label" for="l-name">App name</label><input class="input" id="l-name" name="name" maxlength="80" value="${esc(app.name)}"></div>
            <div class="field"><label class="label" for="l-summary">One-line summary</label><input class="input" id="l-summary" name="summary" maxlength="140" value="${esc(app.summary)}"></div>
            <div class="field"><label class="label" for="l-desc">Description</label><textarea class="input textarea" id="l-desc" name="description" rows="6" maxlength="10000">${esc(app.description)}</textarea></div>
            <div class="row2">
              <div class="field"><label class="label" for="l-cat">Category</label>${categoryFieldHTML(ctx.store.categories, app.category ?? "", "l-cat")}</div>
              <div class="field"><label class="label" for="l-home">Docs or homepage</label><input class="input" id="l-home" name="homepage" type="url" maxlength="300" value="${esc(app.homepage ?? "")}"></div>
            </div>
            <div class="form-actions"><button class="btn btn-secondary" type="submit">Save listing</button></div>
          </form>
        </section>

        <section class="card panel">
          <div class="panel-head"><h2>Publish from CI</h2><p>Releases can come straight from your pipeline with an API token.</p></div>
          <pre class="code"><code>- uses: vineetjk/kofra/integrations/github-action@main
  with:
    server: ${esc(storeOrigin)}
    token: \${{ secrets.KOFRA_TOKEN }}
    app: ${esc(slug)}
    version: \${{ github.ref_name }}
    files: |
      dist/*.msi
      dist/*.deb</code></pre>
          <a class="btn btn-secondary btn-sm" href="/account" data-link>${icon("key-round")}<span>Create an API token</span></a>
        </section>
      </div>
      <div class="manage-col">
        <section class="card panel">
          <div class="panel-head"><h2>Releases</h2></div>
          <div id="releases">${releaseList(app, can(ctx.user, "releases.withdraw"))}</div>
        </section>

        <section class="card panel">
          <div class="panel-head"><h2>Screenshots</h2><p>PNG, JPEG or WebP, up to 10 MB each. The first one leads the gallery.</p></div>
          <div class="shot-grid" id="shots"></div>
          <label class="btn btn-secondary btn-sm file-btn">${icon("image")}<span>Add screenshots</span><input type="file" id="shot-input" accept="image/png,image/jpeg,image/webp" multiple></label>
        </section>

      </div>
    </div>`;
  const $ = (id) => view.querySelector(`#${id}`);

  /* ---------- release upload ---------- */
  const pending = [];
  const renderPending = () => {
    $("pending").innerHTML = pending.map((p, i) => `<li>
      ${icon((OS[p.os] ?? OS.any).icon)}<span class="file-name">${esc(p.file.name)}</span><span class="text-muted num">${bytes(p.file.size)}</span>
      <select class="select select-sm" data-i="${i}" data-k="os" aria-label="Platform for ${esc(p.file.name)}">${OS_OPTIONS.map((o) => `<option value="${o}" ${o === p.os ? "selected" : ""}>${esc(OS[o]?.label ?? o)}</option>`).join("")}</select>
      <select class="select select-sm" data-i="${i}" data-k="arch" aria-label="CPU for ${esc(p.file.name)}">${ARCH_OPTIONS.map((a) => `<option value="${a}" ${a === p.arch ? "selected" : ""}>${a === "any" ? "Any CPU" : a}</option>`).join("")}</select>
      <button class="btn btn-ghost btn-icon btn-sm" type="button" data-remove="${i}" aria-label="Remove ${esc(p.file.name)}">${icon("x")}</button></li>`).join("");
  };
  const addFiles = (list) => {
    for (const file of list) {
      if (pending.some((p) => p.file.name === file.name)) continue;
      pending.push({ file, os: guessOs(file.name), arch: guessArch(file.name) });
    }
    renderPending();
  };
  $("files").addEventListener("change", (e) => { addFiles(e.target.files); e.target.value = ""; });
  const dz = $("dropzone");
  dz.addEventListener("dragover", (e) => { e.preventDefault(); dz.classList.add("over"); });
  dz.addEventListener("dragleave", () => dz.classList.remove("over"));
  dz.addEventListener("drop", (e) => { e.preventDefault(); dz.classList.remove("over"); addFiles(e.dataTransfer.files); });
  $("pending").addEventListener("change", (e) => { const s = e.target.closest("select"); if (s) pending[+s.dataset.i][s.dataset.k] = s.value; });
  $("pending").addEventListener("click", (e) => { const b = e.target.closest("[data-remove]"); if (b) { pending.splice(+b.dataset.remove, 1); renderPending(); } });

  $("release-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const form = e.target;
    const msg = $("release-msg");
    msg.innerHTML = "";
    const fail = (t) => { msg.innerHTML = `<div class="alert alert-danger">${icon("triangle-alert")}<span></span></div>`; msg.querySelector("span").textContent = t; };
    if (!form.version.checkValidity()) { form.version.focus(); return fail("Version: use something like 1.2.3"); }
    if (!pending.length) return fail("Add at least one file");
    const fd = new FormData();
    fd.append("version", form.version.value.trim());
    fd.append("channel", form.channel.value);
    fd.append("notes", form.notes.value);
    for (const p of pending) { fd.append(`os:${p.file.name}`, p.os); fd.append(`arch:${p.file.name}`, p.arch); }
    for (const p of pending) fd.append("files", p.file, p.file.name);
    const bar = $("progress");
    bar.hidden = false;
    $("release-submit").disabled = true;
    try {
      const r = await upload(`/api/v1/apps/${slug}/releases`, fd, (f) => bar.firstElementChild.style.width = `${Math.round(f * 100)}%`);
      toast(`Version ${r.version} is live`);
      ctx.navigate(`/manage/${slug}`, { replace: true });
    } catch (err) {
      fail(err instanceof ApiError ? `${err.message} ${err.detailText}`.trim() : "Upload failed");
    } finally {
      bar.hidden = true;
      $("release-submit").disabled = false;
    }
  });

  /* ---------- screenshots ---------- */
  const renderShots = () => {
    $("shots").innerHTML = app.screenshots.length
      ? app.screenshots.map((s) => `<div class="shot-item"><figure><img src="${esc(s.url)}" alt="${esc(s.caption ?? "")}" loading="lazy"><button class="btn btn-secondary btn-icon btn-sm" type="button" data-shot-del="${s.id}" aria-label="Delete screenshot">${icon("trash-2")}</button></figure>
          <p class="shot-caption ${s.caption ? "" : "is-empty"}" title="${esc(s.caption ?? "")}">${s.caption ? esc(s.caption) : "No alt text yet"}</p>
</div>`).join("")
      : `<p class="text-muted">No screenshots yet. Apps with screenshots get noticeably more installs.</p>`;
  };
  renderShots();
  $("shot-input").addEventListener("change", async (e) => {
    const fd = new FormData();
    for (const f of e.target.files) fd.append("files", f, f.name);
    e.target.value = "";
    try {
      const r = await api(`/api/v1/apps/${slug}/screenshots`, { method: "POST", form: fd });
      app.screenshots.push(...r.items);
      renderShots();
      toast(`${r.items.length} screenshot${r.items.length > 1 ? "s" : ""} added`);
    } catch (err) { toast(err.message, "error"); }
  });
  $("shots").addEventListener("click", async (e) => {
    const id = e.target.closest("[data-shot-del]")?.dataset.shotDel;
    if (!id) return;
    await api(`/api/v1/apps/${slug}/screenshots/${id}`, { method: "DELETE" });
    app.screenshots = app.screenshots.filter((s) => s.id !== id);
    renderShots();
  });

  /* ---------- listing and icon ---------- */
  $("icon-input").addEventListener("change", async (e) => {
    const fd = new FormData();
    fd.append("file", e.target.files[0], e.target.files[0].name);
    try {
      await api(`/api/v1/apps/${slug}/icon`, { method: "POST", form: fd });
      toast("Icon updated");
      ctx.navigate(`/manage/${slug}`, { replace: true });
    } catch (err) { toast(err.message, "error"); }
  });
  $("listing-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const body = Object.fromEntries(new FormData(e.target));
    try {
      await api(`/api/v1/apps/${slug}`, { method: "PATCH", body });
      toast("Listing saved");
    } catch (err) { toast(err instanceof ApiError ? `${err.message} ${err.detailText}` : "Couldn't save", "error"); }
  });

  $("releases").addEventListener("click", async (e) => {
    const back = e.target.closest("[data-rollback]")?.dataset.rollback;
    if (back) return showRollback(view, app, back, () => ctx.navigate(`/manage/${slug}`, { replace: true }));
    const again = e.target.closest("[data-restore]")?.dataset.restore;
    if (again) {
      const r = app.releases.find((x) => x.id === again);
      if (!confirm(`Release version ${r.version} again?`)) return;
      try {
        await api(`/api/v1/releases/${again}/restore`, { method: "POST" });
        toast(`Version ${r.version} is out again`);
        ctx.navigate(`/manage/${slug}`, { replace: true });
      } catch (err) { toast(err.message, "error"); }
      return;
    }
    const del = e.target.closest("[data-delete-release]")?.dataset.deleteRelease;
    if (del) {
      const r = app.releases.find((x) => x.id === del);
      if (!confirm(`Delete version ${r.version} permanently? The release and its files are removed and this can't be undone.`)) return;
      try {
        await api(`/api/v1/releases/${del}`, { method: "DELETE" });
        toast(`Version ${r.version} deleted`);
        ctx.navigate(`/manage/${slug}`, { replace: true });
      } catch (err) { toast(err.message, "error"); }
      return;
    }
    const id = e.target.closest("[data-yank]")?.dataset.yank;
    if (!id || !confirm("Withdraw this release? People won't be able to download it any more.")) return;
    try {
      await api(`/api/v1/releases/${id}/yank`, { method: "POST" });
      ctx.navigate(`/manage/${slug}`, { replace: true });
    } catch (err) { toast(err.message, "error"); }
  });
}

function suggestVersion(v) {
  if (!v) return "1.0.0";
  const m = v.match(/^(\d+)\.(\d+)\.(\d+)$/);
  return m ? `${m[1]}.${m[2]}.${+m[3] + 1}` : "";
}

function dialogIn(view, id) {
  let d = view.querySelector(`#${id}`);
  if (!d) { d = document.createElement("dialog"); d.className = "modal"; d.id = id; view.append(d); }
  return d;
}

/** Make an earlier version the newest again. Every newer live version is taken out of use. */
function showRollback(view, app, version, done) {
  const target = app.releases.find((r) => r.version === version);
  const newer = app.releases.filter((r) => r.state === "published" && r.publishedAt > target.publishedAt).map((r) => r.version);
  const d = dialogIn(view, "rollback-dialog");
  d.innerHTML = `<form novalidate><h2>Roll back to version ${esc(version)}?</h2>
    <p>${newer.length === 1 ? `Version ${esc(newer[0])} is` : `Versions ${newer.map(esc).join(", ")} are`} taken out of use, and everyone gets ${esc(version)} again. You can release ${newer.length === 1 ? "it" : "them"} again later from this list.</p>
    <div class="field"><label class="label" for="rollback-reason">Reason <span class="optional">(optional)</span></label>
      <textarea class="input textarea" id="rollback-reason" rows="2" maxlength="500" placeholder="For example: crashes on start for some people"></textarea>
      <p class="help">Shown beside the rolled-back version.</p></div>
    <div role="alert" class="dialog-msg"></div>
    <div class="form-actions"><button class="btn btn-ghost" type="button" data-close>Cancel</button><button class="btn btn-primary" type="submit">Roll back</button></div></form>`;
  const form = d.querySelector("form"), msg = d.querySelector(".dialog-msg");
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    try {
      await api(`/api/v1/apps/${app.slug}/rollback`, { method: "POST", body: { version, reason: form.querySelector("textarea").value.trim() || undefined } });
      d.close();
      toast(`Rolled back to version ${version}`);
      done();
    } catch (err) { msg.innerHTML = `<p class="check-line bad">${icon("triangle-alert")}<span></span></p>`; msg.querySelector("span").textContent = `${err.message} ${err.detailText ?? ""}`.trim(); }
  });
  d.querySelector("[data-close]").addEventListener("click", () => d.close());
  d.showModal();
}

function releaseList(app, isAdmin) {
  if (!app.releases.length) return `<p class="text-muted">No releases yet.</p>`;
  const STATE = { published: ["badge-success", "Live"], yanked: ["badge-danger", "Withdrawn"], deprecated: ["", "Deprecated"], rolled_back: ["badge-warning", "Rolled back"] };
  const live = app.releases.filter((r) => r.state === "published" && r.publishedAt);
  const hasNewerLive = (r) => r.publishedAt && live.some((x) => x.id !== r.id && x.publishedAt > r.publishedAt);
  const files = (r) => `<span class="file-icons" title="${esc(r.files.map((f) => platformLabel(f)).join("\n"))}">${[...new Set(r.files.map((f) => f.os))].map((os) => icon((OS[os] ?? OS.any).icon, "icon-sm")).join("")}<span>${r.files.length} ${r.files.length === 1 ? "file" : "files"}</span></span>`;
  return `<ul class="rel-list">
    ${app.releases.map((r) => `<li class="rel-row">
      <div class="rel-main">
        <div class="rel-title"><span class="ver">${esc(r.version)}</span>${r.channel !== "stable" ? `<span class="badge">${esc(r.channel)}</span>` : ""}<span class="badge badge-dot ${STATE[r.state]?.[0] ?? ""}">${STATE[r.state]?.[1] ?? esc(r.state)}</span></div>
        <div class="rel-meta"><span>${esc(date(r.publishedAt ?? r.createdAt))}</span>${files(r)}</div>
        ${r.state === "rolled_back" ? `<p class="help">Rolled back ${esc(date(r.rolledBackAt))}${r.rollbackNote ? `: ${esc(r.rollbackNote)}` : ""}</p>` : ""}
      </div>
      <div class="rel-actions">${["published", "deprecated"].includes(r.state) && hasNewerLive(r) ? `<button class="btn btn-ghost btn-sm" type="button" data-rollback="${esc(r.version)}">${icon("history", "icon-sm")}<span>Roll back to this</span></button>` : ""}${r.state === "rolled_back" ? `<button class="btn btn-ghost btn-sm" type="button" data-restore="${r.id}">${icon("refresh-cw", "icon-sm")}<span>Release again</span></button>` : ""}${isAdmin && r.state === "published" ? `<button class="btn btn-ghost btn-sm" type="button" data-yank="${r.id}">Withdraw</button>` : ""}<button class="btn btn-ghost btn-sm" type="button" data-delete-release="${r.id}">${icon("trash-2", "icon-sm")}<span>Delete</span></button></div>
    </li>`).join("")}</ul>`;
}
