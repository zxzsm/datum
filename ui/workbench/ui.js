"use strict";

/* ============ 通知 ============ */
function notify(type, title, body) {
  state.notes.unshift({ type: type, title: title, body: body, time: timeStr() });
  if (state.notes.length > 24) state.notes.pop();
  renderNotes();
}

function renderNotes() {
  notifyEmpty.hidden = state.notes.length > 0;
  notifyList.innerHTML = '';
  var ICONS = { ok: 'i-check', info: 'i-info', warn: 'i-warn', err: 'i-close' };
  state.notes.forEach(function (n) {
    var div = document.createElement('div');
    div.className = 'wb-note ' + n.type;
    div.setAttribute('role', 'note');
    div.setAttribute('aria-label', n.title + '：' + n.body);
    div.innerHTML =
      '<span class="wb-note-ic"><svg class="ic"><use href="#' + ICONS[n.type] + '"/></svg></span>' +
      '<span class="wb-note-main"><span class="wb-note-title">' + esc(n.title) + '</span>' +
      '<span class="wb-note-body">' + esc(n.body) + '</span>' +
      '<span class="wb-note-time">' + n.time + '</span></span>' +
      '<button class="wb-note-x" title="关闭" aria-label="关闭该条通知"><svg class="ic ic-xs"><use href="#i-close"/></svg></button>';
    div.querySelector('.wb-note-x').addEventListener('click', function () {
      var ix = state.notes.indexOf(n);
      if (ix >= 0) { state.notes.splice(ix, 1); renderNotes(); }
    });
    notifyList.appendChild(div);
  });
}

function clearNotify() { state.notes = []; renderNotes(); WB.toast('通知已清空', 'info'); }

/* ============ 事务 / 运行配置 / schema 下拉 ============ */
function setTx(v, silent) {
  var dk = currentDriverKind();
  if (v === 'manual' && !can(dk, 'transaction.manual')) {
    if (!silent) WB.toast('当前驱动（' + driverLabel(dk) + '）不支持手动事务', 'info', 2600);
    syncChecks();
    return false;
  }
  if (v === 'ro' && !can(dk, 'query.readonly')) {
    if (!silent) WB.toast('当前驱动（' + driverLabel(dk) + '）不支持只读模式', 'info', 2600);
    syncChecks();
    return false;
  }
  if (REAL_MODE) {
    /* tx_open/tx_query 在途或提交/回滚中禁止切模式：返回 false 供调用方（如 resetLayout）判断实际结果 */
    if (state.txBusy) { WB.toast('事务提交/回滚中，请稍候', 'warning', 2400); return false; }
    if (state.running) { WB.toast('查询执行中，请稍候或先停止', 'warning', 2400); return false; }
    var tab = activeTab();
    if (isConsoleTab(tab)) {
      /* 手动事务会话打开期间不允许切走事务模式（保持该会话可提交/回滚） */
      if (tab.txSession && v !== tab.tx) { WB.toast('请先提交或回滚当前事务', 'warning', 2600); syncTxUI(); return false; }
      tab.tx = v;
    }
  }
  state.tx = v;
  txLabelEl.textContent = 'Tx: ' + TX_LABEL[v];
  syncChecks();
  if (REAL_MODE) updateSbTx();
  if (!silent) WB.toast('事务模式：Tx: ' + TX_LABEL[v], 'info');
  return true;
}

