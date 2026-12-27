"use strict";

/* ============ 语义带 / 检查图标 ============ */
function setBand(type, title, segs, keepCount) {
  band.className = 'wb-band band-' + type;
  var icon = type === 'success' ? '✓' : type === 'warning' ? '⚠' : '✕';
  var h = '<span class="wb-band-ic">' + icon + '</span><strong>' + esc(title) + '</strong>';
  (segs || []).forEach(function (s) { h += '<span class="wb-band-sep"></span><span class="wb-band-seg">' + esc(s) + '</span>'; });
  band.innerHTML = h;
  if (!keepCount) {
    state.countCls = type === 'success' ? 'is-ok' : type === 'warning' ? 'is-warn' : type === 'danger' ? 'is-err' : '';
    if (resTabs) resTabs.querySelectorAll('.wb-count').forEach(function (el) { el.className = 'wb-count ' + state.countCls; });
  }
}

function setCheck(mode, title) {
  var icon = mode === 'ok' ? 'i-check' : mode === 'warn' ? 'i-warn' : 'i-close';
  checkIcon.className = 'wb-check-line' + (mode === 'ok' ? '' : ' is-' + mode);
  checkIcon.title = title;
  checkIcon.innerHTML = '<svg class="ic"><use href="#' + icon + '"/></svg>';
}

/* ============ 子标签与结果面板 ============ */
function showPane(which) {
  document.querySelectorAll('.wb-subtab').forEach(function (b) {
    var isRes = b.dataset.resIndex !== undefined && b.dataset.resIndex !== '';
    var on = isRes ? (which === 'grid' && Number(b.dataset.resIndex) === state.activeResult) : b.dataset.subtab === which;
    b.classList.toggle('is-active', on);
    b.setAttribute('aria-selected', String(on));
  });
  paneGrid.hidden = which !== 'grid';
  paneOut.hidden = which !== 'out';
  panePlan.hidden = which !== 'plan';
}

/* 子标签委托：动态结果页签按 data-res-index 切换结果，输出/执行计划静态切换 */
var subtabsEl = document.querySelector('.wb-subtabs');
if (subtabsEl) subtabsEl.addEventListener('click', function (e) {
  var b = e.target.closest ? e.target.closest('.wb-subtab') : null;
  if (!b) return;
  if (b.dataset.resIndex !== undefined && b.dataset.resIndex !== '') { selectResult(Number(b.dataset.resIndex)); return; }
  showPane(b.dataset.subtab);
});

/* 结果页签：每个 SELECT 一条（label 结果 N、行数 badge；激活页签 badge 保留 id=resCount 供现有样式/读取） */
function renderResultTabs() {
  if (!resTabs) return;
  resTabs.innerHTML = state.results.map(function (r, i) {
    var on = i === state.activeResult;
    var n = (r.dataset && r.dataset.rows) ? r.dataset.rows.length : 0;
    return '<button class="wb-subtab' + (on ? ' is-active' : '') + '" type="button" role="tab" data-subtab="grid" data-res-index="' + i + '" aria-selected="' + on + '" title="' + esc(r.label + ' · ' + n + ' 行') + '">' +
      esc(r.label) + ' <span class="wb-count ' + state.countCls + '"' + (on ? ' id="resCount"' : '') + '>' + n + '</span></button>';
  }).join('');
  var at = resTabs.querySelector('.wb-subtab.is-active');
  if (at && at.scrollIntoView) { try { at.scrollIntoView({ block: 'nearest', inline: 'nearest' }); } catch (x) { /* 老引擎忽略 */ } }
}
function refreshActiveCount() {
  var el = $('resCount') || (resTabs && resTabs.querySelector('.wb-count'));
  if (!el) return;
  el.textContent = String(((state.dataset && state.dataset.rows) || []).length);
  el.className = 'wb-count ' + state.countCls;
}
/* 设置本次执行的全部结果；active 缺省激活最后一个 SELECT（保持原行为），越界钳制。 */
function setResults(list, active) {
  state.results = (list || []).map(function (r, i) {
    return { dataset: r.dataset, label: r.label || ('结果 ' + (i + 1)), stmtIndex: r.stmtIndex == null ? i : r.stmtIndex };
  });
  var n = state.results.length;
  state.activeResult = n ? (active == null ? n - 1 : Math.max(0, Math.min(active, n - 1))) : 0;
  state.dataset = n ? state.results[state.activeResult].dataset : { name: '', cols: [], rows: [] };
  state.sort = null; state.selRow = null; state.focusCell = null;
  renderResultTabs();
  renderGrid();
}
/* 点击结果页签：切换到对应 dataset，清理排序/选择/焦点避免串状态，再刷新网格并显示结果面板 */
function selectResult(i) {
  if (!state.results[i]) return;
  editing = null;
  state.activeResult = i;
  state.dataset = state.results[i].dataset;
  state.sort = null; state.selRow = null; state.focusCell = null;
  renderResultTabs();
  renderGrid();
  showPane('grid');
}
/* R7：清空旧结果集合并隐藏结果页签（失败/停止/仅 DML/EXPLAIN 时统一调用） */
function clearResults() {
  editing = null;
  setResults([]);
}

