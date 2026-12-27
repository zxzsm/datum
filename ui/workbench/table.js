"use strict";

/* ============ 表数据页签（DataGrip 风格可编辑表格） ============ */
var tvEls = {
  view: $('tableView'), grid: $('tbGridWrap'), where: $('tbWhere'), order: $('tbOrder'), chips: $('tbChips'),
  notice: $('tbNotice'), pending: $('tbPending'), total: $('tbTotal'), range: $('tbRange'),
  pageSize: $('tbPageSize'), pageInfo: $('tbPageInfo'), footState: $('tbFootState')
};
var tvShownTab = null;

function isConsoleTab(t) { return !!t && (!t.kind || t.kind === 'console'); }
function newTableState() {
  return { meta: null, editable: false, reason: '', columns: [], rows: [], newRows: [], total: 0, limit: 50, offset: 0,
    whereExpr: '', orderExpr: '', colFilters: Object.create(null), sort: null, sel: null, editing: null, error: '', loading: false, saving: false, reqSeq: 0, ridSeq: 0 };
}
function blurTableInputs() {
  var ae = document.activeElement;
  if (ae && tvEls.view && tvEls.view.contains(ae) && typeof ae.blur === 'function') ae.blur();
}
function errText(e) {
  if (e === null || e === undefined) return '未知错误';
  if (typeof e === 'string') return e;
  if (e.message) return String(e.message);
  try { return JSON.stringify(e); } catch (x) { return String(e); }
}
function shortErr(s) { var f = String(s).split('\n')[0] || String(s); return f.length > 160 ? f.slice(0, 160) + '…' : f; }
function fmtNum(n) { n = Number(n) || 0; return String(n).replace(/\B(?=(\d{3})+(?!\d))/g, ','); }

function syncTableChrome() {
  var t = activeTab();
  var isT = !!(t && t.kind === 'table');
  var center = tvEls.view ? tvEls.view.parentNode : null;
  if (center) center.classList.toggle('is-table-view', isT);
  if (tvEls.view) tvEls.view.hidden = !isT;
  if (!isT) {
    if (fpState) closeColFilter();
    if (tvShownTab && tvShownTab.tbl) tvShownTab.tbl.editing = null;
    tvShownTab = null; return;
  }
  if (tvShownTab !== t) {
    if (tvShownTab && tvShownTab.tbl) tvShownTab.tbl.editing = null;
    tvShownTab = t;
  } else if (t.tbl && t.tbl.editing && tvEls.grid && tvEls.grid.querySelector('.cell-input')) {
    /* 同一表页签上正在原地编辑时不要重建网格（会销毁输入框） */
    return;
  }
  renderTableView();
}