function setSchema(v, silent) {
  if (REAL_MODE && !silent) {
    /* R2：首次 tx_open/tx_query 在途（running）或提交/回滚中（txBusy）不允许切库/schema */
    if (state.txBusy) { WB.toast('事务提交/回滚中，请稍候', 'warning', 2400); return; }
    if (state.running) { WB.toast('查询执行中，请稍候或先停止', 'warning', 2400); return; }
    var cur = activeTab();
    if (isConsoleTab(cur) && cur.txSession) { WB.toast('请先提交或回滚当前事务，再切换数据库', 'warning', 2800); return; }
  }
  state.schema = v;
  schemaLabelEl.querySelector('span').textContent = v;
  sbSchema.textContent = v;
  syncChecks();
  scheduleSaveSession();
  if (REAL_MODE) renderSchemaMenu();
  if (!silent) WB.toast('目标 schema：' + v, 'info');
}
/* 真实模式：命名空间下拉按当前页签/选中节点的 dsId 取该数据源的命名空间（不跨源按名字匹配） */
function renderSchemaMenu() {
  var menu = $('schemaMenu');
  if (!menu || !REAL_MODE) return;
  var tab = activeTab();
  var dsId = (tab && tab.dsId) ? String(tab.dsId) : '';
  if (!dsId && state.selectedId && nodeById[state.selectedId] && nodeById[state.selectedId].dsId) dsId = String(nodeById[state.selectedId].dsId);
  if (!dsId && dsList[0]) dsId = String(dsList[0].id);
  var node = TREE.filter(function (n) { return n.kind === 'ds' && String(n.dsId) === dsId; })[0] || null;
  var dbs = (node && node.children ? node.children : []).filter(function (n) { return n.kind === 'namespace'; }).map(function (n) { return n.namespace || n.label; });
  var curNs = (tab && tab.db) ? tab.db : state.schema;
  menu.innerHTML = dbs.length
    ? dbs.map(function (d) {
      return '<button class="wb-mi wb-mi-check" data-cmd="schema:' + esc(d) + '" data-ds-id="' + esc(dsId) + '" data-namespace="' + esc(d) + '" role="menuitemradio" aria-checked="' + (curNs === d) + '"><span class="wb-mi-check-slot"><svg class="ic ic-md"><use href="#i-check"/></svg></span><span>' + esc(d) + '</span></button>';
    }).join('')
    : '<div class="wb-grp">未连接数据源</div>';
}
function applySchemaBinding(dsId, ns) {
  var v = ns;
  var cur = activeTab();
  if (!isConsoleTab(cur)) return;
  if (REAL_MODE) {
    /* R2：首次 tx_open/tx_query 在途（running）或提交/回滚中（txBusy）不允许切库/schema 或改 tab.db/dsId */
    if (state.txBusy) { WB.toast('事务提交/回滚中，请稍候', 'warning', 2400); return; }
    if (state.running) { WB.toast('查询执行中，请稍候或先停止', 'warning', 2400); return; }
    if (cur.txSession) { WB.toast('请先提交或回滚当前事务，再切换数据库', 'warning', 2800); return; }
  }
  setSchema(v);
  if (REAL_MODE) {
    var t = activeTab();
    if (t) {
      t.db = v;
      if (dsId) t.dsId = String(dsId);
      renderTabs();
      renderSchemaMenu();
    }
  }
}
function fallbackCopy(txt) {
  var box = document.createElement('textarea');
  box.value = txt;
  box.style.position = 'fixed';
  box.style.opacity = '0';
  document.body.appendChild(box);
  box.select();
  try { document.execCommand('copy'); WB.toast('已复制 ' + txt, 'success', 1600); } catch (err) { WB.toast('复制失败', 'danger'); }
  document.body.removeChild(box);
}

/* ============ 面板与布局 ============ */
function toggleTree() {
  appEl.classList.toggle('wb-no-tree');
  var hidden = appEl.classList.contains('wb-no-tree');
  btnTree.classList.toggle('is-active', !hidden);
  btnTree.setAttribute('aria-pressed', String(!hidden));
  syncChecks();
  WB.toast(hidden ? '已隐藏「数据库资源管理器」' : '已显示「数据库资源管理器」', 'info', 1800);
}

function toggleNotify() {
  appEl.classList.toggle('wb-no-notify');
  var hidden = appEl.classList.contains('wb-no-notify');
  syncChecks();
  WB.toast(hidden ? '已隐藏「通知」面板' : '已显示「通知」面板', 'info', 1800);
}

function showTreeAndScroll() {
  if (appEl.classList.contains('wb-no-tree')) { appEl.classList.remove('wb-no-tree'); btnTree.classList.add('is-active'); btnTree.setAttribute('aria-pressed', 'true'); syncChecks(); }
}

function locateNode() {
  showTreeAndScroll();
  renderTree();
  scrollSelIntoView(false);
  treeEl.focus();
}

function focusTree() {
  showTreeAndScroll();
  scrollSelIntoView(true);
  treeEl.focus();
}