function cmpVal(a, b, kind) {
  if (kind === 'num') return (Number(a) || 0) - (Number(b) || 0);
  return String(a).localeCompare(String(b), 'zh-CN');
}

function displayOrder() {
  var d = state.dataset;
  var idx = d.rows.map(function (_, i) { return i; });
  if (state.sort) {
    var col = state.sort.col, dir = state.sort.dir;
    var kind = d.cols[col].kind;
    idx.sort(function (x, y) {
      var a = d.rows[x][col], b = d.rows[y][col];
      if (a === null || b === null) { if (a === null && b === null) return 0; return a === null ? 1 : -1; }
      var c = cmpVal(a, b, kind);
      return dir === 'asc' ? c : -c;
    });
  }
  return idx;
}

function cellHtml(v) { return v === null ? '<i class="nullcell">NULL</i>' : esc(v); }

function renderGrid() {
  var d = state.dataset;
  var h = '<table class="result-table"><thead><tr><th class="rownum">#</th>';
  d.cols.forEach(function (c, i) {
    var ind = state.sort && state.sort.col === i ? '<span class="sort-ind">' + (state.sort.dir === 'asc' ? '▲' : '▼') + '</span>' : '';
    h += '<th data-col="' + i + '" title="点击排序">' + esc(c.name) + '<span class="coltype">' + esc(c.type) + '</span>' + ind + '</th>';
  });
  h += '</tr></thead><tbody>';
  displayOrder().forEach(function (ri, vi) {
    h += '<tr data-row="' + ri + '"' + (state.selRow === ri ? ' class="is-selected"' : '') + '><td class="rownum">' + (vi + 1) + '</td>';
    d.cols.forEach(function (c, ci) {
      var cls = c.kind === 'num' ? 'num' : c.kind === 'date' ? 'date' : '';
      var focus = state.focusCell && state.focusCell.r === ri && state.focusCell.c === ci ? ' is-focus' : '';
      h += '<td class="' + cls + focus + '" data-col="' + ci + '">' + cellHtml(d.rows[ri][ci]) + '</td>';
    });
    h += '</tr>';
  });
  h += '</tbody></table>';
  paneGrid.innerHTML = h;
  refreshActiveCount();
}

/* 兼容单结果调用（模拟执行/预览）：等价于只有一个「结果 1」页签 */
function setDataset(ds) {
  setResults([{ dataset: ds, label: '结果 1', stmtIndex: 0 }], 0);
}

var editing = null; /* {r,c,input,cancelled} */

var roToastAt = 0;
/* 真实模式：控制台结果只读，表数据编辑请走左侧表的「表数据」页签 */
function readonlyResultToast() {
  var now = Date.now();
  if (now - roToastAt < 1500) return;
  roToastAt = now;
  WB.toast('控制台查询结果只读，请双击左侧表打开表数据编辑', 'info', 2600);
}

function startEdit(r, c) {
  if (editing) return;
  if (REAL_MODE) { readonlyResultToast(); return; }
  var d = state.dataset;
  var td = paneGrid.querySelector('tr[data-row="' + r + '"] td[data-col="' + c + '"]');
  if (!td) return;
  var raw = d.rows[r][c];
  td.innerHTML = '';
  var input = document.createElement('input');
  input.className = 'cell-input';
  input.setAttribute('aria-label', '编辑单元格 ' + d.cols[c].name);
  input.value = raw === null ? '' : String(raw);
  td.appendChild(input);
  td.classList.add('is-focus');
  input.focus();
  input.select();
  editing = { r: r, c: c, input: input, cancelled: false };
  input.addEventListener('keydown', function (e) {
    e.stopPropagation();
    if (e.key === 'Enter') { e.preventDefault(); commitEdit(); }
    else if (e.key === 'Escape') { e.preventDefault(); editing.cancelled = true; cancelEdit(); }
  });
  input.addEventListener('blur', function () { if (editing && !editing.cancelled) commitEdit(); });
}

