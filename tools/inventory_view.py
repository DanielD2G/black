"""Standalone Spanish explorer for the local inventory."""

import base64
import gzip
import json


def render(tables: dict[str, list[dict]]) -> str:
    packed = []
    for name, records in tables.items():
        columns = list(dict.fromkeys(key for row in records for key in row))
        values = [[row.get(key) for key in columns] for row in records]
        raw = json.dumps([columns, values], ensure_ascii=False, separators=(",", ":"), allow_nan=False)
        data = gzip.compress(raw.encode(), compresslevel=6, mtime=0)
        packed.append([name, len(records), base64.b64encode(data).decode("ascii")])
    payload = json.dumps(packed, separators=(",", ":")).replace("<", r"\u003c")
    return _PAGE.replace("__TABLES__", payload)


_PAGE = r"""<!doctype html>
<html lang="es">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Inventario de Black</title>
<style>
:root {
  color-scheme: light dark;
  --paper:#f7f7f2; --ink:#182c2d; --muted:#506567; --wash:#e8ece6;
  --line:#cdd5ce; --accent:#006653; --on-accent:#f3fffa; --hover:#ddede5;
  --mark:#a83c1b;
  font: 15px/1.4 "Avenir Next", "Segoe UI", sans-serif;
  color:var(--ink); background:var(--paper);
}
@media (prefers-color-scheme:dark) {
  :root {
    --paper:#141c1e; --ink:#e5edea; --muted:#b1c1bc; --wash:#202d2f;
    --line:#394b4a; --accent:#92dec7; --on-accent:#102922; --hover:#294038;
    --mark:#ffad8b;
  }
}
* {box-sizing:border-box}
body {margin:0}
main {
  display:grid;
  grid-template-columns:minmax(0,1fr); grid-template-rows:auto auto 560px auto;
  padding:clamp(14px,2vw,32px) clamp(14px,3vw,52px) 14px;
}
header,footer,nav,#filters {display:flex; flex-wrap:wrap; align-items:center; gap:10px}
header,footer {justify-content:space-between}
h1 {font:600 clamp(1.6rem,3vw,2.3rem)/1.2 Georgia,serif; letter-spacing:-.04em; margin:0}
h1 span {color:var(--mark); margin-right:.35em}
p {margin:.3em 0 0; color:var(--muted); font-size:.93rem}
fieldset {margin:0; padding:18px 0; border:none; min-width:0}
#filters {align-items:end}
label {font-size:.84rem; font-weight:600; color:var(--muted); flex:1 1 8rem; min-width:0}
label:first-child {flex:1.7 1 15rem}
label:nth-child(2) {flex:2.5 1 16rem}
button,select,input {
  font:500 .95rem/1.2 "Avenir Next", "Segoe UI", sans-serif;
  color:var(--ink); background:var(--paper); border:1px solid var(--line);
  border-radius:5px; height:2.6rem; padding:0 .75rem;
}
input,select {margin-top:4px; width:100%; display:block}
button,select {cursor:pointer}
button:disabled {opacity:.45; cursor:default}
button:enabled:hover, select:enabled:hover {border-color:var(--accent)}
:focus-visible {outline:2px solid var(--mark); outline-offset:2px}
#save {background:var(--accent); color:var(--on-accent); font-weight:600; border:none}
#save:hover {filter:brightness(.9)}
#grid {overflow:auto; border-block:1px solid var(--line)}
table {border-spacing:0; min-width:100%; width:max-content; text-align:left; font:13px/1.45 ui-monospace,Menlo,Consolas,monospace}
th,td {padding:.56rem .8rem; border-bottom:1px solid var(--line); vertical-align:top}
th {position:sticky; top:0; z-index:1; background:var(--wash); white-space:nowrap}
td {max-width:min(30rem,72vw); overflow-wrap:anywhere; white-space:pre-wrap}
td:first-child {font-weight:bold; max-width:min(22rem,65vw)}
@media (min-width:950px) {
  td:first-child {position:sticky; left:0; background:var(--paper)}
  tr:hover td:first-child {background:var(--hover)}
  th:first-child {left:0; z-index:2}
}
td.state {color:var(--accent); font-weight:bold}
section[aria-label=subsystems] td:nth-child(3) {width:13rem; max-width:13rem}
section[aria-label=subsystems] td:nth-child(5) {width:26rem; max-width:min(26rem,75vw)}
tbody tr {cursor:pointer}
dialog {color:var(--ink); background:var(--paper); border:1px solid var(--line); border-radius:8px;
  width:min(660px,90%); max-height:85%; overflow:auto; padding:18px}
dialog::backdrop {background:#0008}
dt {font-size:.86rem; color:var(--accent); font-weight:600}
dd {margin:4px 0 14px; overflow-wrap:anywhere}
tbody tr:hover {background:var(--hover)}
#message {text-align:center; margin:3rem 1rem}
footer {padding-top:12px; font-size:.91rem; font-variant-numeric:tabular-nums}
#count {font-weight:600}
nav {gap:6px}
#page {width:5rem; margin:0; text-align:center; padding:0 .25rem}
@media (max-width:680px) {
  main {grid-template-rows:auto auto 440px auto}
  fieldset {padding:12px 0}
  #filters label:nth-child(-n+2) {flex-basis:100%}
  footer {flex-direction:column; gap:6px}
  nav {justify-content:center}
  td {min-width:7rem}
}
</style>
<main>
<header>
  <div>
    <h1><span>Black</span> Inventario</h1>
    <p id="guide">La falta de evidencia no confirma una ausencia.</p>
  </div>
  <button id="save" title="Descargar todas las filas filtradas" disabled>Descargar TSV</button>
</header>
<fieldset id="controls">
  <div id="filters">
    <label>Tabla<select id="table"></select></label>
    <label>Buscar en todas las columnas<input type="search" id="query" autocomplete="off" placeholder="Símbolo, instrucción, archivo…"></label>
    <button id="reset">Limpiar</button>
  </div>
</fieldset>
<section id="grid" tabindex="0" aria-label="Resultados">
  <noscript>Activá JavaScript para explorar el inventario.</noscript>
  <p id="message" role="status"></p>
  <table><thead id="head"></thead><tbody id="body"></tbody></table>
</section>
<footer>
  <output id="count"></output>
  <nav aria-label="Paginación">
    <button id="prev" aria-label="Página anterior">←</button>
    <span>Página</span><input id="page" aria-label="Ir a página" type="number" min="1" value="1">
    <span id="pages"></span>
    <button id="next" aria-label="Página siguiente">→</button>
  </nav>
</footer>
</main>
<dialog id="detail"><form method="dialog"><button>Cerrar</button></form><dl id="fields"></dl></dialog>
<script type="application/json" id="inventory">__TABLES__</script>
<script>
"use strict";
const byId = id => document.getElementById(id);
const tables = JSON.parse(byId("inventory").textContent);
const number = new Intl.NumberFormat("es-AR");
const selector = byId("table"), query = byId("query"), page = byId("page");
const pageSize = 50;
const guides = {
  subsystems: ["Subsistemas", "Empezá por P0. Cada fila detalla qué funciona, qué falta y dónde comprobarlo."],
  cpu: ["Formas x64", "rejected indica que todas las muestras fueron rechazadas. emitted solo confirma emisión. unsampled queda sin medir."],
  wine_exports: ["Exportaciones de Wine", "Filtrá por x64 y unmatched para investigar nombres sin evidencia. observed indica una llamada en una prueba positiva."],
  wine_modules: ["Módulos de Wine", "Los recuentos corresponden a declaraciones. qualified requiere validar el comportamiento y name_only requiere confirmar la DLL."],
  wine_idl: ["Interfaces de Wine", "Declaraciones IDL. Es necesario evaluar sus métodos por separado."],
  wine_server: ["Protocolo de Wine", "Pedidos internos de Wine. Black puede resolver el mismo comportamiento con otro diseño."],
  wine_apisets: ["Contratos API de Wine", "La consulta de presencia de Black y la DLL elegida se comparan con Wine. Una respuesta positiva requiere validar cada función."],
  wine_tests: ["Pruebas de Wine", "Fuentes por módulo. vector_subset indica que se ejecutaron algunos casos adaptados a Black."],
  fex_suites: ["Otras pruebas de FEX", "Suites fuera del listado ASM. Los conteos de instrucciones representan casos de la referencia pendientes de evaluación."],
  proton_components: ["Componentes de Proton", "Clasificación por función. Cada dependencia conserva la revisión fijada por Proton."],
  proton_patches: ["Parches de Proton", "Filtrá por cobertura de Black para consultar la conducta, las pruebas y lo pendiente. Estado describe la clasificación de origen. La presencia del parche no confirma que Proton lo haya aplicado."],
  fex_asm: ["Pruebas de FEX", "passed confirma los valores de registro. completed sólo comprueba que se llegó al final. mismatch muestra el valor esperado y el observado. unsupported indica una instrucción rechazada. not_run conserva el motivo de exclusión."],
  fex_tables: ["Tablas de FEX", "Declaraciones de decodificación y despacho en la revisión de referencia, antes de expandir las tablas."],
  fex_mnemonics: ["Instrucciones de FEX", "El cruce por nombre incluye distintas codificaciones. Las coincidencias requieren verificar los operandos."],
  fex_delta: ["Cambios de FEX en Proton", "Diferencias entre la referencia 490bb02 y la revisión 89de358 fijada en Proton."],
  black_calls: ["Llamadas observadas", "positive indica una prueba con retorno esperado. negative corresponde a un fallo previsto."],
};
const filterNames = new Map([
  ["status","Estado"], ["priority","Prioridad"], ["project","Proyecto"], ["match","Coincidencia"],
  ["state","Cobertura de Black"], ["module","Módulo"], ["family","Familia"], ["scope","Ámbito"],
  ["encoding","Codificación"], ["mode","Modo"], ["lanes","Selección"], ["kind","Tipo"],
  ["entry","Entrada"], ["cpl3","CPL3"], ["review","Revisar"], ["result","Resultado"], ["outcome","Prueba"], ["change","Cambio"]
]);
const titles = new Map(Object.entries({
  priority:"Prioridad", project:"Proyecto", subsystem:"Subsistema", status:"Estado", pending:"Pendiente",
  implemented:"Implementado", evidence:"Evidencia", module:"Módulo", symbol:"Símbolo", scope:"Ámbito",
  state:"Cobertura de Black", behavior:"Comportamiento", object:"Objeto Git", marker:"Marca", test:"Prueba exacta",
  probes:"Pruebas", source:"Fuente", samples:"Muestras", detail:"Detalle", code:"Forma", encoding:"Codificación"
}));
let columns = [], rows = [], matches = [], filters = [], searchText, timer, current = 1;

function element(tag, text) {
  const node = document.createElement(tag);
  node.textContent = text;
  return node;
}

function showPage(requested) {
  const total = Math.max(1, Math.ceil(matches.length / pageSize));
  current = Math.min(total, Math.max(1, Math.trunc(requested) || 1));
  const start = (current - 1) * pageSize;
  const visible = matches.slice(start, start + pageSize);
  const body = byId("body");
  body.replaceChildren();
  for (const row of visible) {
    const tr = body.insertRow();
    tr.title = "Ver fila completa";
    tr.tabIndex = 0;
    tr.onclick = () => {
      const fields = byId("fields");
      fields.replaceChildren();
      row.forEach((v, i) => fields.append(element("dt", titles.get(columns[i]) ?? columns[i]), element("dd", v === "" || v == null ? "—" : v)));
      byId("detail").showModal();
      byId("detail").scrollTop = 0;
    };
    tr.onkeydown = e => { if (e.key === "Enter") tr.click(); };
    row.forEach((value, index) => {
      const cell = tr.insertCell();
      cell.textContent = value;
      if (columns[index] === "status") cell.className = "state";
    });
  }
  byId("message").hidden = visible.length > 0;
  byId("message").textContent = rows.length ? "Sin resultados. Probá con menos filtros." : "Tabla vacía.";
  const range = matches.length ? number.format(start+1) + "–" + number.format(start+visible.length) : "0";
  byId("count").textContent = range + " de " + number.format(matches.length) +
    (matches.length === rows.length ? " filas" : " coincidencias en " + number.format(rows.length) + " filas");
  byId("save").disabled = !matches.length || Boolean(timer);
  byId("prev").disabled = current === 1;
  byId("next").disabled = current === total;
  page.value = current;
  page.max = total;
  page.disabled = total === 1;
  byId("pages").textContent = "de " + number.format(total);
  byId("grid").scrollTop = 0;
}

function applyFilters() {
  clearTimeout(timer);
  timer = null;
  const terms = query.value.toLowerCase().trim().split(/\s+/).filter(Boolean);
  const active = filters.filter(f => f.select.value);
  if (terms.length && !searchText) searchText = rows.map(row => row.join("\t").toLowerCase());
  matches = rows.filter((row, i) =>
    active.every(f => row[f.index] === f.select.value) &&
    terms.every(term => searchText[i].includes(term)));
  showPage(1);
}

function addFilter(name, label) {
  const index = columns.indexOf(name);
  if (index < 0) return;
  const values = new Set(rows.map(row => row[index]));
  values.delete("");
  if (!values.size) return;
  const wrapper = element("label", label);
  const select = document.createElement("select");
  select.add(new Option("Todos", ""));
  for (const val of [...values].sort()) select.add(new Option(val, val));
  select.onchange = applyFilters;
  wrapper.append(select);
  byId("reset").before(wrapper);
  filters.push({index, select});
}

async function loadTable() {
  clearTimeout(timer);
  byId("controls").disabled = true;
  query.value = "";
  for (const f of filters) f.select.parentElement.remove();
  filters = [];
  rows = matches = [];
  searchText = null;
  byId("head").replaceChildren();
  byId("grid").scrollLeft = 0;
  showPage(1);
  const message = byId("message");
  if (!tables.length) {
    message.textContent = "Inventario sin tablas.";
    return;
  }
  message.textContent = "Abriendo tabla…";
  try {
    if (!window.DecompressionStream) {
      message.textContent = "Abrí este archivo en un navegador con soporte para DecompressionStream.";
      return;
    }
    const [name, , packed] = tables[selector.selectedIndex];
    byId("guide").textContent = guides[name]?.[1] ?? "";
    const binary = atob(packed);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < bytes.length; i++) bytes[i] = binary.charCodeAt(i);
    const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("gzip"));
    [columns, rows] = await new Response(stream).json();
    for (const row of rows) {
      for (let i=0; i<row.length; i++) row[i] = String(row[i] ?? "");
    }
    const header = byId("head").insertRow();
    for (const col of columns) header.append(element("th", titles.get(col) ?? col));
    byId("grid").setAttribute("aria-label", name);
    filterNames.forEach((label, key) => addFilter(key, label));
    applyFilters();
  } catch (error) {
    message.textContent = "No se pudo abrir la tabla. " + error.message;
  } finally {
    byId("controls").disabled = false;
  }
}

function tsvLine(row) {
  return row.map(value => {
    const s = String(value ?? "");
    return /["\t\n\r]/.test(s) ? '"' + s.replaceAll('"','""') + '"' : s;
  }).join("\t");
}

byId("save").onclick = () => {
  const text = [tsvLine(columns), ...matches.map(tsvLine)].join("\n") + "\n";
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([text], {type:"text/tab-separated-values;charset=utf-8"}));
  link.download = tables[selector.selectedIndex][0] + ".tsv";
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 30000);
};
byId("reset").onclick = () => {
  query.value = "";
  for (const f of filters) f.select.value = "";
  applyFilters();
  query.focus();
};
query.oninput = () => {
  clearTimeout(timer);
  byId("save").disabled = true;
  timer = setTimeout(applyFilters, 140);
};
byId("prev").onclick = () => showPage(current-1);
byId("next").onclick = () => showPage(current+1);
page.onchange = () => showPage(page.valueAsNumber);
for (const [name, count] of tables) selector.add(new Option((guides[name]?.[0] ?? name) + " · " + number.format(count)));
selector.onchange = loadTable;
loadTable();
</script>
</html>
"""
