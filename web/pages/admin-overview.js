import { OS, api, compact, date, esc, icon, osLabel, url } from "/assets/ui.js";

const RANGES = [["30d", "30 days", "Last 30 days"], ["90d", "90 days", "Last 90 days"], ["1y", "1 year", "Last 12 months"]];

export async function render(view, ctx) {
  ctx.setTitle("Overview");
  ctx.setCrumbs([["Admin"], ["Overview"]]);
  let range = "30d";
  let s = await api(`/api/v1/stats?range=${range}`);
  const t = s.totals;

  view.innerHTML = `
    <div class="page-head"><div><h1>Overview</h1><p>How ${esc(ctx.store.name)} is being used.</p></div>
</div>
    <div class="kpis">
      ${kpi("Installs, 30 days", compact(t.downloads30d), `${compact(t.downloads)} all time`)}
      ${kpi("Apps", t.apps, `${t.releases} live releases`)}
      ${kpi("People", t.users, "active accounts")}
    </div>
    <div class="section-head stats-head">
      <h2>Installs</h2>
      <div class="head-actions">
        <div class="segmented seg-inline" role="radiogroup" aria-label="Time range">
          ${RANGES.map(([v, l]) => `<label><input type="radio" name="range" value="${v}" ${v === range ? "checked" : ""}>${l}</label>`).join("")}
        </div>
        <a class="btn btn-secondary btn-sm" id="export" href="${url(`/api/v1/stats.csv?range=${range}`)}" download>${icon("download")}<span>Export CSV</span></a>
      </div>
    </div>
    <div class="overview-grid" id="stats"></div>`;

  const draw = () => {
    const label = RANGES.find(([v]) => v === s.range)[2];
    const max = Math.max(1, ...s.daily.map((d) => d.n));
    const topMax = Math.max(1, ...s.topApps.map((a) => a.downloads));
    const osTotal = s.byOs.reduce((n, o) => n + o.downloads, 0) || 1;
    const per = s.step === "week" ? "week" : "day";
    view.querySelector("#stats").innerHTML = `
      <section class="card panel"><div class="panel-head"><h2>Installs per ${per}</h2><p>${esc(label)}: ${compact(s.totals.downloadsInRange)}</p></div>
        <div class="bars tall" role="img" aria-label="${s.totals.downloadsInRange} installs, ${esc(label.toLowerCase())}">${s.daily.map((d) => `<span style="--h:${Math.round((d.n / max) * 100)}%" title="${per === "week" ? "Week of " : ""}${esc(date(d.day))}: ${d.n}"></span>`).join("")}</div>
        <div class="bars-axis"><span>${esc(date(s.daily[0]?.day))}</span><span>${per === "week" ? "This week" : "Today"}</span></div>
      </section>
      <section class="card panel"><div class="panel-head"><h2>By platform</h2><p>Installs, ${esc(label.toLowerCase())}</p></div>
        <ul class="meter-list">${s.byOs.length ? s.byOs.map((o) => `<li>${icon((OS[o.os] ?? OS.any).icon, "icon-sm")}<span>${esc(osLabel(o.os))}</span>
          <div class="meter"><span style="width:${(o.downloads / osTotal) * 100}%"></span></div><span class="num text-muted">${Math.round((o.downloads / osTotal) * 100)}%</span></li>`).join("") : `<li class="text-muted">No installs yet</li>`}</ul>
      </section>
      <section class="card panel span-2"><div class="panel-head"><h2>Most installed apps</h2><p>${esc(label)}</p></div>
        <ol class="rank">${s.topApps.filter((a) => a.downloads).map((a) => `<li><a href="/apps/${esc(a.slug)}" data-link>${esc(a.name)}</a>
          <div class="meter"><span style="width:${(a.downloads / topMax) * 100}%"></span></div><span class="num">${compact(a.downloads)}</span></li>`).join("") || `<li class="text-muted">No installs yet</li>`}</ol>
      </section>`;
    view.querySelector("#export").href = url(`/api/v1/stats.csv?range=${s.range}`);
  };
  draw();

  view.addEventListener("change", async (e) => {
    if (e.target.name !== "range") return;
    range = e.target.value;
    const next = await api(`/api/v1/stats?range=${range}`);
    if (next.range !== range) return; // a newer choice won
    s = next;
    draw();
  });

}


const kpi = (label, value, sub) => `<div class="card kpi"><span>${esc(label)}</span><b class="num">${esc(value)}</b><small>${esc(sub)}</small></div>`;
