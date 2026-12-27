"use strict";
/* ============ 标签页 ============ */
function renderTabs() {
  tabList.innerHTML = '';
  var emptyEl = document.getElementById('consoleEmpty');
  if (emptyEl) emptyEl.hidden = state.tabs.length > 0;
  state.tabs.forEach(function (t, i) {
    var isTbl = t.kind === 'table';
    var tabTitle = tabText(t);
    var dirtyText = t.dirty ? (isTbl ? '（有未提交修改）' : '（未保存）') : '';
    var el = document.createElement('div');
    el.className = 'wb-tab' + (i === state.active ? ' is-active' : '') + (t.dirty ? ' is-dirty' : '') + (isTbl ? ' is-table' : '');
    el.setAttribute('role', 'tab');
    el.tabIndex = i === state.active ? 0 : -1;
    el.setAttribute('aria-selected', String(i === state.active));
    el.setAttribute('aria-label', tabTitle + dirtyText);
    el.dataset.idx = i;
    el.innerHTML = '<svg class="ic ic-sm' + (isTbl ? '' : ' blue') + '"><use href="#' + (isTbl ? 'i-table' : 'i-console') + '"/></svg>' +
      '<span class="wb-tab-label">' + esc(tabTitle) + '</span>' +
      '<span class="wb-tab-dirty" title="' + (isTbl ? '有未提交修改' : '未保存') + '"></span>' +
      '<button class="wb-tab-close" title="关闭"><svg class="ic ic-xs"><use href="#i-close"/></svg></button>';
    tabList.appendChild(el);
  });
  bcConsole.textContent = state.tabs.length ? tabText(activeTab()) : '无控制台';
  scheduleSaveSession();
  if (typeof syncCapabilities === 'function') syncCapabilities();
}

tabList.addEventListener('click', function (e) {
  var tab = e.target.closest('.wb-tab');
  if (!tab) return;
  var i = Number(tab.dataset.idx);
  if (e.target.closest('.wb-tab-close')) { closeTab(i); return; }
  if (i !== state.active) switchTab(i);
});
tabList.addEventListener('auxclick', function (e) {
  if (e.button !== 1) return;
  var tab = e.target.closest('.wb-tab');
  if (tab) closeTab(Number(tab.dataset.idx));
});

function switchTab(i) {
  if (i === state.active) return;
  /* 查询执行中或事务提交/回滚中禁止切页签：避免结果画到别的 tab / 会话回写已切走的控制台 */
  if (state.txBusy) { WB.toast('事务提交/回滚中，请稍候', 'warning', 2400); return; }
  if (state.running) { WB.toast('查询执行中，请稍候或先停止', 'warning', 2400); return; }
  blurTableInputs();
  var prev = activeTab();
  if (isConsoleTab(prev)) prev.sql = edValue();
  state.active = i;
  loadEditor();
  renderTabs();
}

function closeTab(i) {
  var closing = state.tabs[i];
  if (!closing) return;
  /* 任何 confirm 之前先拦住提交/回滚或查询在途：不能提示“关闭将回滚”而实际正在 COMMIT */
  if (state.txBusy) { WB.toast('事务提交/回滚中，请稍候', 'warning', 2400); return; }
  if (state.running) { WB.toast('查询执行中，请稍候或先停止', 'warning', 2400); return; }
  if (closing.kind === 'table' && closing.tbl && closing.tbl.saving) {
    WB.toast('正在提交，请稍候', 'warning', 2400);
    return;
  }
  if (closing.kind === 'table') {
    var pc = closing.tbl ? pendingCounts(closing.tbl).total : 0;
    if (pc > 0 && !window.confirm('表「' + tabText(closing) + '」有 ' + pc + ' 项未提交修改，关闭将放弃这些修改。确定关闭？')) return;
  }
  /* 真实模式：手动事务会话随 tab 关闭而回滚（先确认，回滚完成后再移除页签） */
  if (REAL_MODE && closing.txSession) {
    if (closing.txClosing) return;
    if (!window.confirm('该控制台有未提交的手动事务，关闭将回滚。确定关闭？')) return;
    var sid = closing.txSession;
    closing.txClosing = true;
    /* R5：回滚在途期间置忙，禁用提交/回滚/切模式入口并阻断运行、切/关页签，防止同 tab 并发竞态 */
    setTxBusy(true);
    api.txRollback(sid).catch(function (e) {
      WB.toast('回滚事务失败：' + shortErr(errText(e)), 'danger', 3600);
    }).finally(function () {
      closing.txClosing = false;
      setTxBusy(false);
      if (closing.txSession === sid) closing.txSession = null;
      blurTableInputs();
      var k = state.tabs.indexOf(closing);
      if (k >= 0) finishCloseTab(k);
      updateSbTx();
    });
    return;
  }
  blurTableInputs();
  finishCloseTab(i);
}

