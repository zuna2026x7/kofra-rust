import { ApiError, api, esc, icon, toast } from "/assets/ui.js";

/*
 * Settings › Categories. The admin-defined category list shown in the
 * sidebar (under /group/<name>) and offered when publishing or editing an
 * app. Renaming a category moves its apps along; deleting one only removes
 * it from the list — apps keep their category text.
 */

export function mountCategories(el, initial) {
  let rows = (initial ?? []).map((name) => ({ name, original: name }));

  el.innerHTML = `
    <div class="panel-head"><h2>${icon("layers")} Categories</h2>
      <p>Your own categories for the store, such as by team or purpose. They appear in the sidebar, and publishers pick from this list. Leave the list empty to let publishers type a category freely.</p></div>
    <div data-list></div>
    <div class="q-foot"><button class="btn btn-secondary btn-sm" type="button" data-add>${icon("plus")}<span>Add a category</span></button></div>
    <p class="help">Renaming a category moves its apps to the new name. Deleting one only removes it from this list and the sidebar; apps keep their category text.</p>
    <div data-msg role="alert"></div>
    <div class="form-actions"><span class="help">Everyone sees changes as soon as you save.</span><button class="btn btn-primary" type="button" data-save>Save categories</button></div>`;

  const list = el.querySelector("[data-list]");
  const draw = () => {
    list.innerHTML = rows.length ? rows.map((r, i) => `
      <div class="field" style="display:flex;gap:8px;align-items:center">
        <input class="input" data-name="${i}" maxlength="40" value="${esc(r.name)}" placeholder="Category name" aria-label="Category name">
        <button class="btn btn-ghost btn-icon btn-sm" type="button" data-move="-1" data-i="${i}" ${i === 0 ? "disabled" : ""} aria-label="Move up">${icon("chevron-down", "icon-sm flip")}</button>
        <button class="btn btn-ghost btn-icon btn-sm" type="button" data-move="1" data-i="${i}" ${i === rows.length - 1 ? "disabled" : ""} aria-label="Move down">${icon("chevron-down", "icon-sm")}</button>
        <button class="btn btn-ghost btn-icon btn-sm" type="button" data-delete data-i="${i}" aria-label="Remove">${icon("trash-2", "icon-sm")}</button>
      </div>`).join("")
      : `<p class="help">No categories yet. Publishers type a category freely until you add some.</p>`;
    el.querySelector("[data-add]").disabled = rows.length >= 50;
  };
  draw();

  list.addEventListener("input", (e) => {
    const i = e.target.dataset?.name;
    if (i !== undefined) rows[Number(i)].name = e.target.value;
  });
  el.addEventListener("click", async (e) => {
    const btn = e.target.closest("button");
    if (!btn) return;
    if (btn.hasAttribute("data-add")) {
      rows.push({ name: "", original: null });
      draw();
      list.querySelector(`[data-name="${rows.length - 1}"]`)?.focus();
    } else if (btn.hasAttribute("data-delete")) {
      rows.splice(Number(btn.dataset.i), 1);
      draw();
    } else if (btn.hasAttribute("data-move")) {
      const i = Number(btn.dataset.i), j = i + Number(btn.dataset.move);
      [rows[i], rows[j]] = [rows[j], rows[i]];
      draw();
    } else if (btn.hasAttribute("data-save")) {
      const msg = el.querySelector("[data-msg]");
      const kept = rows.map((r) => ({ name: r.name.trim(), original: r.original })).filter((r) => r.name);
      const seen = new Set();
      for (const r of kept) {
        if (seen.has(r.name.toLowerCase())) {
          msg.innerHTML = `<p class="check-line bad">${icon("triangle-alert")}<span>Category names must be unique</span></p>`;
          return;
        }
        seen.add(r.name.toLowerCase());
      }
      const categoryRenames = {};
      for (const r of kept) if (r.original && r.original !== r.name) categoryRenames[r.original] = r.name;
      btn.disabled = true;
      try {
        await api("/api/v1/store", { method: "PATCH", body: { categories: kept.map((r) => r.name), categoryRenames } });
        toast("Categories saved");
        setTimeout(() => location.reload(), 600);
      } catch (err) {
        btn.disabled = false;
        msg.innerHTML = `<p class="check-line bad">${icon("triangle-alert")}<span></span></p>`;
        msg.querySelector("span").textContent = err instanceof ApiError ? `${err.message} ${err.detailText}`.trim() : "Couldn't save";
      }
    }
  });
}