/* ---- 连接 / pending 计数 / 列可写性 ---- */
function tableConn(tab) {
  /* 只用打开页签时的连接快照，数据源被编辑/删除后也不会串到别的主机 */
  var c = tab && tab.conn;
  if (!c || !c.kind || !c.options || typeof c.options !== 'object') return null;
  return c;
}
function tableDriverKind(tab) {
  var c = tab && tab.conn;
  return (c && c.kind) || (tab && tab.driverKind) || '';
}
function tableReqBase(tab) {
  var en = tableConn(tab);
  if (!en) throw new Error('未找到数据源连接');
  return connArgsOf(en, { db: tab.db, table: tab.table });
}
function sameCellVal(a, b) {
  if (a === null || a === undefined) return b === null || b === undefined;
  if (b === null || b === undefined) return false;
  return String(a) === String(b);
}
function normWireVal(v) { return (v === null || v === undefined) ? null : String(v); }
function rowChanged(row, c) { return !sameCellVal(row.cur[c], row.orig[c]); }
function rowHasChanges(tv, row) {
  if (row.deleted) return false;
  for (var c = 0; c < tv.columns.length; c++) if (rowChanged(row, c)) return true;
  return false;
}
function pendingCounts(tv) {
  var updates = 0, deletes = 0;
  (tv.rows || []).forEach(function (row) {
    if (row.deleted) { deletes++; return; }
    if (rowHasChanges(tv, row)) updates++;
  });
  var inserts = (tv.newRows || []).length;
  return { updates: updates, deletes: deletes, inserts: inserts, total: updates + deletes + inserts };
}
function setTableDirty(tab, dirty) {
  dirty = !!dirty;
  if (!!tab.dirty !== dirty) { tab.dirty = dirty; renderTabs(); }
}
function refreshTableDirty(tab) {
  if (!tab || tab.kind !== 'table' || !tab.tbl) return;
  setTableDirty(tab, pendingCounts(tab.tbl).total > 0);
}
function blockIfPending(tab) {
  if (pendingCounts(tab.tbl).total > 0) { WB.toast('有未提交修改，请先提交或回滚', 'warning', 2800); return true; }
  return false;
}
function isBinaryCol(col) { return !!(col && col.binary); }
function colWritable(tv, col) { return !!tv.editable && !col.generated && !isBinaryCol(col); }
function colWritableNew(tv, col) { return colWritable(tv, col) && !col.auto; }
function isPkColumn(tv, col) { return !!col._pk || !!(tv.meta && tv.meta.pk && tv.meta.pk.indexOf(col.name) >= 0); }
function tablePkIdx(tv) {
  var idx = [];
  var names = (tv.meta && tv.meta.pk) || [];
  (tv.columns || []).forEach(function (c, i) {
    if (names.indexOf(c.name) >= 0 || c._pk) { if (idx.indexOf(i) < 0) idx.push(i); }
  });
  return idx;
}
function findTableRow(tv, rid) {
  for (var i = 0; i < tv.rows.length; i++) if (tv.rows[i].rid === rid) return tv.rows[i];
  for (var j = 0; j < tv.newRows.length; j++) if (tv.newRows[j].rid === rid) return tv.newRows[j];
  return null;
}
function canSetNull(tv, sel) {
  if (!sel || !tv.meta || !tv.editable) return false;
  var row = findTableRow(tv, sel.rid), col = tv.columns[sel.c];
  if (!row || !col || !col.nullable) return false;
  if (row.isNew) return colWritableNew(tv, col);
  return !row.deleted && colWritable(tv, col);
}
function editBlockReason(tv, row, col) {
  if (tv.loading) return '表数据正在加载中，请稍候';
  if (tv.saving) return '正在提交修改，请稍候';
  if (!tv.meta) return '表数据尚未加载';
  if (!tv.editable) return '该表只读：' + (tv.reason || '不支持编辑');
  if (row.deleted) return '该行已标记删除，提交前不能编辑；再次点击「删除行」可取消删除';
  if (col.generated) return '生成列不可编辑';
  if (isBinaryCol(col)) return '二进制列不可编辑';
  if (row.isNew && col.auto) return '自增列由数据库生成，新增行不可填写';
  return '';
}

