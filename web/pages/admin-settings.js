import { ApiError, api, esc, icon, toast, typeOf } from "/assets/ui.js";
import { mountAppearance } from "/assets/pages/appearance.js";
import { mountBanners } from "/assets/pages/settings-banners.js";
import { mountCategories } from "/assets/pages/settings-categories.js";

export async function render(view, ctx) {
  ctx.setTitle("Settings");
  ctx.setCrumbs([["Admin"], ["Settings"]]);
  const s = await api("/api/v1/store/settings");
  const p = s.policy;
  view.innerHTML = `
    <div class="page-head"><div><h1>Settings</h1><p>How ${esc(s.name)} looks and who can do what.</p></div></div>
    <div class="settings-layout">
    <div class="settings-main">
    <form id="form" class="settings">
      <section class="card panel" id="store"><div class="panel-head"><h2>Store</h2></div>
        <div class="field"><label class="label" for="name">Store name</label><input class="input" id="name" name="name" maxlength="80" value="${esc(s.name)}"></div>
        <div class="field"><label class="label" for="tagline">Description</label><input class="input" id="tagline" name="tagline" maxlength="160" value="${esc(s.tagline ?? "")}"></div>
        <div class="field"><label class="label" for="support">Support email</label><input class="input" id="support" name="supportEmail" type="email" value="${esc(s.supportEmail ?? "")}"></div>
        <label class="switch-row"><input type="checkbox" name="poweredByFooter" ${s.poweredByFooter === false ? "" : "checked"}><span><b>Show "Built with love by Kofra"</b><small>A small credit at the end of each page.</small></span></label>
        <label class="switch-row"><input type="checkbox" name="leaderboard" ${s.leaderboard === false ? "" : "checked"}><span><b>Show the leaderboard</b><small>The Top charts page ranking apps by downloads and rating. Turn it off to hide it from the navigation.</small></span></label>
      </section>
      <section class="card panel" id="logo-card"><div class="panel-head"><h2>Logo</h2></div>
        <div class="logo-field">
          <div class="logo-preview" id="logo-preview"></div>
          <div>
            <input type="file" id="logo-file" accept="image/png,image/jpeg,image/webp,image/svg+xml" hidden>
            <button class="btn btn-secondary btn-sm" type="button" id="logo-pick">${icon("upload")}<span>Upload logo</span></button>
            <button class="btn btn-ghost btn-sm" type="button" id="logo-remove" ${s.logo ? "" : "hidden"}>Remove</button>
          </div>
        </div>
        <p class="help">PNG, JPEG, WebP or SVG, up to 512 KB. Any shape works. A square icon sits beside the store name. A wide logo, such as a wordmark, replaces the name. Use a transparent background so it suits light and dark themes.</p>
        <div id="logo-msg" role="alert"></div>
      </section>

      <section class="card panel appearance" id="appearance"></section>

      <section class="card panel" id="access"><div class="panel-head"><h2>Access</h2></div>
        <label class="switch-row"><input type="checkbox" name="requireSignIn" ${p.requireSignIn || s.signInForced ? "checked" : ""} ${s.signInForced ? "disabled" : ""}><span><b>Require sign-in to browse and download</b><span class="help">"Turn off to let anyone on your network see and download apps."</span></span></label>
        <div class="field"><label class="label" for="max">Largest file people can upload</label>
          <div class="input-group"><input class="input num" id="max" name="maxUploadMb" type="number" min="1" max="65536" value="${Math.round(p.maxUploadBytes / 1024 ** 2)}"><span class="addon addon-end">MB</span></div></div>
      </section>

      <section class="card panel" id="sign-in"><div class="panel-head"><h2>Sign-in</h2></div>
        <ul class="facts">
          <li>${icon("key-round")}<span><b>Email and password</b><span class="help">Always on, for accounts added on the People page.</span></span><span class="badge badge-success badge-dot">On</span></li>
          <li>${icon("layers")}<span><b>Database</b><span class="help">SQLite database file, stored with the server's data.</span></span></li>
        </ul>
        <p class="help">App types accepted: ${s.enabledAppTypes.map((t) => esc(typeOf(t).label)).join(", ")}.</p>
      </section>

      <section class="card panel" id="storage"><div class="panel-head"><h2>File storage</h2></div>
        <p>Release files are kept on this server's disk, in the data folder.</p>
      </section>
      <div class="form-actions settings-save"><span class="help">Changes apply to everyone as soon as you save.</span><button class="btn btn-primary" type="submit">Save settings</button></div>
    </form>

    <section class="card panel settings-block" id="categories"></section>
    <section class="card panel settings-block" id="banners"></section>

    </div>
    ${rail(s)}
    </div>`;

  const form = view.querySelector("#form");
  const appearance = await mountAppearance(view.querySelector("#appearance"), s);

  mountLogo(view, s);
  mountCategories(view.querySelector("#categories"), s.categories);
  await mountBanners(view.querySelector("#banners"), s.home);
  mountRail(view);

  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    const f = new FormData(form);
    try {
      await api("/api/v1/store", {
        method: "PATCH",
        body: {
          name: f.get("name"),
          tagline: f.get("tagline") || null,
          supportEmail: f.get("supportEmail") || null,
          poweredByFooter: f.has("poweredByFooter"),
          leaderboard: f.has("leaderboard"),
          theme: appearance.value(),
          policy: { requireSignIn: f.has("requireSignIn"), maxUploadBytes: Number(f.get("maxUploadMb")) * 1024 ** 2 },
        },
      });
      toast("Settings saved");
      setTimeout(() => location.reload(), 600);
    } catch (err) {
      toast(err instanceof ApiError ? `${err.message} ${err.detailText}` : "Couldn't save", "error");
    }
  });
}