function selectSource() {
  showTreeAndScroll();
  if (REAL_MODE) {
    var tab = activeTab();
    var dsId = (tab && tab.dsId) ? String(tab.dsId) : '';
    var node = dsId ? TREE.filter(function (n) { return n.kind === 'ds' && String(n.dsId) === dsId; })[0] : null;
    if (!node) node = TREE.filter(function (n) { return n.kind === 'ds'; })[0] || null;
    if (node) { state.expanded.add(node.id); state.selectedId = node.id; renderTree(); scrollSelIntoView(true); }
  } else {
    state.expanded.add('ds-mysql');
    state.selectedId = 'ds-mysql';
    renderTree();
    scrollSelIntoView(true);
  }
  appEl.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
}

function expandAll() {
  Object.keys(nodeById).forEach(function (id) { var n = nodeById[id]; if (n.children && n.children.length) state.expanded.add(id); });
  renderTree();
}

function collapseAll() { state.expanded.clear(); renderTree(); }

function resetLayout() {
  appEl.classList.remove('wb-no-tree', 'wb-no-notify');
  treeEl.classList.remove('hide-counts');
  state.hideCounts = false;
  state.hideEmpty = false;
  btnTree.classList.add('is-active');
  btnTree.setAttribute('aria-pressed', 'true');
  var txOk = setTx('auto', true);
  state.expanded = new Set(INIT_EXPANDED);
  state.selectedId = 't-crm_calendar';
  renderTree();
  syncChecks();
  WB.toast(txOk === false ? '布局已重置（事务模式未变更）' : '布局已重置：面板、树展开状态与事务模式恢复默认', txOk === false ? 'warning' : 'success');
}

/* ============ 主题与密度 ============ */
var THEME_LABEL = { light: '浅色', dark: '深色', 'hc-light': '高对比浅', 'hc-dark': '高对比深' };
function setTheme(t, silent) {
  document.documentElement.dataset.theme = t;
  state.theme = t;
  if (monacoReady) monaco.editor.setTheme(monacoTheme());
  scheduleSaveSession();
  if (!silent) WB.toast('外观：' + THEME_LABEL[t], 'info', 1600);
}

function cycleTheme() { setTheme(state.theme === 'dark' ? 'light' : 'dark'); }

var DENSITY_LABEL = { compact: '紧凑', standard: '标准', spacious: '舒适' };
function setDensity(d, silent) {
  document.documentElement.dataset.density = d;
  state.density = d;
  sbDensity.textContent = '密度：' + DENSITY_LABEL[d];
  scheduleSaveSession();
  if (!silent) WB.toast('密度：' + DENSITY_LABEL[d], 'info');
}

/* ============ 命令分发 ============ */
function copyRef() {
  var node = nodeById[state.selectedId];
  if (!node) return;
  var parts = [];
  if (node.kind === 'column') {
    if (node.label) parts.push(String(node.label));
  } else {
    var ns = (node.kind === 'namespace') ? (node.namespace || node.label || '') : (node.namespace || '');
    if (ns) parts.push(String(ns));
    if (node.kind !== 'namespace' && node.label) parts.push(String(node.label));
  }
  if (!parts.length) return;
  var kind = node.driverKind || (node.conn && node.conn.kind) || currentDriverKind();
  function applyRef(ref) {
    if (!ref) { WB.toast('复制引用失败：未获取到引用文本', 'danger', 3200); return; }
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(ref).then(function () { WB.toast('已复制 ' + ref, 'success'); },
        function () { fallbackCopy(ref); });
    } else fallbackCopy(ref);
  }
  if (!REAL_MODE) {
    /* preview only：浏览器预览按 descriptor 的 identifierQuote 展示引用文本；真实模式由后端 quote_identifier 生成 */
    var desc = driverOf(kind) || {};
    var q = (desc.editor && typeof desc.editor.identifierQuote === 'string') ? desc.editor.identifierQuote : '';
    var ref = q ? parts.map(function (p) { return q + String(p).split(q).join(q + q) + q; }).join('.') : parts.join('.');
    applyRef(ref);
    return;
  }
  api.quoteIdentifier(kind, parts).then(function (res) {
    applyRef(res && typeof res.text === 'string' ? res.text : '');
  }, function (e) {
    WB.toast('复制引用失败：' + shortErr(errText(e)), 'danger', 3600);
  });
}

