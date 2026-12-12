// The HTML is static. Database strings only enter text nodes and explicitly
// encoded local links. Navigation uses fragments so install IDs stay out of history requests.
export const page = (nonce: string) => `<!doctype html>
<html lang="en"><head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Bay telemetry</title>
<style>
:root{color-scheme:light dark;--base:light-dark(#fafcff,#121b25);--ink:light-dark(#142e40,#ebf4ff);--rule:light-dark(#dbe4ed,#344656);
--accent:light-dark(#095eaa,#82c1ff);--soft:light-dark(#e4f0fd,#1c384e);--muted:light-dark(#536b7c,#b4c7d6)}
*{box-sizing:border-box}
body{margin:0;background:var(--base);color:var(--ink);font:15px/1.5 system-ui,sans-serif;font-variant-numeric:tabular-nums}
header,main{max-width:1260px;margin:auto;padding:24px 4vw}
header{display:flex;justify-content:space-between;align-items:baseline;padding-bottom:12px}
strong{font-size:22px;letter-spacing:-.6px}
a{color:var(--accent);text-underline-offset:.2em}
nav{display:flex;gap:.2rem;flex-wrap:wrap}
nav a{padding:6px 10px;color:var(--muted);text-decoration:none;border-radius:7px}
nav a[aria-current],nav a:hover{background:var(--soft);color:var(--accent)}
main{padding-top:0}
h1{font-size:clamp(28px,4vw,46px);letter-spacing:-.035em;line-height:1.1;margin:44px 0 10px}
p,small{color:var(--muted);max-width:76ch;margin:0 0 24px}
section{overflow:auto;max-height:68vh}
table{border-collapse:collapse;text-align:left;font-size:14px;width:100%}
th{position:sticky;top:0;background:var(--base);color:var(--muted);font-weight:550;white-space:nowrap}
td,th{padding:12px;border-bottom:1px solid var(--rule);vertical-align:top}
td{min-width:80px;max-width:52ch;overflow-wrap:anywhere;white-space:pre-line}
td[data-field=description],td[data-field=latest_stack],td[data-field=props]{min-width:min(42ch,65vw)}
td[data-field=day],td[data-field=time],td[data-field=install_id]{white-space:nowrap}
td[data-field=install_id] i{display:inline-block;width:16px;height:16px;border-radius:50%;vertical-align:middle;margin-right:7px}
tr:hover td{background:var(--soft)}
.worse{color:light-dark(#b23517,#ff9a84);font-weight:700}
figure{margin:28px 0;display:flex;height:145px;gap:clamp(2px,.5vw,8px);align-items:flex-end;border-bottom:1px solid var(--rule)}
figure span{flex:1;background:var(--accent);border-radius:4px 4px 0 0;min-height:1px}
figure span:hover{opacity:.65}
figure+small{display:flex;justify-content:space-between;max-width:none}
</style></head><body>
<header><strong>Bay telemetry</strong><small>All times in UTC</small></header>
<main><nav aria-label="Reports"></nav><h1></h1><p></p><div id="chart"></div>
<section aria-live="polite" tabindex="0" aria-label="Results"></section></main>
<script nonce="${nonce}">
const views={
  health:['Health','Daily launches and session health over 14 days. The bars show launches.','launches'],
  errors:['Errors','Crashes by signature and build over 14 days. Each stack comes from the most recent report.'],
  freezes:['Freezes','Stalls over 14 days grouped by signature and build.'],
  processes:['Page exits','Page process failures by reason over 14 days.'],
  logs:['Logs','The latest 100 warnings and errors over 14 days.'],
  performance:['Performance','Mean and peak of each reported measurement by version over 14 days.'],
  regressions:['Regressions','Mean of each metric for the two most recently introduced builds per OS and channel over 14 days. Higher values are marked worse.'],
  users:['Users','Daily active copies over 60 days. Weekly and monthly totals count first activity in each calendar period.','active'],
  retention:['Retention','Share of opted-in installs that launched again seven days later, for days with a complete follow-up window.','retained_pct'],
  people:['People','The 100 most recently active anonymous installs over 14 days. Select a name to inspect sessions.'],
  timeline:['Timeline','Most recent 250 events for this install over 14 days, grouped by session ID.'],
  feedback:['Feedback','Latest 100 completed reports. Attachments expire after 180 days.'],
  settings:['Settings','Choices from the most recent daily snapshot for each install over 14 days.'],
  usage:['Usage','90 days of completed daily summaries. Each install contributes at most once per day to each count of install-days.'],
  buckets:['Distributions','90 days of timing samples by bucket, version and OS.'],
  website:['Website','Page views, download clicks, script errors and largest contentful paint over 14 days. The bars show page views.','views'],
  capacity:['Storage','Estimated event, index, log and daily ping writes dated today. Delayed uploads, rollups and deletions can change actual usage.']
};
function node(tag,text){const n=document.createElement(tag);if(text!==undefined)n.textContent=text;return n}
function link(text,href){const n=node('a',text);n.href=href;return n}
function person(id){
 const tail=id.slice(-6),byte=i=>parseInt(tail.slice(i,i+2),16)%8;
 const adjective=['Amber','Bright','Calm','Daring','Gentle','Merry','Quiet','Swift'][byte(0)];
 const animal=['Badger','Finch','Fox','Heron','Lynx','Otter','Panda','Seal'][byte(2)];
 const colors=['#00796B','#0288D1','#3949AB','#6A1B9A','#AD1457','#D84315','#F9A825','#66BB6A'];
 const badge=node('i');
 badge.style.background='linear-gradient(135deg,'+[0,2,4].map(i=>colors[(byte(4)+i)%8]).join(',')+')';
 const anchor=link(adjective+' '+animal,'#timeline/'+encodeURIComponent(id));anchor.prepend(badge);anchor.title=id;
 return anchor
}
function chart(rows,field){
 const data=rows.slice().reverse(),max=Math.max(...data.map(r=>r[field]),1);
 const bars=node('figure'),caption=node('small');
 bars.setAttribute('aria-label',field.replaceAll('_',' ')+' by day');
 for(const row of data){const bar=node('span');bar.style.height=100*row[field]/max+'%';bar.title=row.day+' · '+row[field];bars.append(bar)}
 caption.append(node('span',data[0].day),node('span',field.replaceAll('_',' ')),node('span',data.at(-1).day));
 document.querySelector('#chart').replaceChildren(bars,caption)
}
function table(rows){
 const table=node('table'),head=table.createTHead().insertRow(),body=table.createTBody();
 for(const key of Object.keys(rows[0]))head.append(node('th',key.replaceAll('_',' ')));
 for(const row of rows){
  const tr=body.insertRow();
  for(const [key,value] of Object.entries(row)){
   const td=tr.insertCell();td.dataset.field=key;
   if(key==='install_id'&&value)td.append(person(value));
   else if(key==='attachments'){
    for(const file of JSON.parse(value))td.append(link(file.name,'/dash/files/'+encodeURIComponent(row.id)+'/'+encodeURIComponent(file.name)),node('br'))
   } else td.textContent=value??'—';
   if(key==='trend'&&value==='Worse')td.className='worse'
  }
 }
 return table
}
const nav=document.querySelector('nav'),output=document.querySelector('section');
for(const [name,[title]] of Object.entries(views))if(name!=='timeline')nav.append(link(title,'#'+name));
let current;
async function load(){
 const [key,id]=location.hash.slice(1).split('/'),name=Object.hasOwn(views,key)?key:'health';
 const [title,summary,field]=views[name];
 current?.abort();current=new AbortController();
 for(const a of nav.children){if(a.hash==='#'+name)a.setAttribute('aria-current','page');else a.removeAttribute('aria-current')}
 document.querySelector('h1').textContent=title;
 document.querySelector('p').textContent=summary;
 document.querySelector('#chart').replaceChildren();output.textContent='Loading…';
 try{
  const res=await fetch('/dash/api/'+name+(id?'?id='+encodeURIComponent(id):''),{signal:current.signal});
  if(!res.ok)throw new Error();
  const rows=await res.json();
  if(!rows.length){output.textContent='No matching records in this period.';return}
  output.replaceChildren(table(rows));
  if(field)chart(rows,field)
 }catch(e){if(e.name!=='AbortError')output.textContent='This report could not load. Refresh to renew access or try again later.'}
}
addEventListener('hashchange',load);load();
</script></body></html>`;