function finishCloseTab(i) {
  var closing = state.tabs[i];
  if (!closing) return;
  var name = closing.name;
  var wasActive = i === state.active;
  state.tabs.splice(i, 1);
  if (!state.tabs.length) state.active = 0;
  else if (wasActive) state.active = Math.max(0, Math.min(i - 1, state.tabs.length - 1));
  else if (i < state.active) state.active--;
  state.active = Math.max(0, Math.min(state.active, state.tabs.length - 1));
  if (tvShownTab === closing) tvShownTab = null;
  loadEditor();
  renderTabs();
  WB.toast('已关闭 ' + name, 'info');
}

/* 新控制台 = 全新：空 SQL + 清空结果面板（表格/输出/语义条） */
function resetResultPane() {
  editing = null;
  setResults([]);
  paneOut.innerHTML = '';
  showPane('grid');
  setBand('success', '就绪', ['新建查询控制台开始'], true);
}

function createConsole(bind) {
  /* R6：查询执行中或事务提交/回滚中禁止新建并切走当前页签：避免结果画错页/会话错位 */
  if (state.txBusy) { WB.toast('事务提交/回滚中，请稍候', 'warning', 2400); return false; }
  if (state.running) { WB.toast('查询执行中，请稍候或先停止', 'warning', 2400); return false; }
  var prev = activeTab();
  if (isConsoleTab(prev)) prev.sql = edValue();
  state.seq += 1;
  var drv = bind.driverKind || '';
  if (!drv && bind.dsId) { var en = dsEntryById(bind.dsId); if (en) drv = entryKind(en); }
  state.tabs.push({ name: 'console_' + state.seq, sql: '', dirty: false, db: bind.db || '', dsId: bind.dsId || '', driverKind: drv, tx: 'auto', txSession: null });
  state.active = state.tabs.length - 1;
  loadEditor();
  renderTabs();
  resetResultPane();
  edFocus();
  WB.toast('已新建 ' + tabText(activeTab()), 'success');
  return true;
}

function newQuery() {
  createConsole(selDbInfo());
}

/* 右键节点新建控制台：绑定该节点的库/数据源 */
function newConsoleAt(node) {
  var db = (node.kind === 'namespace' || node.kind === 'table') ? (node.namespace || (node.kind === 'namespace' ? node.label : '')) : '';
  var dsId = (node.dsId !== undefined && node.dsId !== null && node.dsId !== '') ? String(node.dsId)
    : (node.kind === 'ds' ? String(node.id).replace(/^rds-/, '') : '');
  var en = dsId ? dsEntryById(dsId) : null;
  var driverKind = node.driverKind || (node.conn && node.conn.kind) || (en ? entryKind(en) : '');
  createConsole({ db: db, dsId: dsId, driverKind: driverKind });
}

function markDirty() {
  var t = activeTab();
  if (isConsoleTab(t) && !t.dirty) { t.dirty = true; renderTabs(); }
  scheduleSaveSession();
}