function insertDDL() {
  var node = nodeById[state.selectedId];
  if (!node || node.kind !== 'table') { WB.toast('请先在左侧资源管理器中选择一张表', 'info'); return; }
  var kind = node.driverKind || (node.conn && node.conn.kind) || currentDriverKind();
  if (!requireCap(kind, 'table.showCreate', '查看建表 DDL')) return;
  if (!isConsoleTab(activeTab())) { WB.toast('请在控制台中插入 DDL；表数据页签可直接用 DDL 按钮查看建表语句', 'info', 2800); return; }
  if (!REAL_MODE) { WB.toast('浏览器预览不生成真实建表 DDL（需桌面端连接）', 'info', 2800); return; }
  var en = node.dsId ? dsEntryById(String(node.dsId)) : null;
  var conn = en ? connOfEntry(en) : ((node.conn && node.conn.kind && node.conn.options) ? node.conn : null);
  if (!conn) { WB.toast('未找到数据源连接', 'danger', 3200); return; }
  api.getTableDDL(conn, node.namespace || '', node.label).then(function (res) {
    var ddl = res && typeof res.sql === 'string' ? res.sql : '';
    if (!ddl.trim()) { WB.toast('后端未返回建表 DDL', 'warning', 3200); return; }
    if (!isConsoleTab(activeTab())) { WB.toast('请在控制台中插入 DDL', 'info', 2600); return; }
    if (ed && monacoReady) insertAtCursor(ddl);
    else { var t = activeTab(); if (t) t.sql = String(t.sql || '') + ddl; }
    markDirty();
    WB.toast('已插入建表 DDL（仅展示文本，不会自动执行）', 'success', 3000);
  }, function (e) {
    WB.toast('获取建表 DDL 失败：' + shortErr(errText(e)), 'danger', 4200);
  });
}

function toggleCounts() {
  state.hideCounts = !state.hideCounts;
  treeEl.classList.toggle('hide-counts', state.hideCounts);
  syncChecks();
}

function toggleEmpty() {
  state.hideEmpty = !state.hideEmpty;
  renderTree();
  syncChecks();
  WB.toast(state.hideEmpty ? '已隐藏空命名空间（0/n）' : '已显示全部命名空间', 'info', 1800);
}

function refreshData() {
  if (!REAL_MODE) { WB.toast('数据源已刷新 · 3 个在线 · 42 ms', 'success'); return; }
  var sel = state.selectedId ? nodeById[state.selectedId] : null;
  if (sel && (sel.kind === 'ds' || sel.kind === 'namespace' || sel.kind === 'table')) { refreshNode(sel); return; }
  var dsNodes = TREE.filter(function (n) { return n.kind === 'ds'; });
  if (!dsNodes.length) { WB.toast('尚无数据源，先在左上角 ＋ → 数据源 新建连接', 'info'); return; }
  var left = dsNodes.length;
  dsNodes.forEach(function (n) { refreshNode(n, function () { if (--left === 0) WB.toast('已刷新全部数据源', 'success'); }); });
}