/* ---- 加载：table_meta + table_rows ---- */
function loadTableData(tab) {
  var tv = tab.tbl;
  scheduleSaveSession();
  if (!TAURI) {
    tv.loading = false; tv.error = '当前为浏览器预览，表数据需要桌面端连接数据库';
    if (activeTab() === tab) { renderTableView(); WB.toast(tv.error, 'danger', 4000); }
    return;
  }
  var base;
  try { base = tableReqBase(tab); } catch (e) {
    tv.loading = false; tv.error = '加载失败：' + errText(e);
    if (activeTab() === tab) { renderTableView(); WB.toast(shortErr(tv.error), 'danger', 4200); }
    return;
  }
  var seq = ++tv.reqSeq;
  tv.loading = true; tv.error = ''; tv.editing = null;
  tv.driverKind = tableDriverKind(tab);
  if (activeTab() === tab) renderTableView();
  api.tableMeta(base).then(function (meta) {
    if (tv.reqSeq !== seq) return null;
    meta = meta || {};
    /* 列可能已被 DROP/RENAME：先按最新 meta.columns 清理失效列筛选，再用清理后的有效 WHERE 请求行，避免 Unknown column 卡死加载 */
    if (meta.columns && meta.columns.length) pruneColFilters(tv, meta.columns);
    if (tv.sort && !(meta.columns && meta.columns[tv.sort.c])) tv.sort = null;
    var rowArgs = Object.assign({}, base, tableFilterArgs(tv), { orderExpr: tv.orderExpr || '', limit: tv.limit, offset: tv.offset });
    return api.tableRows(rowArgs).then(function (rr) { return { meta: meta, rr: rr || {} }; });
  }).then(function (res) {
    if (!res || tv.reqSeq !== seq) return;
    var meta = res.meta, rr = res.rr;
    var rawRows = rr.rows || [];
    var total = Number(rr.total) || 0;
    if (total === 0 && tv.offset > 0) {
      /* 后端已无数据但本地还停在旧页码：回到第一页重新请求 */
      tv.total = 0; tv.offset = 0; tv.loading = false;
      loadTableData(tab);
      return;
    }
    if (!rawRows.length && total > 0 && tv.offset > 0) {
      var lim0 = tv.limit || 50;
      tv.total = total;
      tv.offset = Math.max(0, Math.floor((total - 1) / lim0) * lim0);
      tv.loading = false;
      loadTableData(tab);
      return;
    }
    var cols = ((meta.columns && meta.columns.length ? meta.columns : rr.columns) || []).map(function (c) {
      return { name: c.name, ty: c.ty || c.type || '', kind: c.kind || 'text', nullable: !!c.nullable, def: c.default, extra: c.extra || '',
        _pk: !!c.pk, auto: !!c.auto, generated: !!c.generated, binary: !!c.binary };
    });
    tv.meta = meta; tv.editable = !!meta.editable; tv.reason = meta.reason || ''; tv.columns = cols;
    /* 行值按列名对齐到 meta.columns（rr.columns 顺序不一致时也不串列，缺列补 null） */
    var colIndex = Object.create(null); /* 列名可为 __proto__/constructor 等，普通对象会丢列对齐 */
    cols.forEach(function (c, i) { colIndex[c.name] = i; });
    var rrCols = (rr.columns && rr.columns.length) ? rr.columns : null;
    tv.rows = rawRows.map(function (arr) {
      var src = Array.isArray(arr) ? arr : [];
      var orig = [];
      for (var z = 0; z < cols.length; z++) orig.push(null);
      if (rrCols) {
        for (var j = 0; j < rrCols.length && j < src.length; j++) {
          var ni = colIndex[rrCols[j] && rrCols[j].name];
          if (ni !== undefined) orig[ni] = src[j] === undefined ? null : src[j];
        }
      } else {
        for (var s = 0; s < cols.length && s < src.length; s++) orig[s] = src[s] === undefined ? null : src[s];
      }
      return { rid: ++tv.ridSeq, orig: orig, cur: orig.slice(), deleted: false };
    });
    tv.newRows = [];
    tv.total = total;
    if (rr.limit !== undefined && rr.limit !== null) tv.limit = Number(rr.limit) || tv.limit;
    if (rr.offset !== undefined && rr.offset !== null) tv.offset = Number(rr.offset) || 0;
    tv.loading = false; tv.sel = null; tv.editing = null;
    refreshTableDirty(tab);
    if (activeTab() === tab) renderTableView();
  }, function (e) {
    if (tv.reqSeq !== seq) return;
    tv.loading = false;
    tv.error = '加载失败：' + errText(e);
    if (activeTab() === tab) { renderTableView(); WB.toast(shortErr(tv.error), 'danger', 4200); }
  });
}