function cancelEdit() {
  editing = null;
  renderGrid();
  paneGrid.focus();
}

function commitEdit() {
  if (!editing) return;
  if (REAL_MODE) { editing = null; renderGrid(); return; }
  var e = editing; editing = null;
  var d = state.dataset, col = d.cols[e.c];
  var raw = e.input.value;
  var orig = d.rows[e.r][e.c];
  var val;
  if (col.kind === 'num') {
    var n = Number(raw);
    if (raw.trim() !== '' && isFinite(n)) val = n;
    else { renderGrid(); paneGrid.focus(); return; }
  } else if (col.kind === 'date') {
    val = raw === '' ? null : raw;
  } else {
    val = raw;
  }
  if (val === orig) { renderGrid(); paneGrid.focus(); return; }
  state.undoStack.push({ ds: d, r: e.r, c: e.c, prev: orig });
  d.rows[e.r][e.c] = val;
  state.pendingEdits += 1;
  setTxStatus('pending');
  if (state.tx === 'auto') setTx('manual', true);
  WB.toast('已更新 ' + col.name + '（未提交）· 运行 > 提交事务 生效', 'warning', 2600);
  notify('info', '已修改 1 个单元格', d.name + '.' + col.name + ' · 事务待提交，可 COMMIT 或 ROLLBACK');
  state.focusCell = { r: e.r, c: e.c };
  state.selRow = e.r;
  renderGrid();
  paneGrid.focus();
}

/* 单击只原地更新选中/焦点：不重建 innerHTML，保证原生 dblclick 的 target 仍 connected */
function selectGridCell(tr, td) {
  state.selRow = Number(tr.dataset.row);
  state.focusCell = { r: state.selRow, c: Number(td.dataset.col) };
  Array.prototype.forEach.call(paneGrid.querySelectorAll('tr.is-selected'), function (el) { el.classList.remove('is-selected'); });
  Array.prototype.forEach.call(paneGrid.querySelectorAll('td.is-focus'), function (el) { el.classList.remove('is-focus'); });
  tr.classList.add('is-selected');
  td.classList.add('is-focus');
  paneGrid.focus();
}

paneGrid.addEventListener('click', function (e) {
  if (editing) return;
  var th = e.target.closest('th[data-col]');
  if (th) {
    var ci = Number(th.dataset.col);
    if (state.sort && state.sort.col === ci) state.sort.dir = state.sort.dir === 'asc' ? 'desc' : 'asc';
    else state.sort = { col: ci, dir: 'asc' };
    renderGrid();
    return;
  }
  var td = e.target.closest('td[data-col]');
  var tr = e.target.closest('tr[data-row]');
  if (td && tr) selectGridCell(tr, td);
});

paneGrid.addEventListener('dblclick', function (e) {
  if (editing) return;
  var td = e.target.closest('td[data-col]');
  var tr = e.target.closest('tr[data-row]');
  if (td && tr) {
    selectGridCell(tr, td);
    if (REAL_MODE) { readonlyResultToast(); return; }
    startEdit(state.selRow, state.focusCell.c);
  }
});

paneGrid.addEventListener('keydown', function (e) {
  if (!state.focusCell) return;
  if (e.key === 'Enter' || e.key === 'F2') {
    e.preventDefault();
    if (REAL_MODE) { readonlyResultToast(); return; }
    startEdit(state.focusCell.r, state.focusCell.c);
  }
});

/* ============ 输出 / 计划 ============ */
function outLine(text, cls) {
  var div = document.createElement('div');
  if (cls) div.className = cls;
  div.textContent = text;
  paneOut.appendChild(div);
  paneOut.scrollTop = paneOut.scrollHeight;
}