function execCommand(id, el) {
  if (id.indexOf('setTheme:') === 0) { setTheme(id.slice(9)); return; }
  if (id.indexOf('setDensity:') === 0) { setDensity(id.slice(11)); return; }
  if (id.indexOf('schema:') === 0 && REAL_MODE) {
    var dsId = (el && el.dataset) ? (el.dataset.dsId || '') : '';
    var nsVal = (el && el.dataset && el.dataset.namespace !== undefined) ? el.dataset.namespace : id.slice(7);
    applySchemaBinding(dsId, nsVal);
    return;
  }
  switch (id) {
    case 'runQuery': runQuery(); break;
    case 'explainQuery': explainQuery(); break;
    case 'formatSQL': formatSQL(); break;
    case 'commentLine': commentLine(); break;
    case 'undo': if (requireConsoleTab() && ed) { ed.focus(); ed.trigger('wb', 'undo'); } break;
    case 'redo': if (requireConsoleTab() && ed) { ed.focus(); ed.trigger('wb', 'redo'); } break;
    case 'commitTx': commitTx(); break;
    case 'rollbackTx': rollbackTx(); break;
    case 'stopQuery': stopQuery(); break;
    case 'newQuery': newQuery(); break;
    case 'saveSql': saveSql(); break;
    case 'newDatabase': ddlOpen('database'); break;
    case 'newTable': ddlOpen('table'); break;
    case 'closeConsole': closeTab(state.active); break;
    case 'openPalette': WB.palette.open(); break;
    case 'toggleTree': toggleTree(); break;
    case 'toggleNotify': toggleNotify(); break;
    case 'resetLayout': resetLayout(); break;
    case 'expandAll': expandAll(); break;
    case 'collapseAll': collapseAll(); break;
    case 'locateNode': locateNode(); break;
    case 'focusTree': focusTree(); break;
    case 'selectSource': selectSource(); break;
    case 'showGrid': showPane('grid'); break;
    case 'showMessages': showPane('out'); break;
    case 'showPlan': showPane('plan'); break;
    case 'refreshData': refreshData(); break;
    case 'copyRef': copyRef(); break;
    case 'insertDDL': insertDDL(); break;
    case 'toggleCounts': toggleCounts(); break;
    case 'toggleEmpty': toggleEmpty(); break;
    case 'clearNotify': clearNotify(); break;
    case 'tx:auto': setTx('auto'); break;
    case 'tx:manual': setTx('manual'); break;
    case 'tx:ro': setTx('ro'); break;
    case 'cycleTheme': cycleTheme(); break;
    case 'about': WB.toast('Datum Design System v1.1 · New UI 工作台外壳', 'info', 2600); break;
    case 'openDsDialog': if (WB.openDsDialog) WB.openDsDialog((el && el.dataset) ? (el.dataset.driver || '') : ''); break;
    default:
      if (id.indexOf('schema:') === 0) { setSchema(id.slice(7)); break; }
      WB.toast('未知命令：' + id, 'warning');
  }
}
WB.__dispatch = execCommand;

document.addEventListener('click', function (e) {
  var el = e.target.closest('[data-cmd]');
  if (!el) return;
  closeAllPops();
  execCommand(el.dataset.cmd, el);
});

/* ============ 浮层菜单系统 ============ */
var lastOpener = null;

function anyPopOpen() { return !!document.querySelector('.wb-pop.is-open'); }

/* 导出下拉（表数据工具条 #tbExportMenu / 结果子标签条 #resExportMenu）位于 .wb-center 卡片内：
   卡片 overflow:hidden 会裁剪 absolute 浮层；打开时改为 position:fixed，按触发按钮 getBoundingClientRect()
   右对齐按钮右缘、放在按钮下方并钳制在视口内（下方放不下则翻到上方），z-index 高于卡片/弹层。
   滚动时直接关闭避免错位；窗口 resize 时用最新按钮位置重新定位（按钮不可见则关闭）。 */
function isExportPop(pop) { return !!pop && (pop.id === 'tbExportMenu' || pop.id === 'resExportMenu' || pop.id === 'histMenu'); }
function resetExportPop(pop) {
  if (!isExportPop(pop)) return;
  pop.style.position = ''; pop.style.left = ''; pop.style.top = ''; pop.style.right = ''; pop.style.zIndex = '';
}
function positionExportPop(pop, btn) {
  if (!pop || !btn) return;
  var r = btn.getBoundingClientRect();
  if (!r.width && !r.height) { closeAllPops(); return; }
  pop.style.position = 'fixed';
  pop.style.right = 'auto';
  pop.style.zIndex = '9500';
  var w = pop.offsetWidth || 210, h = pop.offsetHeight || 0;
  var vw = window.innerWidth || document.documentElement.clientWidth || 0;
  var vh = window.innerHeight || document.documentElement.clientHeight || 0;
  var left = r.right - w; /* 右对齐按钮右缘 */
  left = Math.max(8, Math.min(left, vw - w - 8)); /* 钳制在视口内 */
  var top = r.bottom + 4; /* 位于按钮下方 */
  if (h && top + h > vh - 8) top = Math.max(8, r.top - h - 4); /* 下方空间不足时翻到按钮上方 */
  pop.style.left = Math.round(left) + 'px';
  pop.style.top = Math.round(top) + 'px';
}
function repositionExportPop() {
  var pop = document.querySelector('.wb-pop.is-open');
  if (!isExportPop(pop)) return;
  var wrap = pop.closest ? pop.closest('.wb-dd-wrap') : null;
  var btn = wrap ? wrap.querySelector('[data-dd-btn]') : null;
  positionExportPop(pop, btn);
}
function closeOpenExportPopOnScroll() {
  var pop = document.querySelector('.wb-pop.is-open');
  if (isExportPop(pop)) closeAllPops();
}
window.addEventListener('resize', repositionExportPop);
window.addEventListener('scroll', closeOpenExportPopOnScroll, true);