/* ---- 渲染 ---- */
function newRowPlaceholder(tv, col) {
  if (col.generated) return '生成列';
  if (col.auto) return 'AUTO';
  if (!colWritable(tv, col)) return '只读';
  if (col.def !== null && col.def !== undefined) return 'DEFAULT';
  if (col.nullable) return 'NULL';
  return '未填';
}
function renderTableGrid(tv, dk) {
  var cols = tv.columns || [];
  var rows = tv.rows.concat(tv.newRows);
  var sel = tv.sel;
  var canFilter = can(dk, 'table.valuesFilter');
  var h = '<table class="result-table tb-table"><thead><tr><th class="rownum" title="行号">#</th>';
  cols.forEach(function (col, c) {
    var sorted = !!(tv.sort && tv.sort.c === c);
    var key = isPkColumn(tv, col) ? '<svg class="ic ic-xs tb-pk" aria-label="主键"><use href="#i-key"/></svg>' : '';
    var binary = isBinaryCol(col);
    var filterOn = !binary && hasColFilter(tv, col.name);
    var filterBtn = (binary || !canFilter) ? '' : '<button type="button" class="tb-filter-btn' + (filterOn ? ' is-on' : '') + '" data-tbc="' + c + '" title="按值筛选 ' + esc(col.name) + '" aria-label="按值筛选 ' + esc(col.name) + '" aria-haspopup="dialog">' + FUNNEL_SVG + '</button>';
    h += '<th class="' + (sorted ? 'is-sorted ' : '') + ((binary || !canFilter) ? '' : 'has-filter') + '" data-tbc="' + c + '" title="点击按 ' + esc(col.name) + ' 排序（升序 → 降序 → 取消）">' +
      '<span class="tb-colname">' + key + '<span>' + esc(col.name) + '</span>' +
      (sorted ? '<span class="sort-ind">' + (tv.sort.dir === 'asc' ? '▲' : '▼') + '</span>' : '') + '</span>' +
      '<span class="coltype">' + esc(col.ty || '') + '</span>' + filterBtn + '</th>';
  });
  h += '</tr></thead><tbody>';
  if (!rows.length) {
    h += '<tr class="tb-emptyrow"><td class="rownum"></td><td class="tb-emptycell" colspan="' + Math.max(1, cols.length) + '">' +
      (cols.length ? ('空表 · 暂无数据' + (tv.editable ? '，点击「添加行」新增记录' : '')) : '没有可显示的列') + '</td></tr>';
  }
  rows.forEach(function (row, di) {
    var trCls = [];
    if (sel && sel.rid === row.rid) trCls.push('is-selected');
    if (row.isNew) trCls.push('is-ins');
    else if (row.deleted) trCls.push('is-del');
    else if (rowHasChanges(tv, row)) trCls.push('is-mod');
    var num = row.isNew ? '+' : (row.deleted ? '×' : String(tv.offset + di + 1));
    h += '<tr class="' + trCls.join(' ') + '" data-rid="' + row.rid + '"><td class="rownum">' + num + '</td>';
    cols.forEach(function (col, c) {
      var cls = [];
      var binary = isBinaryCol(col);
      /* 二进制列只读展示后端返回的可读串（HEX/BIN/WKT）：不做数字/日期解析或转换，原样输出 */
      var kind = binary ? 'text' : (col.kind || 'text');
      if (kind === 'num') cls.push('num'); else if (kind === 'date') cls.push('date');
      if (binary) cls.push('tb-bin');
      var html, titleAttr = '';
      if (row.isNew) {
        if (row.touched && row.touched[c]) {
          var nv = row.vals[c];
          html = nv === null ? '<i class="nullcell">NULL</i>' : esc(String(nv));
          cls.push('is-ins-cell');
        } else {
          html = '<i class="tb-ph">' + esc(newRowPlaceholder(tv, col)) + '</i>';
        }
        cls.push(colWritableNew(tv, col) ? 'tb-canedit' : 'tb-ro');
      } else if (row.deleted) {
        var dv = row.orig[c];
        html = dv === null ? '<i class="nullcell">NULL</i>' : esc(String(dv));
        if (binary && dv !== null) titleAttr = ' title="' + esc(String(dv)) + '"';
        cls.push('tb-ro');
      } else {
        var cv = row.cur[c];
        html = cv === null ? '<i class="nullcell">NULL</i>' : esc(String(cv));
        if (binary && cv !== null) titleAttr = ' title="' + esc(String(cv)) + '"';
        if (rowChanged(row, c)) cls.push('is-upd');
        cls.push(colWritable(tv, col) ? 'tb-canedit' : 'tb-ro');
      }
      if (sel && sel.rid === row.rid && sel.c === c) cls.push('is-focus');
      h += '<td class="' + cls.join(' ') + '" data-tbc="' + c + '"' + titleAttr + '>' + html + '</td>';
    });
    h += '</tr>';
  });
  h += '</tbody></table>';
  return h;
}
function tableNotice(tv) {
  if (tv.error) return { cls: 'is-err', text: tv.error };
  if (tv.saving) return { cls: 'is-info', text: '正在提交修改…请稍候' };
  if (tv.loading) return { cls: 'is-info', text: '正在加载表数据…' };
  if (tv.meta && !tv.editable) return { cls: 'is-ro', text: '只读 · ' + (tv.reason || '该表不支持编辑（需要主键）') };
  return null;
}
function setTbBtn(action, disabled) {
  var b = tvEls.view.querySelector('[data-tb="' + action + '"]');
  if (b) b.disabled = !!disabled;
}
function renderTableView() {
  var tab = activeTab();
  if (!tab || tab.kind !== 'table' || !tab.tbl || !tvEls.view) return;
  var tv = tab.tbl;
  var dk = tableDriverKind(tab);
  tv.driverKind = dk;
  if (fpState) closeColFilter();
  if (document.activeElement !== tvEls.where) tvEls.where.value = tv.whereExpr || '';
  if (document.activeElement !== tvEls.order) tvEls.order.value = tv.orderExpr || '';
  var n = tableNotice(tv);
  tvEls.notice.hidden = !n;
  if (n) { tvEls.notice.className = 'wb-tb-notice ' + n.cls; tvEls.notice.textContent = n.text; }
  renderColFilterChips(tv);
  if (!tv.meta) {
    tvEls.grid.innerHTML = '<div class="wb-tb-msg' + (tv.error ? ' is-err' : '') + '">' + esc(tv.error || (tv.loading ? '正在加载表数据…' : '暂无数据')) + '</div>';
  } else {
    tvEls.grid.innerHTML = renderTableGrid(tv, dk);
  }
  var pc = pendingCounts(tv);
  tvEls.total.textContent = '共 ' + fmtNum(tv.total) + ' 行';
  var loaded = tv.rows.length;
  tvEls.range.textContent = loaded ? ('第 ' + fmtNum(tv.offset + 1) + '–' + fmtNum(tv.offset + loaded) + ' 行') : '当前页无数据';
  var lim = tv.limit || 50;
  if (tvEls.pageSize.value !== String(lim)) tvEls.pageSize.value = String(lim);
  var pages = Math.max(1, Math.ceil((tv.total || 0) / lim));
  var page = Math.min(pages, Math.floor((tv.offset || 0) / lim) + 1);
  tvEls.pageInfo.textContent = page + ' / ' + pages;
  tvEls.pending.textContent = pc.total
    ? ('未提交修改 ' + pc.total + '（新增 ' + pc.inserts + ' · 更新 ' + pc.updates + ' · 删除 ' + pc.deletes + '）')
    : '无未提交修改';
  tvEls.pending.className = 'wb-tb-pending' + (pc.total ? ' is-pending' : '');
  tvEls.footState.textContent = tv.saving ? '正在提交…' : tv.loading ? '正在加载…'
    : (fullExportJob && fullExportJob.tab === tab ? '正在导出全表 ' + fullExportJob.fetched + '/' + fullExportJob.total + '…' : '');
  var busy = tv.loading || tv.saving;
  var selRow = tv.sel ? findTableRow(tv, tv.sel.rid) : null;
  var editOk = can(dk, 'table.edit');
  var canFilter = can(dk, 'table.valuesFilter');
  setTbBtn('refresh', busy);
  setTbBtn('add', busy || !tv.meta || !tv.editable || !editOk);
  setTbBtn('del', busy || !tv.meta || !tv.editable || !editOk || !selRow);
  setTbBtn('null', busy || !editOk || !canSetNull(tv, tv.sel));
  setTbBtn('commit', busy || !tv.meta || !tv.editable || !editOk || pc.total === 0);
  setTbBtn('rollback', busy || !tv.meta || !tv.editable || !editOk || pc.total === 0);
  setTbBtn('ddl', tv.saving || !can(dk, 'table.showCreate'));
  setTbBtn('alter', busy || !tv.meta || !tv.editable || !can(dk, 'alter.table'));
  if (!canFilter) closeColFilter();
  var exBtn = document.getElementById('tbExportBtn');
  if (exBtn) exBtn.disabled = busy || !tv.meta || !!fullExportJob;
  setTbBtn('prev', busy || (tv.offset || 0) <= 0);
  setTbBtn('next', busy || ((tv.offset || 0) + lim >= (tv.total || 0)));
  var nullBtn = tvEls.view.querySelector('[data-tb="null"]');
  if (nullBtn) nullBtn.title = !selRow ? '先选中一个单元格' : (tv.sel && tv.columns[tv.sel.c] && !tv.columns[tv.sel.c].nullable ? '该列 NOT NULL，不能设为 NULL' : '把选中单元格设为 NULL（仅 nullable 可写列）；清空输入框是空字符串');
}
function focusTableGrid() {
  try { tvEls.grid.focus({ preventScroll: true }); } catch (x) { tvEls.grid.focus(); }
}
/* 仅更新选中/焦点样式，不重建 DOM（保证双击事件目标不被替换） */
function updateGridSelection(tv) {
  var sel = tv.sel;
  Array.prototype.forEach.call(tvEls.grid.querySelectorAll('tbody tr[data-rid]'), function (tr) {
    var rid = Number(tr.dataset.rid);
    var on = !!(sel && sel.rid === rid);
    tr.classList.toggle('is-selected', on);
    Array.prototype.forEach.call(tr.querySelectorAll('td[data-tbc]'), function (td) {
      td.classList.toggle('is-focus', on && sel.c === Number(td.dataset.tbc));
    });
  });
  var busy = tv.loading || tv.saving;
  var selRow = tv.sel ? findTableRow(tv, tv.sel.rid) : null;
  var editOk = can(tv.driverKind, 'table.edit');
  setTbBtn('del', busy || !tv.meta || !tv.editable || !editOk || !selRow);
  setTbBtn('null', busy || !editOk || !canSetNull(tv, tv.sel));
  var nullBtn = tvEls.view.querySelector('[data-tb="null"]');
  if (nullBtn) nullBtn.title = !selRow ? '先选中一个单元格' : (tv.sel && tv.columns[tv.sel.c] && !tv.columns[tv.sel.c].nullable ? '该列 NOT NULL，不能设为 NULL' : '把选中单元格设为 NULL（仅 nullable 可写列）；清空输入框是空字符串');
}

