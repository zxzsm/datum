"use strict";

function onTableHeaderSort(tab, c) {
  var tv = tab.tbl;
  var col = tv.columns[c];
  if (!tv.meta || !col || tv.loading || tv.saving) return;
  if (blockIfPending(tab)) return;
  tv.editing = null;
  if (tv.sort && tv.sort.c === c) {
    if (tv.sort.dir === 'asc') tv.sort.dir = 'desc';
    else tv.sort = null;
  } else {
    tv.sort = { c: c, dir: 'asc' };
  }
  tv.orderExpr = tv.sort ? (escId(col.name) + ' ' + tv.sort.dir.toUpperCase()) : '';
  tv.offset = 0; tv.sel = null;
  loadTableData(tab);
}
function applyTableFilter(tab, kind) {
  var tv = tab.tbl;
  var input = kind === 'where' ? tvEls.where : tvEls.order;
  var val = String(input.value || '').trim();
  var curVal = kind === 'where' ? (tv.whereExpr || '') : (tv.orderExpr || '');
  if (val === curVal) { if (input.value !== curVal) input.value = curVal; return; }
  if (blockIfPending(tab)) { input.value = curVal; return; }
  if (tv.loading || tv.saving) { input.value = curVal; return; }
  tv.editing = null;
  input.value = val;
  if (kind === 'where') tv.whereExpr = val;
  else { tv.orderExpr = val; tv.sort = null; }
  tv.offset = 0; tv.sel = null;
  loadTableData(tab);
}
/* ---- 列头按值筛选：SQL 片段拼装（有效 WHERE = 手动 WHERE AND 各列筛选） ---- */
function sqlStr(v) {
  /* MySQL 默认规则：反斜杠、单引号转义；控制字符一并转义，避免原样进入 SQL 文本 */
  return "'" + String(v).replace(/\\/g, '\\\\').replace(/\0/g, '\\0').replace(/\n/g, '\\n').replace(/\r/g, '\\r').replace(/\x1a/g, '\\Z').replace(/'/g, "''") + "'";
}
function colFilterCond(name, sel) {
  if (!sel || !sel.length) return '';
  var vals = [], hasNull = false;
  sel.forEach(function (v) { if (v === null || v === undefined) hasNull = true; else vals.push(String(v)); });
  var parts = [];
  /* 非 NULL 值与 table_values 同口径：CAST(col AS CHAR) COLLATE utf8mb4_bin 比较，避免 JSON 列不匹配与 ci 排序规则把 'Gold'/'gold' 混为一谈；NULL 分支仍用原列 IS NULL */
  if (vals.length) parts.push('CAST(' + escId(name) + ' AS CHAR) COLLATE utf8mb4_bin IN (' + vals.map(sqlStr).join(', ') + ')');
  if (hasNull) parts.push(escId(name) + ' IS NULL');
  if (!parts.length) return '';
  return parts.length === 1 ? '(' + parts[0] + ')' : '(' + parts.map(function (p) { return '(' + p + ')'; }).join(' OR ') + ')';
}
/* 列筛选表为 null 原型（列名可为 __proto__/constructor/toString），一律用自有属性读取 */
function colFilterOf(tv, name) {
  return (tv && tv.colFilters && Object.prototype.hasOwnProperty.call(tv.colFilters, name)) ? tv.colFilters[name] : null;
}
function pruneColFilters(tv, cols) {
  if (!tv || !tv.colFilters) return;
  var names = Object.create(null);
  (cols || []).forEach(function (c) { if (c && c.name !== undefined && c.name !== null) names[String(c.name)] = 1; });
  Object.keys(tv.colFilters).forEach(function (name) {
    if (!Object.prototype.hasOwnProperty.call(names, name)) delete tv.colFilters[name];
  });
}
/* excludeCol：取该列可选值时不把本列已应用的筛选算进去；不传则返回完整有效 WHERE */
function tableWhereExpr(tv, excludeCol) {
  var manual = tv.whereExpr || '';
  var colParts = [];
  var cf = tv.colFilters;
  if (cf) Object.keys(cf).forEach(function (name) {
    if (name === excludeCol) return;
    var cond = colFilterCond(name, cf[name]);
    if (cond) colParts.push(cond);
  });
  if (!colParts.length) return manual;
  /* 手动片段末尾可能是 -- / # 行注释：在右括号与 AND 前换行，避免吞掉后续条件/括号（table_rows 与 table_values 共用） */
  return (manual.trim() ? '(' + manual + '\n) AND ' : '') + colParts.join(' AND ');
}
function hasColFilter(tv, name) { var sel = colFilterOf(tv, name); return !!(sel && sel.length); }
function setColFilter(tv, name, sel) {
  if (!tv.colFilters) tv.colFilters = Object.create(null);
  if (sel && sel.length) tv.colFilters[name] = sel;
  else if (Object.prototype.hasOwnProperty.call(tv.colFilters, name)) delete tv.colFilters[name];
}
/* 已激活列筛选 chips：仅当有激活项时渲染（空时容器 hidden），每项带 × 单独移除 + 清除全部 */
function colFilterChipsHtml(tv) {
  var cf = tv && tv.colFilters;
  var names = cf ? Object.keys(cf).filter(function (n) { return cf[n] && cf[n].length; }) : [];
  if (!names.length) return '';
  var h = '<span class="wb-tb-chips-label">' + FUNNEL_SVG + '已筛选</span>';
  names.forEach(function (name) {
    var sel = cf[name];
    var summary = sel.length === 1 ? (sel[0] === null || sel[0] === undefined ? 'NULL' : String(sel[0])) : '(' + sel.length + ')';
    if (summary.length > 16) summary = summary.slice(0, 16) + '…';
    var all = sel.map(function (v) { return v === null || v === undefined ? 'NULL' : String(v); }).join(', ');
    var tip = name + '：' + all;
    if (tip.length > 140) tip = tip.slice(0, 140) + '…';
    h += '<span class="wb-tb-chip" title="' + esc(tip) + '"><span class="wb-tb-chip-t">' + esc(name) + ': ' + esc(summary) + '</span>' +
      '<button type="button" class="wb-tb-chip-x" data-chip-remove="' + esc(name) + '" aria-label="移除列筛选 ' + esc(name) + '" title="移除该列筛选">×</button></span>';
  });
  h += '<button type="button" class="wb-tb-chip-clear" data-chip-clear="1">清除全部筛选</button>';
  return h;
}
function renderColFilterChips(tv) {
  var box = tvEls.chips;
  if (!box) return;
  var h = colFilterChipsHtml(tv);
  box.hidden = !h;
  box.innerHTML = h;
}
/* ---- 列头按值筛选弹层（挂 #wbApp，fixed 定位避免被网格 overflow 裁剪） ---- */
var fpEl = null, fpState = null, fpSeq = 0;
var FUNNEL_SVG = '<svg class="ic ic-sm" viewBox="0 0 16 16" aria-hidden="true"><path d="M2 3h12l-4.5 5.2V13l-3 1.2V8.2z"/></svg>';
function closeColFilter() {
  if (!fpState) return;
  fpState = null;
  if (fpEl) { fpEl.hidden = true; fpEl.innerHTML = ''; }
}
function collectColFilterSel(st) {
  var out = [];
  st.values.forEach(function (v) { if (v !== null && st.picked.has(v)) out.push(v); });
  st.picked.forEach(function (v) { if (out.indexOf(v) < 0) out.push(v); });
  if (st.hasNull) out.push(null);
  return out;
}
function applyColFilter(tab, st, next) {
  var tv = tab.tbl;
  var old = colFilterOf(tv, st.colName) || [];
  if (JSON.stringify(old) === JSON.stringify(next)) { closeColFilter(); return; }
  if (blockIfPending(tab)) return;
  if (tv.loading || tv.saving) return;
  tv.editing = null;
  setColFilter(tv, st.colName, next);
  tv.offset = 0; tv.sel = null;
  closeColFilter();
  loadTableData(tab);
}
/* chips 移除单列 / 全部筛选：与弹层应用同守卫（pending/loading/saving）、offset 归 0、走 loadTableData */
function removeColFilter(tab, name) {
  var tv = tab && tab.tbl;
  if (!tv) return;
  if (tv.loading || tv.saving) { WB.toast(tv.saving ? '正在提交修改，请稍候' : '表数据正在加载中，请稍候', 'info', 2200); return; }
  if (blockIfPending(tab)) return;
  if (name === null || name === undefined) {
    if (!tv.colFilters || !Object.keys(tv.colFilters).some(function (n) { return tv.colFilters[n] && tv.colFilters[n].length; })) return;
    tv.colFilters = Object.create(null);
  } else {
    if (!hasColFilter(tv, name)) return;
    delete tv.colFilters[name];
  }
  tv.editing = null;
  tv.offset = 0; tv.sel = null;
  closeColFilter();
  renderTableView();
  loadTableData(tab);
}
function renderColFilterList() {
  var st = fpState;
  if (!st || !st.listEl) return;
  st.tipEl.hidden = !st.truncated;
  if (st.truncated) st.tipEl.textContent = '仅显示前 200 个值，可用 WHERE 缩小范围';
  if (st.loading) { st.listEl.innerHTML = '<div class="wb-cf-msg">正在加载可选值…</div>'; return; }
  if (st.error) { st.listEl.innerHTML = '<div class="wb-cf-msg is-err">' + esc(st.error) + '</div>'; return; }
  var q = String(st.searchEl ? st.searchEl.value : '').trim().toLowerCase();
  var rows = [];
  st.values.forEach(function (v, i) {
    if (q) {
      var hay = v === null ? 'null' : String(v).toLowerCase();
      if (hay.indexOf(q) < 0) return;
    }
    var checked = v === null ? st.hasNull : st.picked.has(v);
    var text = v === null ? 'NULL' : esc(String(v));
    rows.push('<label class="wb-cf-item' + (v === null ? ' is-null' : '') + '"><input type="checkbox" data-i="' + i + '"' + (checked ? ' checked' : '') + '><span class="wb-cf-val" title="' + text + '">' + text + '</span></label>');
  });
  st.listEl.innerHTML = rows.length ? rows.join('') : '<div class="wb-cf-msg">' + (q ? '没有匹配的值' : '没有可选的值') + '</div>';
}
function loadColFilterValues(tab, st) {
  var base;
  try { base = tableReqBase(tab); } catch (e) { st.loading = false; st.error = '加载可选值失败：' + errText(e); renderColFilterList(); return; }
  var seq = st.seq;
  TAURI.invoke('table_values', { host: base.host, port: base.port, user: base.user, password: base.password, db: base.db, table: base.table,
    column: st.colName, whereExpr: tableWhereExpr(tab.tbl, st.colName), limit: 200 }).then(function (res) {
    if (fpState !== st || st.seq !== seq) return;
    var vals = (res && res.values) || [];
    st.values = vals.map(function (v) { return (v === null || v === undefined) ? null : String(v); });
    st.truncated = !!(res && res.truncated);
    st.loading = false; st.error = '';
    renderColFilterList();
  }, function (e) {
    if (fpState !== st || st.seq !== seq) return;
    st.loading = false; st.error = '加载可选值失败：' + errText(e);
    renderColFilterList();
  });
}
function ensureColFilterEl() {
  if (fpEl) return fpEl;
  fpEl = document.createElement('div');
  fpEl.className = 'wb-colfilter'; fpEl.id = 'tbColFilter'; fpEl.hidden = true;
  fpEl.setAttribute('role', 'dialog'); fpEl.setAttribute('aria-label', '按值筛选');
  fpEl.addEventListener('input', function (e) { if (fpState && e.target === fpState.searchEl) renderColFilterList(); });
  fpEl.addEventListener('change', function (e) {
    var st = fpState, cb = e.target;
    if (!st || !cb || cb.type !== 'checkbox' || cb.dataset.i === undefined) return;
    var v = st.values[Number(cb.dataset.i)];
    if (v === null) st.hasNull = cb.checked; else if (cb.checked) st.picked.add(v); else st.picked.delete(v);
  });
  fpEl.addEventListener('keydown', function (e) { if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closeColFilter(); } });
  fpEl.addEventListener('click', function (e) {
    var btn = e.target.closest('[data-cf]');
    if (!btn || btn.disabled) return;
    var st = fpState, tab = st && st.tab;
    if (!st || !tab || !tab.tbl) return;
    if (btn.dataset.cf === 'close') closeColFilter();
    else if (btn.dataset.cf === 'apply') applyColFilter(tab, st, collectColFilterSel(st));
    else if (btn.dataset.cf === 'clear') applyColFilter(tab, st, []);
  });
  document.getElementById('wbApp').appendChild(fpEl);
  return fpEl;
}
function openColFilter(tab, c) {
  var tv = tab && tab.tbl, col = tv && tv.columns[c];
  if (!col || !tv.meta || isBinaryCol(col)) return;
  if (fpState && fpState.tab === tab && fpState.c === c) { closeColFilter(); return; }
  if (!TAURI) { WB.toast('当前为浏览器预览，列值筛选需要桌面端连接 MySQL', 'info', 3000); return; }
  if (tv.loading || tv.saving) { WB.toast(tv.saving ? '正在提交修改，请稍候' : '表数据正在加载中，请稍候', 'info', 2200); return; }
  closeColFilter();
  var th = tvEls.grid.querySelector('th[data-tbc="' + c + '"]');
  if (!th) return;
  var applied = colFilterOf(tv, col.name) || [];
  var st = { tab: tab, c: c, colName: col.name, values: [], truncated: false, loading: true, error: '', seq: ++fpSeq,
    picked: new Set(), hasNull: false };
  applied.forEach(function (v) { if (v === null || v === undefined) st.hasNull = true; else st.picked.add(String(v)); });
  var el = ensureColFilterEl();
  fpState = st;
  el.innerHTML =
    '<div class="wb-cf-head"><span class="wb-cf-title" title="' + esc(col.name) + '">按值筛选 · ' + esc(col.name) + '</span><button type="button" class="wb-cf-x" data-cf="close" aria-label="关闭筛选" title="关闭（Esc）">×</button></div>' +
    '<input class="wb-cf-search" type="search" placeholder="搜索值…" aria-label="搜索可选值" autocomplete="off" spellcheck="false">' +
    '<div class="wb-cf-tip" hidden></div>' +
    '<div class="wb-cf-list" role="group" aria-label="可选值"></div>' +
    '<div class="wb-cf-foot"><button type="button" class="wb-cf-btn" data-cf="clear"' + (applied.length ? '' : ' disabled') + '>清除</button><span class="wb-spacer"></span><button type="button" class="wb-cf-btn wb-cf-btn--primary" data-cf="apply">应用</button></div>';
  st.searchEl = el.querySelector('.wb-cf-search');
  st.tipEl = el.querySelector('.wb-cf-tip');
  st.listEl = el.querySelector('.wb-cf-list');
  el.hidden = false;
  var r = th.getBoundingClientRect();
  el.style.left = Math.max(8, Math.min(Math.round(r.left), window.innerWidth - 296)) + 'px';
  el.style.top = Math.round(r.bottom + 4) + 'px';
  el.style.maxHeight = Math.max(160, Math.floor(window.innerHeight - r.bottom - 12)) + 'px';
  renderColFilterList();
  try { st.searchEl.focus(); } catch (x) { /* ignore */ }
  loadColFilterValues(tab, st);
}
if (tvEls.grid) tvEls.grid.addEventListener('scroll', function () { if (fpState) closeColFilter(); }, { passive: true });
window.addEventListener('resize', function () { if (fpState) closeColFilter(); });
document.addEventListener('click', function (e) {
  if (!fpState || (fpEl && fpEl.contains(e.target))) return;
  if (e.target.closest && e.target.closest('.tb-filter-btn')) return;
  closeColFilter();
});
document.addEventListener('keydown', function (e) { if (e.key === 'Escape' && fpState) closeColFilter(); });
function tableAction(tab, act) {
  var tv = tab.tbl;
  if (act === 'whereApply') { applyTableFilter(tab, 'where'); return; }
  if (act === 'orderApply') { applyTableFilter(tab, 'order'); return; }
  if (tv.saving) return;
  if (tv.loading && act !== 'ddl') return;
  if (act === 'refresh') {
    if (blockIfPending(tab)) return;
    tv.editing = null; tv.sel = null;
    loadTableData(tab);
  } else if (act === 'add') {
    if (tv.loading) return;
    tableAddRow(tab);
  } else if (act === 'del') {
    if (tv.loading) return;
    tableToggleDelete(tab);
  } else if (act === 'null') {
    if (tv.loading) return;
    tableSetNull(tab);
  } else if (act === 'commit') {
    commitTableEdits(tab);
  } else if (act === 'rollback') {
    tableRollback(tab);
  } else if (act === 'ddl') {
    openTableDDL(tab);
  } else if (act === 'alter') {
    openAlterDialog(tab);
  } else if (act === 'prev' || act === 'next') {
    if (tv.loading) return;
    if (blockIfPending(tab)) return;
    if (act === 'prev') { if (tv.offset <= 0) return; tv.offset = Math.max(0, tv.offset - tv.limit); }
    else { if (tv.offset + tv.limit >= tv.total) return; tv.offset += tv.limit; }
    tv.editing = null; tv.sel = null;
    loadTableData(tab);
  }
}