function closeAllPops() {
  document.querySelectorAll('.wb-pop.is-open').forEach(function (p) { p.classList.remove('is-open'); resetExportPop(p); });
  document.querySelectorAll('[aria-expanded="true"]').forEach(function (b) { b.setAttribute('aria-expanded', 'false'); });
}

function openPop(btn) {
  var wrap = btn.closest('.wb-mwrap') || btn.closest('.wb-dd-wrap');
  var pop = wrap ? wrap.querySelector('.wb-pop') : null;
  if (!pop) return;
  closeAllPops();
  if (pop.id === 'histMenu') renderHistoryMenu();
  pop.classList.add('is-open');
  btn.setAttribute('aria-expanded', 'true');
  lastOpener = btn;
  syncChecks();
  if (isExportPop(pop)) positionExportPop(pop, btn);
}

document.querySelectorAll('[data-menu]').forEach(function (btn) {
  btn.addEventListener('click', function (e) {
    e.stopPropagation();
    if (btn.getAttribute('aria-expanded') === 'true') closeAllPops();
    else openPop(btn);
  });
  btn.addEventListener('mouseover', function () {
    if (anyPopOpen() && btn.getAttribute('aria-expanded') !== 'true') openPop(btn);
  });
});

document.querySelectorAll('[data-dd-btn]').forEach(function (btn) {
  btn.addEventListener('click', function (e) {
    e.stopPropagation();
    var wrap = btn.closest('.wb-dd-wrap');
    var pop = wrap ? wrap.querySelector('.wb-pop') : null;
    if (pop && pop.classList.contains('is-open')) closeAllPops();
    else openPop(btn);
  });
});

document.addEventListener('mousedown', function (e) {
  if (!e.target.closest('.wb-pop') && !e.target.closest('[data-menu]') && !e.target.closest('[data-dd-btn]')) closeAllPops();
});

/* ============ 勾选态同步 ============ */
var CHECKS = {
  'view:tree': function () { return !appEl.classList.contains('wb-no-tree'); },
  'view:notify': function () { return !appEl.classList.contains('wb-no-notify'); },
  'opts:counts': function () { return !state.hideCounts; },
  'opts:empty': function () { return state.hideEmpty; },
  'tx:auto': function () { return state.tx === 'auto'; },
  'tx:manual': function () { return state.tx === 'manual'; },
  'tx:ro': function () { return state.tx === 'ro'; },
  'schema:hs_test': function () { return state.schema === 'hs_test'; },
  'schema:hs_crm': function () { return state.schema === 'hs_crm'; },
  'schema:dd_openauthdb': function () { return state.schema === 'dd_openauthdb'; }
};

function syncChecks() {
  document.querySelectorAll('[data-check-key]').forEach(function (el) {
    var f = CHECKS[el.dataset.checkKey];
    var on = f ? f() : false;
    el.classList.toggle('is-checked', on);
    el.setAttribute('aria-checked', String(on));
  });
}

