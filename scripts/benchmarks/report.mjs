const roster = ["bay", "chrome", "dia", "helium", "ardia"];
const labels = { bay: "Bay", chrome: "Google Chrome", dia: "Dia", helium: "Helium", ardia: "Ardia" };
const groups = [
  { title: "Idle CPU", ids: ["idle-cpu-1-steady", "idle-cpu-1", "idle-cpu-20-steady", "idle-cpu-20"] },
  { title: "Cold launch → window on screen", ids: ["launch-window"] },
  { title: "New window → first paint", ids: ["newwindow"] },
  { title: "Cold launch → page painted", ids: ["launch-link"] },
  { title: "Idle wakeups", ids: ["idle-wakeups-1-steady", "idle-wakeups-1", "idle-wakeups-20-steady", "idle-wakeups-20"] },
  { title: "Tab switch → shown", ids: ["switch"] },
  { title: "Memory", ids: ["memory-1", "memory-10", "memory-20", "memory-closed"] },
  { title: "New tab → first paint", ids: ["newtab"] },
  { title: "Cold launch → restored tab painted", ids: ["launch-restore"] },
];
const escape = (value) => String(value ?? "").replace(/[&<>"']/g, (char) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[char]);
const number = (value) => new Intl.NumberFormat("en", { maximumFractionDigits: 2 }).format(value);
const measured = (value) => value?.n > 0 && Number.isFinite(value.median) && value.median >= 0;
const better = (a, b, row) => (row.lowerIsBetter ? a < b : a > b);

function verdict(row) {
  const ours = row.browsers.bay;
  const rivals = roster.filter((name) => name !== "bay" && measured(row.browsers[name]));
  if (!measured(ours)) return { figure: "Not measured", line: "Bay has no valid sample for this row." };
  if (!rivals.length) return { figure: `${number(ours.median)} ${row.unit}`, line: "No measured rival for this row." };
  const fastest = rivals.reduce((a, b) => (better(row.browsers[b].median, row.browsers[a].median, row) ? b : a));
  const other = row.browsers[fastest];
  const equal = ours.median === other.median;
  const wins = better(ours.median, other.median, row);
  const overlap =
    Number.isFinite(ours.min) &&
    Number.isFinite(ours.max) &&
    Number.isFinite(other.min) &&
    Number.isFinite(other.max) &&
    ours.min <= other.max &&
    other.min <= ours.max;
  return {
    figure: `${number(ours.median)} ${row.unit}`,
    line: equal ? `Bay ties ${labels[fastest]} on median.` : `Bay's median is ${wins ? "better" : "worse"} than ${labels[fastest]}, the best measured rival.`,
    note: overlap ? "Measured ranges overlap." : "Measured ranges do not overlap.",
  };
}

function table(rows) {
  return `<div class="scroll"><table><caption>Median, range and sample count for every browser</caption><thead><tr><th scope="col">Case</th>${roster.map((name) => `<th scope="col">${labels[name]}</th>`).join("")}</tr></thead><tbody>${rows
    .map((row) => {
      const available = roster.map((name) => row.browsers[name]).filter(measured);
      const best = available.reduce((result, value) => (result === null || better(value.median, result, row) ? value.median : result), null);
      return `<tr><th scope="row">${escape(row.label)} <small>${escape(row.unit)}</small></th>${roster
        .map((name) => {
          const cell = row.browsers[name];
          if (!measured(cell)) return `<td title="${escape(cell?.note ?? "No valid samples")}">Not measured</td>`;
          return `<td class="${cell.median === best ? "best" : ""}">${number(cell.median)}<small>${number(cell.min)}–${number(cell.max)}, n=${cell.n}${cell.median === best ? "; best median" : ""}</small></td>`;
        })
        .join("")}</tr>`;
    })
    .join("")}</tbody></table></div>`;
}

function card(group, byId) {
  const rows = group.ids.map((id) => byId.get(id)).filter(Boolean);
  if (!rows.length)
    return `<article class="card"><h2>${escape(group.title)}</h2><p class="figure missing">Not measured</p><p>No valid samples yet.</p></article>`;
  const first = rows[0];
  const call = verdict(first);
  let body;
  if (group.ids.length > 1) {
    const comparable = rows.filter((row) => measured(row.browsers.bay) && roster.some((name) => name !== "bay" && measured(row.browsers[name])));
    const wins = comparable.filter((row) =>
      roster.every((name) => !measured(row.browsers[name]) || !better(row.browsers[name].median, row.browsers.bay.median, row)),
    );
    body = `<p class="figure">${wins.length}<span> / ${comparable.length}</span></p><p>Cases where Bay has the best median, including ties.</p>${table(rows)}`;
  } else {
    const max = Math.max(...roster.map((name) => (measured(first.browsers[name]) ? first.browsers[name].median : 0)), 1);
    body = `<p class="figure">${escape(call.figure)}</p><p>${escape(call.line)}</p><p class="muted">${escape(call.note)}</p><div class="lanes" aria-hidden="true">${roster
      .map((name) => {
        const cell = first.browsers[name];
        return `<div class="lane ${name}"><div>${labels[name]}<span>${measured(cell) ? `${number(cell.median)} ${escape(first.unit)}` : "Not measured"}</span></div><div class="track"><i style="width:${measured(cell) ? ((cell.median / max) * 100).toFixed(3) : 0}%"></i></div></div>`;
      })
      .join("")}</div><details><summary>All samples</summary>${table(rows)}</details>`;
  }
  return `<article class="card ${group.ids.length > 1 ? "wide" : ""}"><h2>${escape(group.title)}</h2>${body}<p class="foot">Median over runs. ${first.lowerIsBetter ? "Lower" : "Higher"} is better.</p></article>`;
}

export function renderReport(bench) {
  if (!Array.isArray(bench.rows) || !bench.rows.length) throw new Error("No measured rows. Run the benchmark before generating a report");
  const byId = new Map(bench.rows.map((row) => [row.id, row]));
  const machine = Object.entries(bench.machine ?? {})
    .map(([key, value]) => `${key}: ${value}`)
    .join(", ");
  const versions = roster.map(
    (name) =>
      `${labels[name]} ${bench.browsers?.[name]?.version ?? "not measured"}${bench.browsers?.[name]?.chromium ? `, Chromium ${bench.browsers[name].chromium}` : ""}`,
  );
  return `<!doctype html>
<html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Bay browser benchmarks</title>
<style>
:root{font-family:"Avenir Next",Avenir,system-ui,sans-serif;color:#201e18;background:#edc779;font-size:15px;line-height:1.5}*{box-sizing:border-box}body{margin:0}main{max-width:1440px;margin:auto;padding:56px 30px}header{margin-bottom:42px;max-width:900px}h1{font-size:clamp(64px,9vw,124px);letter-spacing:-.07em;line-height:1;margin:12px 0 24px;font-weight:850}h2{font-size:20px;line-height:1.2;margin:0 0 24px;letter-spacing:-.035em}p{margin:10px 0;max-width:76ch}a{color:inherit;text-underline-offset:4px}.legend{display:flex;flex-wrap:wrap;gap:10px 24px;padding:0;list-style:none}.legend li:before{content:"";display:inline-block;width:10px;height:10px;background:var(--color);margin-right:8px;border-radius:50%}.bay{--color:#205b42}.chrome{--color:#a66027}.dia{--color:#5e6cb0}.helium{--color:#5d8c8f}.ardia{--color:#965770}.cards{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:16px}.card{background:#faf2df;border:1.5px solid #494332;border-radius:9px;padding:24px;min-width:0;display:flex;flex-direction:column}.wide{grid-column:span 2}.figure{font-size:clamp(32px,3.5vw,55px);letter-spacing:-.055em;font-weight:800;line-height:1.1;margin:0 0 14px}.figure span{font-size:.6em;color:#665d49}.missing{font-size:32px}.muted,.foot{color:#655d49;font-size:13px}.lanes{margin:24px 0}.lane{margin-bottom:14px}.lane>div:first-child{display:flex;justify-content:space-between;gap:10px;font-size:13px}.track{height:7px;background:#e7ddc5;margin-top:5px;border-radius:2px}.track i{height:100%;display:block;background:var(--color);border-radius:2px}.foot{margin-top:auto;padding-top:20px}.scroll{overflow-x:auto}table{border-collapse:collapse;width:100%;font-size:12px;text-align:right;margin:18px 0}caption{text-align:left;color:#655d49;font-size:12px;margin-bottom:8px}th,td{padding:10px 6px;border-bottom:1px solid #d1c6ad;vertical-align:top}th:first-child{text-align:left;min-width:140px}small{display:block;font-size:10px;color:#655d49;font-weight:400;white-space:nowrap}.best{font-weight:800;color:#205b42}summary{cursor:pointer;text-decoration:underline;text-underline-offset:4px}details{margin-top:12px}footer{border-top:1.5px solid #494332;margin-top:36px;padding-top:24px}footer li{margin:9px 0;max-width:90ch}code{overflow-wrap:anywhere}a:focus-visible,summary:focus-visible{outline:3px solid #205b42;outline-offset:5px}@media(max-width:1000px){.cards{grid-template-columns:repeat(2,minmax(0,1fr))}}@media(max-width:650px){main{padding:30px 16px}.cards{display:block}.card{margin-bottom:14px;padding:20px}.figure{font-size:42px}}@media print{body{background:white}.card{break-inside:avoid}details{display:block}.cards{display:block}}
</style><main><header><a href="#method">How we measure</a><h1>Benchmarks.</h1><p>Bay against Chrome, Dia, Helium and Ardia. Same Mac, same script, same pages.</p><p>${escape(bench.date)}. ${escape(machine)}</p><ul class="legend">${roster.map((name) => `<li class="${name}">${labels[name]}</li>`).join("")}</ul>${bench.sample ? "<p><strong>Synthetic test data. Not measured.</strong></p>" : ""}</header>
<section class="cards" aria-label="Browser comparison">${groups.map((group) => card(group, byId)).join("")}</section>
<footer id="method"><h2>The method</h2><p>Every figure is a median. Ranges and sample counts remain visible. Missing results stay unmeasured. Rows where Bay loses remain on the board.</p><p>${escape(machine)}</p><ul>${versions.map((version) => `<li>${escape(version)}</li>`).join("")}</ul><details><summary>The small print</summary><ul>${(bench.notes ?? []).map((note) => `<li>${escape(note)}</li>`).join("")}</ul><p>Harness ${escape(bench.harness)}. Source <code>${escape(bench.source ?? "not recorded")}</code>. Adapter <code>${escape(bench.adapter ?? "not recorded")}</code>.</p></details><p><a href="https://github.com/ardia-browser/ardia/blob/main/scripts/benchmarks/perf/vs-browsers.md">Ardia's full benchmark method</a></p></footer></main></html>`;
}