/* ---- 事件绑定 ---- */
if (tvEls.view) {
  tvEls.view.addEventListener('click', function (e) {
    var chip = e.target.closest('[data-chip-remove],[data-chip-clear]');
    if (chip) {
      var t0 = activeTab();
      if (!t0 || t0.kind !== 'table' || !t0.tbl) return;
      if (chip.dataset.chipClear) removeColFilter(t0, null);
      else removeColFilter(t0, chip.dataset.chipRemove);
      return;
    }
    var b = e.target.closest('[data-tb]');
    if (!b || b.disabled) return;
    var tab = activeTab();
    if (!tab || tab.kind !== 'table' || !tab.tbl) return;
    tableAction(tab, b.dataset.tb);
  });
}
if (tvEls.grid) {
  tvEls.grid.addEventListener('click', function (e) {
    var tab = activeTab();
    if (!tab || tab.kind !== 'table' || !tab.tbl) return;
    var tv = tab.tbl;
    var fb = e.target.closest('.tb-filter-btn');
    if (fb) { e.stopPropagation(); openColFilter(tab, Number(fb.dataset.tbc)); return; }
    if (tv.editing || tv.loading || tv.saving) return;
    var th = e.target.closest('th[data-tbc]');
    if (th) { onTableHeaderSort(tab, Number(th.dataset.tbc)); return; }
    var td = e.target.closest('td[data-tbc]');
    var tr = e.target.closest('tr[data-rid]');
    if (td && tr) {
      tv.sel = { rid: Number(tr.dataset.rid), c: Number(td.dataset.tbc) };
      updateGridSelection(tv);
      focusTableGrid();
    }
  });
  tvEls.grid.addEventListener('dblclick', function (e) {
    if (e.target.closest('.cell-input')) return;
    var tab = activeTab();
    if (!tab || tab.kind !== 'table' || !tab.tbl) return;
    var tv = tab.tbl;
    if (tv.editing || tv.loading || tv.saving) return;
    var td = e.target.closest('td[data-tbc]');
    var tr = e.target.closest('tr[data-rid]');
    if (td && tr) startTableCellEdit(tab, Number(tr.dataset.rid), Number(td.dataset.tbc));
  });
  tvEls.grid.addEventListener('keydown', function (e) {
    var tab = activeTab();
    if (!tab || tab.kind !== 'table' || !tab.tbl) return;
    var tv = tab.tbl;
    if (e.target.closest && e.target.closest('.tb-filter-btn')) return;
    if (tv.editing || tv.loading || tv.saving) return;
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key === 'Enter' || e.key === 'F2') {
      if (!tv.sel) return;
      e.preventDefault();
      startTableCellEdit(tab, tv.sel.rid, tv.sel.c);
    }
  });
}
[['where', tvEls.where], ['order', tvEls.order]].forEach(function (pair) {
  var kind = pair[0], input = pair[1];
  if (!input) return;
  input.addEventListener('keydown', function (e) {
    if (e.key !== 'Enter') return;
    e.preventDefault();
    var tab = activeTab();
    if (tab && tab.kind === 'table' && tab.tbl) applyTableFilter(tab, kind);
  });
  input.addEventListener('blur', function () {
    var tab = activeTab();
    if (tab && tab.kind === 'table' && tab.tbl) applyTableFilter(tab, kind);
  });
});
if (tvEls.pageSize) {
  tvEls.pageSize.addEventListener('change', function () {
    var tab = activeTab();
    if (!tab || tab.kind !== 'table' || !tab.tbl) return;
    var tv = tab.tbl;
    var want = Number(tvEls.pageSize.value) || 50;
    if (blockIfPending(tab)) { tvEls.pageSize.value = String(tv.limit); return; }
    if (tv.loading || tv.saving) { tvEls.pageSize.value = String(tv.limit); return; }
    if (want === tv.limit) return;
    tv.editing = null;
    tv.limit = want; tv.offset = 0; tv.sel = null;
    loadTableData(tab);
  });
}