function renderPlan() {
  panePlan.innerHTML =
    '<div class="plan-node" style="margin-left:0">Limit (cost=1842.10..1842.35 rows=100 width=72) <small>[actual time=1.812..1.824 rows=100 loops=1]</small></div>' +
    '<div class="plan-node" style="margin-left:12px">└─ Sort (cost=1842.10..1848.10 rows=24000 width=72) <small>[Sort Key: start_time DESC]</small></div>' +
    '<div class="plan-node" style="margin-left:24px">└─ Index Scan using idx_calendar_status on crm_calendar (cost=0.43..1023.00 rows=24000 width=72)<br><small>[Index Cond: (status = &apos;confirmed&apos;) · Buffers: shared hit=412]</small></div>';
}

/* ============ 事务 ============ */
var TX_LABEL = { auto: '自动提交', manual: '手动', ro: '只读' };
/* REAL_MODE：状态栏只反映当前控制台是否有未关闭的手动事务会话，不再显示假 pending 计数 */
function updateSbTx() {
  if (!REAL_MODE) return;
  var t = activeTab();
  var on = !!(isConsoleTab(t) && t.txSession);
  sbTx.classList.remove('is-warn', 'is-ok');
  if (on) { sbTx.textContent = '事务：手动事务进行中'; sbTx.classList.add('is-warn'); }
  else { sbTx.textContent = '事务：空闲'; }
}
/* 切换/关闭 tab、载入编辑器后：工具栏 Tx 与状态栏同步为当前控制台的模式/会话 */
function syncTxUI() {
  var t = activeTab();
  if (REAL_MODE && isConsoleTab(t) && t.tx) state.tx = t.tx;
  var dk = currentDriverKind();
  if (state.tx === 'manual' && !can(dk, 'transaction.manual')) state.tx = 'auto';
  if (state.tx === 'ro' && !can(dk, 'query.readonly')) state.tx = 'auto';
  if (REAL_MODE && isConsoleTab(t) && t.tx && t.tx !== state.tx && !t.txSession) t.tx = state.tx;
  txLabelEl.textContent = 'Tx: ' + TX_LABEL[state.tx];
  syncChecks();
  updateSbTx();
}
/* 提交/回滚进行中：禁用相关按钮（工具栏/运行菜单/ tx 菜单），并阻断其它入口 */
function setTxBusy(busy) {
  state.txBusy = !!busy;
  var kind = currentDriverKind();
  document.querySelectorAll('[data-cmd="commitTx"],[data-cmd="rollbackTx"],[data-cmd="tx:auto"],[data-cmd="tx:manual"],[data-cmd="tx:ro"]').forEach(function (el) {
    el.disabled = !!busy || !!(el.dataset.cap && !can(kind, el.dataset.cap));
  });
}
/* 提交/回滚 reject 可能是后端返回错误（会话已移除），也可能是 IPC 传输层失败（会话可能仍存活）；
   tx_rollback 幂等，best-effort 再调一次兜底后再清 txSession，避免泄漏。 */
function bestEffortTxRollback(sid, done) {
  var p = null;
  try { p = api.txRollback(sid); } catch (x) { p = null; }
  if (p && typeof p.then === 'function') p.then(done, done); else done();
}
function setTxStatus(s) {
  state.txStatus = s;
  if (REAL_MODE) { updateSbTx(); return; }
  sbTx.classList.remove('is-warn', 'is-ok');
  if (s === 'pending') { sbTx.textContent = '事务：未提交修改 (' + state.pendingEdits + ')'; sbTx.classList.add('is-warn'); }
  else if (s === 'rolledback') { sbTx.textContent = '事务：已回滚'; sbTx.classList.add('is-warn'); }
  else { sbTx.textContent = '事务：空闲'; }
}