/* ---- 编辑：双击 / Enter / F2 ---- */
function applyTableCellValue(tab, row, col, c, raw) {
  var tv = tab.tbl;
  if (tv.loading || tv.saving) return;
  if (!requireCap(tableDriverKind(tab), 'table.edit', '表数据编辑')) return;
  if (row.isNew) {
    if (!colWritableNew(tv, col)) return;
    row.vals[c] = raw;
    row.touched[c] = true;
  } else {
    if (row.deleted || !colWritable(tv, col)) return;
    row.cur[c] = sameCellVal(raw, row.orig[c]) ? row.orig[c] : raw;
  }
  if (raw === '' && ((col.kind || 'text') === 'num' || (col.kind || 'text') === 'date')) {
    WB.toast('“' + col.name + '”为空字符串（不是 NULL）；如需 NULL 请用「设为 NULL」', 'info', 2800);
  }
  refreshTableDirty(tab);
}
function startTableCellEdit(tab, rid, c) {
  var tv = tab.tbl;
  if (tv.loading || tv.saving || tv.editing) return;
  if (!requireCap(tableDriverKind(tab), 'table.edit', '表数据编辑')) return;
  var row = findTableRow(tv, rid), col = tv.columns[c];
  if (!row || !col) return;
  tv.sel = { rid: rid, c: c };
  var reason = editBlockReason(tv, row, col);
  if (reason) { renderTableView(); WB.toast(reason, 'info', 2400); return; }
  var initial = '';
  if (row.isNew) {
    if (row.touched && row.touched[c]) { var nv = row.vals[c]; initial = (nv === null || nv === undefined) ? '' : String(nv); }
  } else {
    var cv = row.cur[c]; initial = (cv === null || cv === undefined) ? '' : String(cv);
  }
  tv.editing = { rid: rid, c: c, dirty: false, input: null };
  renderTableView();
  var td = tvEls.grid.querySelector('tr[data-rid="' + rid + '"] td[data-tbc="' + c + '"]');
  if (!td) { tv.editing = null; return; }
  td.innerHTML = '';
  var input = document.createElement('input');
  input.className = 'cell-input';
  input.type = 'text';
  input.value = initial;
  input.spellcheck = false;
  input.autocomplete = 'off';
  input.setAttribute('aria-label', '编辑 ' + col.name);
  if (col.nullable) input.placeholder = 'NULL（清空=空串）';
  td.appendChild(input);
  tv.editing.input = input;
  input.focus();
  try { input.select(); } catch (x) { /* ignore */ }
  input.addEventListener('input', function () { if (tv.editing && tv.editing.input === input) tv.editing.dirty = true; });
  input.addEventListener('keydown', function (e) {
    e.stopPropagation();
    if (e.key === 'Enter') { e.preventDefault(); commitTableCellEdit(tab, input); }
    else if (e.key === 'Escape') { e.preventDefault(); cancelTableCellEdit(tab, input); }
  });
  input.addEventListener('blur', function () { if (tv.editing && tv.editing.input === input) commitTableCellEdit(tab, input); });
}
function commitTableCellEdit(tab, input) {
  var tv = tab.tbl;
  if (!tv || !tv.editing || tv.editing.input !== input) return;
  var es = tv.editing;
  tv.editing = null;
  var row = findTableRow(tv, es.rid), col = tv.columns[es.c];
  if (row && col && es.dirty) applyTableCellValue(tab, row, col, es.c, input.value);
  renderTableView();
  focusTableGrid();
}
function cancelTableCellEdit(tab, input) {
  var tv = tab.tbl;
  if (!tv || !tv.editing || tv.editing.input !== input) return;
  tv.editing = null;
  renderTableView();
  focusTableGrid();
}