/* ============ 全局键盘 ============ */
document.addEventListener('keydown', function (e) {
  /* 模态打开时全局快捷键全部让位：Esc 由各模态自己的监听处理，Ctrl+Enter 不得执行后台控制台 SQL */
  if (anyModalOpen()) return;
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
    e.preventDefault();
    WB.palette.toggle();
    return;
  }
  if (e.key === 'Escape') {
    if (WB.palette.isOpen()) { WB.palette.close(); return; }
    if (anyPopOpen()) {
      closeAllPops();
      if (lastOpener) lastOpener.focus();
      return;
    }
  }
  if ((e.ctrlKey || e.metaKey) && (e.key === 'c' || e.key === 'C')) {
    var ae = document.activeElement;
    if (ae && (ae.closest('.monaco-editor') || ae.tagName === 'INPUT' || ae.tagName === 'TEXTAREA')) return;
    var cnode = state.selectedId ? nodeById[state.selectedId] : null;
    if (cnode && cnode.label) {
      e.preventDefault();
      if (navigator.clipboard && navigator.clipboard.writeText) navigator.clipboard.writeText(cnode.label).then(function () { WB.toast('已复制 ' + cnode.label, 'success', 1600); }, function () { fallbackCopy(cnode.label); });
      else fallbackCopy(cnode.label);
    }
  }
  if (e.altKey && !e.ctrlKey && !e.metaKey) {
    if (e.code === 'Digit1') { e.preventDefault(); toggleTree(); return; }
    if (e.code === 'Digit2') { e.preventDefault(); toggleNotify(); return; }
  }
  if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') { e.preventDefault(); runQuery(); return; }
  if (anyPopOpen() && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) {
    var openInMenus = document.querySelector('#wbMenus .wb-pop.is-open');
    if (!openInMenus) return;
    var btns = Array.prototype.slice.call(document.querySelectorAll('#wbMenus [data-menu]'));
    var curBtn = document.activeElement && document.activeElement.closest ? document.activeElement.closest('[data-menu]') : null;
    var curIdx = btns.indexOf(curBtn);
    var nextIdx = curIdx < 0 ? 0 : (curIdx + (e.key === 'ArrowRight' ? 1 : btns.length - 1)) % btns.length;
    e.preventDefault();
    btns[nextIdx].focus();
    openPop(btns[nextIdx]);
  }
});

/* ============ 命令面板命令清单（17 条，已删除 goto-* 文档导航） ============ */
WB.palette.setItems([
  { id: 'run', cat: '查询', icon: 'i-play', label: '执行选中/当前语句 (Ctrl+Enter)', cmd: 'runQuery' },
  { id: 'savesql', cat: '查询', icon: 'i-save', label: '保存 SQL 为文件…', cmd: 'saveSql' },
  { id: 'explain', cat: '查询', icon: 'i-run-config', label: '解释执行计划 EXPLAIN（选中/当前语句）', cmd: 'explainQuery', cap: 'query.explain' },
  { id: 'format', cat: '查询', icon: 'i-format', label: '格式化 SQL', cmd: 'formatSQL' },
  { id: 'commit', cat: '事务', icon: 'i-check-square', label: '提交事务 COMMIT', cmd: 'commitTx', cap: 'transaction.manual' },
  { id: 'rollback', cat: '事务', icon: 'i-rollback', label: '回滚事务 ROLLBACK', cmd: 'rollbackTx', cap: 'transaction.manual' },
  { id: 'newtab', cat: '编辑器', icon: 'i-plus', label: '新建查询控制台', cmd: 'newQuery' },
  { id: 'view-tree', cat: '视图', icon: 'i-db', label: '切换数据库资源管理器 Alt+1', cmd: 'toggleTree' },
  { id: 'view-notify', cat: '视图', icon: 'i-bell', label: '切换通知面板 Alt+2', cmd: 'toggleNotify' },
  { id: 'view-reset', cat: '视图', icon: 'i-reset', label: '重置工作台布局', cmd: 'resetLayout' },
  { id: 'theme-light', cat: '主题', icon: 'i-theme', label: '切换主题：浅色', cmd: 'setTheme:light' },
  { id: 'theme-dark', cat: '主题', icon: 'i-theme', label: '切换主题：深色', cmd: 'setTheme:dark' },
  { id: 'theme-hclight', cat: '主题', icon: 'i-theme', label: '切换主题：高对比浅', cmd: 'setTheme:hc-light' },
  { id: 'theme-hcdark', cat: '主题', icon: 'i-theme', label: '切换主题：高对比深', cmd: 'setTheme:hc-dark' },
  { id: 'density-compact', cat: '密度', icon: 'i-format', label: '切换密度：紧凑', cmd: 'setDensity:compact' },
  { id: 'density-standard', cat: '密度', icon: 'i-format', label: '切换密度：标准', cmd: 'setDensity:standard' },
  { id: 'density-spacious', cat: '密度', icon: 'i-format', label: '切换密度：舒适', cmd: 'setDensity:spacious' }
]);