function commitTx() {
  var tab = activeTab();
  if (!isConsoleTab(tab)) { WB.toast('表数据修改请在表页签工具条中提交或回滚', 'info', 2400); return; }
  if (!requireCap(currentDriverKind(), 'transaction.manual', '手动事务')) return;
  if (REAL_MODE) {
    if (state.txBusy) return;
    if (state.running) { WB.toast('语句正在执行，请先停止或等待完成再提交', 'warning', 2400); return; }
    if (!tab.txSession) { WB.toast('没有进行中的手动事务', 'info'); return; }
    var sid = tab.txSession;
    setTxBusy(true);
    setBand('warning', '正在提交…', ['COMMIT'], true);
    api.txCommit(sid).then(function () {
      if (tab.txSession === sid) tab.txSession = null;
      setTxBusy(false);
      updateSbTx();
      setBand('success', '已提交', ['COMMIT', '事务已提交']);
      WB.toast('事务已提交 COMMIT', 'success');
      notify('ok', '事务已提交', 'COMMIT · ' + tabText(tab));
    }, function (e) {
      var msg = errText(e);
      /* 契约：tx_commit 失败后端也已移除并关闭会话；传输层失败时先 best-effort tx_rollback 兜底，再清 txSession */
      bestEffortTxRollback(sid, function () {
        if (tab.txSession === sid) tab.txSession = null;
        setTxBusy(false);
        updateSbTx();
        setBand('danger', '提交失败', [shortErr(msg)]);
        outLine('[' + timeStr() + '] COMMIT 失败 · ' + msg, 'msg-err');
        showPane('out');
        WB.toast('提交失败：' + shortErr(msg), 'danger', 4200);
        notify('err', '事务提交失败', tabText(tab) + ' · ' + shortErr(msg));
      });
    });
    return;
  }
  if (state.pendingEdits > 0) {
    var n = state.pendingEdits;
    state.undoStack = [];
    state.pendingEdits = 0;
    setTxStatus('idle');
    sbTx.classList.add('is-ok');
    setBand('success', '已提交', ['COMMIT', n + ' 个修改已持久化']);
    setCheck('ok', '未检测到语法问题');
    WB.toast('事务已提交 COMMIT', 'success');
    notify('ok', '事务已提交', 'COMMIT · ' + n + ' 个修改已持久化');
  } else {
    WB.toast('没有待提交的更改', 'info');
  }
}

function rollbackTx() {
  var tab = activeTab();
  if (!isConsoleTab(tab)) { WB.toast('表数据修改请在表页签工具条中提交或回滚', 'info', 2400); return; }
  if (!requireCap(currentDriverKind(), 'transaction.manual', '手动事务')) return;
  if (REAL_MODE) {
    if (state.txBusy) return;
    if (state.running) { WB.toast('语句正在执行，请先停止或等待完成再回滚', 'warning', 2400); return; }
    if (!tab.txSession) { WB.toast('没有可回滚的事务', 'info'); return; }
    var sid = tab.txSession;
    setTxBusy(true);
    setBand('warning', '正在回滚…', ['ROLLBACK'], true);
    api.txRollback(sid).then(function () {
      if (tab.txSession === sid) tab.txSession = null;
      setTxBusy(false);
      updateSbTx();
      setBand('warning', '已回滚', ['ROLLBACK', '事务已回滚']);
      WB.toast('事务已回滚 ROLLBACK', 'warning');
      notify('warn', '事务已回滚', 'ROLLBACK · ' + tabText(tab));
    }, function (e) {
      var msg = errText(e);
      bestEffortTxRollback(sid, function () {
        if (tab.txSession === sid) tab.txSession = null;
        setTxBusy(false);
        updateSbTx();
        setBand('danger', '回滚失败', [shortErr(msg)]);
        outLine('[' + timeStr() + '] ROLLBACK 失败 · ' + msg, 'msg-err');
        showPane('out');
        WB.toast('回滚失败：' + shortErr(msg), 'danger', 4200);
        notify('err', '事务回滚失败', tabText(tab) + ' · ' + shortErr(msg));
      });
    });
    return;
  }
  if (state.pendingEdits > 0) {
    var n = state.pendingEdits;
    /* R14：倒序恢复全部 undoStack（跨所有结果数据集），不再只恢复当前 state.dataset；被切走的结果页签改动也能撤销 */
    for (var i = state.undoStack.length - 1; i >= 0; i--) {
      var u = state.undoStack[i];
      if (u.ds && u.ds.rows && u.r >= 0 && u.r < u.ds.rows.length) u.ds.rows[u.r][u.c] = u.prev;
    }
    state.undoStack = [];
    state.pendingEdits = 0;
    state.sort = null; state.selRow = null; state.focusCell = null;
    setTxStatus('rolledback');
    renderGrid();
    setBand('warning', '已回滚', ['ROLLBACK', n + ' 个修改已撤销']);
    WB.toast('事务已回滚 ROLLBACK · 修改已撤销', 'warning');
    notify('warn', '事务已回滚', 'ROLLBACK · ' + n + ' 个修改已撤销');
  } else {
    WB.toast('没有可回滚的事务', 'info');
  }
}