/* ---- 工具条动作 ---- */
function tableAddRow(tab) {
  var tv = tab.tbl;
  if (tv.loading || tv.saving) return;
  if (!requireCap(tableDriverKind(tab), 'table.edit', '表数据编辑')) return;
  if (!tv.meta || !tv.editable) return;
  if (!tv.columns.length) { WB.toast('该表没有可编辑的列', 'info'); return; }
  var nr = { rid: ++tv.ridSeq, isNew: true, vals: {}, touched: {} };
  tv.newRows.push(nr);
  var first = -1;
  for (var c = 0; c < tv.columns.length; c++) { if (colWritableNew(tv, tv.columns[c])) { first = c; break; } }
  tv.sel = { rid: nr.rid, c: first >= 0 ? first : 0 };
  tv.editing = null;
  refreshTableDirty(tab);
  renderTableView();
  var tr = tvEls.grid.querySelector('tr[data-rid="' + nr.rid + '"]');
  if (tr && tr.scrollIntoView) tr.scrollIntoView({ block: 'nearest' });
  focusTableGrid();
}
function tableToggleDelete(tab) {
  var tv = tab.tbl;
  if (tv.loading || tv.saving) return;
  if (!requireCap(tableDriverKind(tab), 'table.edit', '表数据编辑')) return;
  if (!tv.meta || !tv.editable) return;
  var row = tv.sel ? findTableRow(tv, tv.sel.rid) : null;
  if (!row) { WB.toast('先选中要删除的行', 'info', 2200); return; }
  tv.editing = null;
  if (row.isNew) {
    tv.newRows = tv.newRows.filter(function (r) { return r.rid !== row.rid; });
    tv.sel = null;
    refreshTableDirty(tab);
    renderTableView();
    WB.toast('已移除新增行（尚未提交）', 'info', 2000);
    focusTableGrid();
    return;
  }
  row.deleted = !row.deleted;
  refreshTableDirty(tab);
  renderTableView();
  WB.toast(row.deleted ? '已标记删除，提交后生效（再次点击「删除行」可取消）' : '已取消删除标记', row.deleted ? 'warning' : 'info', 2600);
  focusTableGrid();
}
function tableSetNull(tab) {
  var tv = tab.tbl;
  if (tv.loading || tv.saving) return;
  if (!requireCap(tableDriverKind(tab), 'table.edit', '表数据编辑')) return;
  var sel = tv.sel;
  if (!sel) { WB.toast('先选中一个单元格', 'info', 2200); return; }
  var row = findTableRow(tv, sel.rid), col = tv.columns[sel.c];
  if (!row || !col) return;
  if (!tv.editable) { WB.toast('该表只读，不能设为 NULL', 'info', 2200); return; }
  if (row.deleted) { WB.toast('该行已标记删除', 'info', 2200); return; }
  var bad = editBlockReason(tv, row, col);
  if (bad) { WB.toast(bad, 'info', 2400); return; }
  if (!col.nullable) { WB.toast('列 “' + col.name + '” 不允许 NULL（NOT NULL）', 'info', 2400); return; }
  if (tv.editing) tv.editing = null;
  if (row.isNew) {
    row.vals[sel.c] = null;
    row.touched[sel.c] = true;
  } else {
    row.cur[sel.c] = sameCellVal(null, row.orig[sel.c]) ? row.orig[sel.c] : null;
  }
  refreshTableDirty(tab);
  renderTableView();
  focusTableGrid();
}
function tableRollback(tab) {
  var tv = tab.tbl;
  if (tv.saving || tv.loading) return;
  var pc = pendingCounts(tv);
  if (!pc.total) { WB.toast('没有可回滚的修改', 'info', 2200); return; }
  tv.editing = null;
  tv.rows.forEach(function (r) { r.cur = r.orig.slice(); r.deleted = false; });
  tv.newRows = [];
  tv.error = '';
  refreshTableDirty(tab);
  renderTableView();
  WB.toast('已回滚 ' + pc.total + ' 项未提交修改（未调用后端）', 'warning', 2600);
}
function buildTableEdits(tv, pkIdx) {
  var cols = tv.columns;
  function pkOf(row) {
    return pkIdx.map(function (i) { return { col: cols[i].name, val: normWireVal(row.orig[i]) }; });
  }
  var updates = [], deletes = [], inserts = [];
  tv.rows.forEach(function (row) {
    if (row.deleted) { deletes.push({ pk: pkOf(row) }); return; }
    var set = [];
    cols.forEach(function (col, i) {
      if (rowChanged(row, i)) set.push({ col: col.name, val: normWireVal(row.cur[i]) });
    });
    if (set.length) updates.push({ pk: pkOf(row), set: set });
  });
  tv.newRows.forEach(function (row) {
    var values = [];
    cols.forEach(function (col, i) {
      if (!colWritableNew(tv, col)) return;
      if (!row.touched || !row.touched[i]) return;
      values.push({ col: col.name, val: normWireVal(row.vals[i]) });
    });
    inserts.push({ values: values });
  });
  return { updates: updates, deletes: deletes, inserts: inserts };
}
function commitTableEdits(tab) {
  var tv = tab.tbl;
  if (!tv.meta || !tv.editable || tv.saving || tv.loading) return;
  if (!requireCap(tableDriverKind(tab), 'table.edit', '表数据编辑')) return;
  var pc = pendingCounts(tv);
  if (!pc.total) { WB.toast('没有未提交修改', 'info', 2200); return; }
  var pkIdx = tablePkIdx(tv);
  var base;
  try { base = tableReqBase(tab); } catch (e) { tv.error = '提交失败：' + errText(e); renderTableView(); WB.toast(shortErr(tv.error), 'danger', 4200); return; }
  if (!pkIdx.length) { tv.error = '提交失败：未找到主键列，无法定位要修改或删除的行'; renderTableView(); WB.toast(tv.error, 'danger', 4200); return; }
  var edits = buildTableEdits(tv, pkIdx);
  tv.editing = null;
  tv.saving = true;
  tv.error = '';
  renderTableView();
  api.tableApplyEdits(Object.assign({}, base, { edits: edits })).then(function (res) {
    tv.saving = false;
    res = res || {};
    /* 成功：清空本地 pending，再拉取当前页（WHERE / ORDER BY / 分页保持不变） */
    tv.newRows = [];
    tv.rows.forEach(function (r) { r.deleted = false; r.cur = r.orig.slice(); });
    refreshTableDirty(tab);
    var sum = '更新 ' + (res.updated || 0) + ' 行 · 删除 ' + (res.deleted || 0) + ' 行 · 新增 ' + (res.inserted || 0) + ' 行';
    WB.toast('已提交：' + sum, 'success', 3600);
    notify('ok', '表数据已提交', tabText(tab) + ' · ' + sum);
    loadTableData(tab);
  }, function (e) {
    /* 失败：保留全部 pending 与编辑内容，显示后端错误 */
    tv.saving = false;
    tv.error = '提交失败：' + errText(e);
    if (activeTab() === tab) renderTableView();
    WB.toast(shortErr(tv.error), 'danger', 5200);
    notify('err', '表数据提交失败', tabText(tab) + ' · ' + shortErr(errText(e)));
  });
}
function openTableDDL(tab) {
  var tv = tab.tbl;
  if (tv.saving) return;
  var kind = tableDriverKind(tab);
  if (!requireCap(kind, 'table.showCreate', '查看建表 DDL')) return;
  tv.editing = null;
  if (!REAL_MODE) { WB.toast('浏览器预览不生成真实建表 DDL（需桌面端连接）', 'info', 2800); return; }
  var en = tableConn(tab);
  if (!en) { WB.toast('未找到数据源连接', 'danger', 3200); return; }
  api.getTableDDL(en, tab.db, tab.table).then(function (res) {
    var ddl = res && typeof res.sql === 'string' ? res.sql : '';
    if (!ddl.trim()) { WB.toast('后端未返回建表 DDL', 'warning', 3200); return; }
    /* get_table_ddl 只出不进：新建控制台仅填入返回的 DDL 文本供查看/复制，绝不自动执行 */
    if (!createConsole({ db: tab.db, dsId: tab.dsId || '', driverKind: kind })) return;
    edSetValue(ddl);
    var ct = activeTab();
    if (ct) ct.sql = ddl;
    WB.toast('已在新控制台展示 DDL（仅查看/复制，不自动执行）', 'success', 3200);
  }, function (e) {
    WB.toast('获取建表 DDL 失败：' + shortErr(errText(e)), 'danger', 4200);
  });
}
