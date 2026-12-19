import { api, date, esc, icon, timeAgo, toast } from "/assets/ui.js";

/** Admin token management: issue tokens colleagues can publish with via the
 *  API, without an account of their own. Tokens belong to the issuing admin. */
export async function render(view, ctx) {
  ctx.setTitle("Tokens");
  ctx.setCrumbs([["Admin"], ["Tokens"]]);
  const { items } = await api("/api/v1/admin/tokens");
  view.innerHTML = `
    <div class="page-head"><div><h1>Tokens</h1>
      <p>Issue a token for a colleague and they can publish through the API with it — no account or password needed. Tokens act as you, so treat them like passwords and revoke any you no longer trust.</p></div></div>
    <section class="card panel">
      <div class="panel-head"><h2>New token</h2><p>Name it after the colleague or script that will use it.</p></div>
      <form class="token-form" id="token-form">
        <input class="input" name="name" required maxlength="80" placeholder="Who it's for, e.g. Zhang Wei" aria-label="Token name">
        <select class="select" name="scope" aria-label="What it can do"><option value="publish">Publish and read</option><option value="read">Read only</option></select>
        <select class="select" name="days" aria-label="Expires"><option value="30">30 days</option><option value="90" selected>90 days</option><option value="365">1 year</option></select>
        <button class="btn btn-primary" type="submit">Create token</button>
      </form>
      <div id="new-token"></div>
    </section>
    <section class="card panel" style="margin-top:var(--s-6)">
      <div class="panel-head"><h2>All tokens</h2><p>Every token in the store, whoever it belongs to.</p></div>
      <div class="table-wrap"><table><thead><tr><th>Token</th><th>Access</th><th>Owner</th><th>Created</th><th>Expires</th><th>Last used</th><th></th></tr></thead>
      <tbody id="rows">${items.map(row).join("") || `<tr><td colspan="7" class="text-muted">No tokens yet.</td></tr>`}</tbody></table></div>
    </section>`;

  view.addEventListener("click", async (e) => {
    const revoke = e.target.closest("[data-revoke]")?.dataset.revoke;
    if (revoke && confirm("Revoke this token? Anything using it will stop working.")) {
      await api(`/api/v1/admin/tokens/${revoke}`, { method: "DELETE" });
      e.target.closest("tr").remove();
      toast("Token revoked");
    }
    const copy = e.target.closest("[data-copy]");
    if (copy) {
      await navigator.clipboard.writeText(copy.dataset.copy).then(() => toast("Copied"), () => toast("Copy it manually", "error"));
    }
  });
  view.querySelector("#token-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const f = e.target;
    try {
      const r = await api("/api/v1/admin/tokens", { method: "POST", body: { name: f.name.value.trim(), expiresInDays: Number(f.days.value), scopes: [f.scope.value] } });
      view.querySelector("#new-token").innerHTML = `<div class="alert alert-success new-token">${icon("key-round")}<div><b>Copy this token now. It won't be shown again.</b>
        <div class="token-value"><code>${esc(r.token)}</code><button class="btn btn-secondary btn-sm" type="button" data-copy="${esc(r.token)}">${icon("copy")}<span>Copy</span></button></div></div></div>`;
      f.reset();
      const list = (await api("/api/v1/admin/tokens")).items;
      view.querySelector("#rows").innerHTML = list.map(row).join("");
    } catch (err) {
      toast(err.message, "error");
    }
  });
}

const row = (t) => `<tr>
  <td><b>${esc(t.name)}</b><br><code class="text-muted">${esc(t.prefix)}…</code></td>
  <td>${t.scopes.includes("publish") ? "Publish and read" : "Read only"}</td>
  <td>${esc(t.owner.name || t.owner.email)}<br><span class="text-muted">${esc(t.owner.email)}</span></td>
  <td>${esc(date(t.createdAt))}</td>
  <td>${esc(date(t.expiresAt))}</td>
  <td>${t.lastUsedAt ? esc(timeAgo(t.lastUsedAt)) : "Never used"}</td>
  <td><button class="btn btn-ghost btn-sm" type="button" data-revoke="${t.id}">Revoke</button></td></tr>`;