/* Logo upload. The browser measures the image so the store knows whether it is square, wide or tall. */
function mountLogo(view, s) {
  const preview = view.querySelector("#logo-preview"), msg = view.querySelector("#logo-msg");
  const file = view.querySelector("#logo-file"), remove = view.querySelector("#logo-remove");
  const show = (logo) => {
    preview.innerHTML = logo ? `<img src="${esc(logo.url)}" alt="Current logo">` : `<span class="text-muted">Using the Kofra mark</span>`;
    remove.hidden = !logo;
  };
  const say = (text, bad) => { msg.innerHTML = text ? `<p class="check-line ${bad ? "bad" : "ok"}">${icon(bad ? "triangle-alert" : "circle-check")}<span></span></p>` : ""; if (text) msg.querySelector("span").textContent = text; };
  show(s.logo);
  view.querySelector("#logo-pick").addEventListener("click", () => file.click());
  file.addEventListener("change", async () => {
    const f = file.files[0];
    file.value = "";
    if (!f) return;
    say("");
    if (f.size > 512 * 1024) return say("That file is over 512 KB. Export a smaller one.", true);
    const url = URL.createObjectURL(f);
    try {
      const dims = await new Promise((res, rej) => {
        const img = new Image();
        img.onload = () => res({ w: img.naturalWidth || 256, h: img.naturalHeight || 256 });
        img.onerror = () => rej(new Error("That file isn't a readable image."));
        img.src = url;
      });
      const body = new FormData();
      body.append("width", String(dims.w)); body.append("height", String(dims.h));
      body.append("file", f);
      const r = await api("/api/v1/store/logo", { method: "POST", form: body });
      show(r.logo);
      say("Logo updated. Reloading…");
      setTimeout(() => location.reload(), 700);
    } catch (err) {
      say(err instanceof ApiError ? `${err.message} ${err.detailText}`.trim() : String(err.message || err), true);
    } finally { URL.revokeObjectURL(url); }
  });
  remove.addEventListener("click", async () => {
    try { await api("/api/v1/store/logo", { method: "DELETE" }); show(null); say("Logo removed. Reloading…"); setTimeout(() => location.reload(), 700); }
    catch (err) { say(err instanceof ApiError ? err.message : "Couldn't remove the logo", true); }
  });
}

/* ---------- the right-hand column: where things are, and how the store is set up at a glance ---------- */

const SECTIONS = [
  ["store", "settings", "Store"], ["categories", "layers", "Categories"], ["logo-card", "image", "Logo"], ["appearance", "palette", "Appearance"],
  ["access", "shield-check", "Access"], ["sign-in", "key-round", "Sign-in"], ["storage", "archive", "File storage"],
  ["banners", "megaphone", "Home banners"],
];

function rail(s) {
  const p = s.policy;
  const glance = [
    ["lock", "Sign-in to browse", p.requireSignIn ? "Required" : "Not required"],
    ["layers", "Categories", s.categories?.length ? String(s.categories.length) : "None defined"],
    ["archive", "Files", "This server's disk"],
  ];
  return `<aside class="settings-rail" aria-label="Settings sections">
    <nav class="settings-toc"><p class="rail-title">On this page</p>
      ${SECTIONS.map(([id, ic, label]) => `<a href="#${id}" data-section="${id}">${icon(ic, "icon-sm")}<span>${label}</span></a>`).join("")}</nav>
    <div class="settings-glance"><p class="rail-title">At a glance</p>
      <dl>${glance.map(([ic, k, v, on]) => `<div>${icon(ic, "icon-sm")}<dt>${k}</dt><dd>${on === undefined ? esc(v) : `<span class="dot ${on ? "on" : ""}"></span>${esc(v)}`}</dd></div>`).join("")}</dl>
    </div>
  </aside>`;
}

function mountRail(view) {
  const links = [...view.querySelectorAll("[data-section]")];
  const scroller = document.getElementById("scroll") ?? document.scrollingElement;
  const go = (id, smooth) => {
    const target = view.querySelector(`#${CSS.escape(id)}`);
    if (!target) return;
    target.scrollIntoView({ behavior: smooth ? "smooth" : "auto", block: "start" });
    history.replaceState(null, "", `#${id}`);
  };
  for (const a of links) a.addEventListener("click", (e) => { e.preventDefault(); go(a.dataset.section, true); });
  // Highlight the section being read: the last one whose top has passed the upper third of the screen.
  const sections = links.map((a) => view.querySelector(`#${a.dataset.section}`)).filter(Boolean);
  const mark = () => {
    if (!view.isConnected) return scroller.removeEventListener("scroll", mark);
    const line = (scroller === document.scrollingElement ? 0 : scroller.getBoundingClientRect().top) + 140;
    let active = sections[0];
    for (const sec of sections) if (sec.getBoundingClientRect().top <= line) active = sec;
    for (const a of links) a.toggleAttribute("aria-current", a.dataset.section === active?.id);
  };
  scroller.addEventListener("scroll", mark, { passive: true });
  mark();
  if (location.hash) setTimeout(() => go(location.hash.slice(1), false), 50);
}
