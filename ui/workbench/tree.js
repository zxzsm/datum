"use strict";
/* ============ 树 ============ */
var nodeById = {};
(function indexTree(nodes) { nodes.forEach(function (n) { nodeById[n.id] = n; if (n.children) indexTree(n.children); }); })(TREE);
function reindexTree() { nodeById = {}; (function idx(nodes) { nodes.forEach(function (n) { nodeById[n.id] = n; if (n.children) idx(n.children); }); })(TREE); }

/* ============ 真实数据源模式（Tauri 命令 + 配置文件） ============ */
var TAPI = (window.__TAURI && window.__TAURI.core) ? window.__TAURI : ((window.__TAURI__ && window.__TAURI__.core) ? window.__TAURI__ : null);
var TAURI = TAPI ? TAPI.core : null;
var REAL_MODE = !!TAURI;
var dsList = [];

function nodeIcon(n) {
  if (n.kind === 'ds') return '<span class="dbadge dbadge--' + n.ds + '">' + (n.ds === 'pg' ? 'Pg' : 'My') + '</span>';
  if (n.kind === 'schema') return '<svg class="ic ic-sm"><use href="#i-schema"/></svg>';
  if (n.kind === 'table') return '<svg class="ic ic-sm"><use href="#i-table"/></svg>';
  if (n.kind === 'folder') return '<svg class="ic ic-sm"><use href="#i-folder"/></svg>';
  return '<svg class="ic ic-sm"><use href="#' + (n.pk ? 'i-key' : 'i-column') + '"/></svg>';
}

function walkTree(nodes, depth, out) {
  nodes.forEach(function (n) {
    if (state.hideEmpty && n.kind === 'schema' && /^0\//.test(n.badge || '')) return;
    out.push({ node: n, depth: depth });
    if (n.children && n.children.length && state.expanded.has(n.id)) walkTree(n.children, depth + 1, out);
  });
}

function renderTree() {
  var out = [];
  walkTree(TREE, 0, out);
  state.treeVis = out.map(function (o) { return o.node; });
  treeEl.innerHTML = out.length
    ? out.map(function (o) { return rowHtml(o.node, o.depth); }).join('')
    : (REAL_MODE ? '<div class="wb-tree-empty">尚无数据源<br>点击左上角 ＋ → 数据源 → MySQL 新建连接</div>' : '');
}

function rowHtml(n, depth) {
  var expandable = !!(n.children && n.children.length) || !!n.lazy;
  var isExpanded = expandable && state.expanded.has(n.id);
  var sel = state.selectedId === n.id;
  var cls = ['tree-row', n.kind === 'ds' ? 'is-ds' : '', expandable ? (isExpanded ? 'is-expanded' : '') : 'is-leaf', sel ? 'is-selected' : ''].filter(Boolean).join(' ');
  var inner = '<button class="tree-arrow" tabindex="-1" aria-label="展开或折叠"><svg class="ic ic-xs"><use href="#i-chev-right"/></svg></button>';
  inner += '<span class="tree-ic' + (n.kind === 'schema' || n.kind === 'folder' ? ' blue' : '') + '">' + nodeIcon(n) + '</span>';
  inner += '<span class="tree-label">' + esc(n.label) + '</span>';
  if (n.kind === 'column' && (n.pk || n.uq)) inner += '<span class="tree-flag">' + (n.pk ? 'PK' : 'UQ') + '</span>';
  if (n.badge) inner += '<span class="tree-badge">' + esc(n.badge) + '</span>';
  if (n.kind === 'column') inner += '<span class="tree-type">' + esc(n.type) + '</span>';
  return '<div class="' + cls + '" role="treeitem" tabindex="' + (sel ? '0' : '-1') + '" data-id="' + n.id + '" aria-level="' + (depth + 1) + '"' +
    (expandable ? ' aria-expanded="' + isExpanded + '"' : '') + (sel ? ' aria-selected="true"' : '') +
    ' style="padding-left:' + (8 + depth * 14) + 'px">' + inner + '</div>';
}

function toggleNode(n) { if (n.children && n.children.length) { if (state.expanded.has(n.id)) state.expanded.delete(n.id); else state.expanded.add(n.id); } }
function realTableNode(sc, t) {
  return { id: 'tbl-' + sc.schema + '-' + t, kind: 'table', ds: 'mysql', schema: sc.schema, label: t, host: sc.host, port: sc.port, user: sc.user, password: sc.password, lazy: 'columns', children: null };
}
function realColumnNodes(schema, table, cs) {
  return cs.map(function (c) {
    return { id: 'col-' + schema + '-' + table + '-' + c.name, kind: 'column', label: c.name, type: c.ty, pk: !!c.pk, uq: !!c.uq, children: null };
  });
}
function ensureChildren(n, done) {
  if (!n.lazy) { if (done) done(); return; }
  var kind = n.lazy;
  function fail(e) { n.lazy = null; n.children = []; reindexTree(); WB.toast((kind === 'tables' ? '加载表' : '加载列') + '失败：' + e, 'danger', 4200); if (done) done(); }
  if (kind === 'tables') {
    TAURI.invoke('list_tables', { host: n.host, port: n.port, user: n.user, password: n.password, db: n.schema }).then(function (ts) {
      n.children = ts.map(function (t) { return realTableNode(n, t); });
      n.lazy = null; reindexTree(); if (done) done();
    }, fail);
  } else if (kind === 'columns') {
    TAURI.invoke('list_columns', { host: n.host, port: n.port, user: n.user, password: n.password, db: n.schema, table: n.label }).then(function (cs) {
      n.children = realColumnNodes(n.schema, n.label, cs);
      n.lazy = null; reindexTree(); if (done) done();
    }, fail);
  } else if (done) done();
}
function toggleExpand(n, after) {
  if (n.lazy) {
    if (n.children) {
      if (state.expanded.has(n.id)) state.expanded.delete(n.id); else state.expanded.add(n.id);
      after();
    } else {
      state.expanded.add(n.id);
      ensureChildren(n, after);
    }
    return;
  }
  toggleNode(n);
  after();
}
/* 递归刷新到最下级：数据源→库→表→列；库→表→列；表→列。
   元数据请求限并发（每项单独开连接，整库/整源一次打满会拖垮 MySQL）；单项失败不阻断其他节点 */
var REFRESH_CONCURRENCY = 8, refreshActive = 0, refreshQueue = [];
function limitRefresh(run) {
  return new Promise(function (resolve, reject) {
    function start() {
      refreshActive++;
      Promise.resolve().then(run).then(function (v) { refreshActive--; flushRefresh(); resolve(v); }, function (e) { refreshActive--; flushRefresh(); reject(e); });
    }
    refreshQueue.push(start);
    flushRefresh();
  });
}
function flushRefresh() {
  while (refreshActive < REFRESH_CONCURRENCY && refreshQueue.length) refreshQueue.shift()();
}
function listTablesOf(n) { return TAURI.invoke('list_tables', { host: n.host, port: n.port, user: n.user, password: n.password, db: n.schema }); }
function listColumnsOf(n) { return TAURI.invoke('list_columns', { host: n.host, port: n.port, user: n.user, password: n.password, db: n.schema, table: n.label }); }
async function refreshRec(n, job) {
  function step(add) { job.done += 1; job.total += (add || 0); paintRefresh(); }
  async function tableCols(tb) {
    try {
      var cs = await limitRefresh(function () { return listColumnsOf(tb); });
      tb.children = realColumnNodes(tb.schema, tb.label, cs);
      tb.lazy = null;
    } catch (e) { job.failed += 1; }
    step(0);
  }
  async function schemaTables(sc) {
    try {
      var ts = await limitRefresh(function () { return listTablesOf(sc); });
      sc.children = ts.map(function (t) { return realTableNode(sc, t); });
      sc.lazy = null;
      step(sc.children.length);
      await Promise.all(sc.children.map(tableCols));
    } catch (e) { job.failed += 1; step(0); }
  }
  if (n.kind === 'ds') {
    var en = dsList.filter(function (x) { return x.id === String(n.id).replace(/^rds-/, ''); })[0];
    if (!en) throw new Error('未找到数据源配置');
    var dbs = await limitRefresh(function () { return TAURI.invoke('list_databases', { host: en.host, port: en.port, user: en.user, password: en.password }); });
    n.children = makeRealDsNode(en, dbs).children;
    n.badge = String(n.children.length);
    step(n.children.length);
    await Promise.all(n.children.map(schemaTables));
  } else if (n.kind === 'schema') {
    var ts = await limitRefresh(function () { return listTablesOf(n); });
    n.children = ts.map(function (t) { return realTableNode(n, t); });
    n.lazy = null;
    step(n.children.length);
    await Promise.all(n.children.map(tableCols));
  } else if (n.kind === 'table') {
    var cs = await limitRefresh(function () { return listColumnsOf(n); });
    n.children = realColumnNodes(n.schema, n.label, cs);
    n.lazy = null;
    step(0);
  }
}
async function refreshNode(n, done) {
  if (!REAL_MODE) { WB.toast('数据源已刷新 · 3 个在线 · 42 ms', 'success'); if (done) done(); return; }
  if (!consoleNode(n)) { if (done) done(); return; }
  var job = { label: (n.kind === 'ds' ? '数据源 ' : n.kind === 'schema' ? '库 ' : '表 ') + n.label, t0: Date.now(), done: 0, total: 1, failed: 0 };
  refreshJobs.push(job); paintRefresh();
  try {
    await refreshRec(n, job);
    reindexTree(); renderTree();
    if (job.failed) WB.toast('刷新 ' + n.label + ' 完成，' + job.failed + ' 项失败', 'warning', 3200);
    else WB.toast('已刷新 ' + n.label, 'success', 1800);
  } catch (e) {
    reindexTree(); renderTree();
    WB.toast('刷新 ' + n.label + ' 失败：' + e, 'danger', 4200);
  } finally {
    refreshJobs = refreshJobs.filter(function (j) { return j !== job; });
    paintRefresh();
    if (done) done();
  }
}
/* 状态栏右下角刷新进度：显示 已完成/总任务 与耗时，全部完成后自动收起 */
var refreshJobs = [], refreshTimer = null;
function paintRefresh() {
  if (!sbRefresh) return;
  if (!refreshJobs.length) {
    sbRefresh.hidden = true;
    if (refreshTimer) { clearInterval(refreshTimer); refreshTimer = null; }
    return;
  }
  var job = refreshJobs[0];
  sbRefresh.hidden = false;
  sbRefreshLabel.textContent = '正在刷新 ' + job.label + '… ' + job.done + '/' + job.total + (refreshJobs.length > 1 ? ' 等 ' + refreshJobs.length + ' 项' : '');
  sbRefreshFill.style.width = Math.min(100, Math.round(job.done / job.total * 100)) + '%';
  var sec = Math.max(0, Math.floor((Date.now() - job.t0) / 1000));
  sbRefreshTime.textContent = Math.floor(sec / 60) + ':' + ('0' + (sec % 60)).slice(-2);
  if (!refreshTimer) refreshTimer = setInterval(paintRefresh, 500);
}
function makeRealDsNode(entry, dbs) {
  var sys = { information_schema: 1, mysql: 1, performance_schema: 1, sys: 1 };
  var kids = dbs.filter(function (d) { return !sys[d]; }).map(function (d) {
    return { id: 'rdb-' + entry.id + '-' + d, kind: 'schema', ds: 'mysql', schema: d, label: d, host: entry.host, port: entry.port, user: entry.user, password: entry.password, lazy: 'tables', children: null };
  });
  return { id: 'rds-' + entry.id, kind: 'ds', ds: 'mysql', label: entry.name, badge: String(kids.length), children: kids };
}
function bootReal() {
  TAURI.invoke('load_datasources').then(function (list) {
    dsList = list || [];
    hydrateSessionTabs();
    TREE.length = 0; reindexTree();
    dsList.forEach(function (entry) {
      TAURI.invoke('list_databases', { host: entry.host, port: entry.port, user: entry.user, password: entry.password }).then(function (dbs) {
        TREE.push(makeRealDsNode(entry, dbs)); reindexTree(); renderTree(); renderSchemaMenu();
      }).catch(function (e) {
        TREE.push({ id: 'rds-' + entry.id, kind: 'ds', ds: 'mysql', label: entry.name, badge: '离线', children: [] });
        reindexTree(); renderTree();
        WB.toast('连接 ' + entry.name + ' 失败：' + e, 'danger', 4200);
      });
    });
    renderTree();
  }).catch(function (e) { hydrateSessionTabs(); WB.toast('读取数据源配置失败：' + e, 'danger', 4200); });
}
function selectNode(n) { state.selectedId = n.id; }
function scrollSelIntoView(smooth) {
  var el = treeEl.querySelector('[data-id="' + state.selectedId + '"]');
  if (el) el.scrollIntoView({ block: 'nearest', behavior: smooth ? 'smooth' : 'auto' });
}

/* 打开（或激活已存在的）表数据页签；连接按 host/port/user 在 dsList 中匹配并做独立快照存入 tab */
function openTableTab(node) {
  if (!node || node.kind !== 'table') return;
  /* 查询执行中或事务提交/回滚中禁止新建并切走当前页签：避免结果画错页/会话回写错位 */
  if (state.txBusy) { WB.toast('事务提交/回滚中，请稍候', 'warning', 2400); return; }
  if (state.running) { WB.toast('查询执行中，请稍候或先停止', 'warning', 2400); return; }
  blurTableInputs();
  var en = null;
  for (var i = 0; i < dsList.length; i++) {
    if (dsList[i].host === node.host && String(dsList[i].port) === String(node.port) && dsList[i].user === node.user) { en = dsList[i]; break; }
  }
  var dsId = en ? String(en.id) : '';
  var conn = en ? { host: en.host, port: en.port, user: en.user, password: en.password } : { host: node.host, port: node.port, user: node.user, password: node.password };
  var schema = node.schema || '', tbl = node.label;
  for (var k = 0; k < state.tabs.length; k++) {
    var t = state.tabs[k];
    var tc = t.conn || {};
    if (t.kind === 'table' && t.table === tbl && t.db === schema && String(t.dsId || '') === dsId &&
        tc.host === conn.host && String(tc.port) === String(conn.port) && tc.user === conn.user) {
      if (k !== state.active) switchTab(k); else loadEditor();
      return;
    }
  }
  var tab = { kind: 'table', name: tbl, table: tbl, db: schema, dsId: dsId, conn: conn, dirty: false, tbl: newTableState() };
  state.tabs.push(tab);
  state.active = state.tabs.length - 1;
  loadEditor();
  renderTabs();
  loadTableData(tab);
}

treeEl.addEventListener('click', function (e) {
  var row = e.target.closest('.tree-row');
  if (!row) return;
  var node = nodeById[row.dataset.id];
  if (!node) return;
  if (e.target.closest('.tree-arrow')) { toggleExpand(node, renderTree); return; }
  if (node.kind === 'column') return;
  selectNode(node);
  if (node.kind === 'table') {
    /* 表节点原地切换选中态：不重建 DOM，保证两次 click 后节点仍连接，原生 dblclick 能冒泡到 treeEl 打开表数据页签 */
    var rows = treeEl.querySelectorAll('.tree-row');
    for (var i = 0; i < rows.length; i++) {
      var on = rows[i].dataset.id === node.id;
      rows[i].classList.toggle('is-selected', on);
      rows[i].setAttribute('aria-selected', String(on));
      rows[i].tabIndex = on ? 0 : -1;
    }
    return;
  }
  if (node.kind === 'ds' || node.kind === 'schema' || node.kind === 'folder' || node.lazy) toggleExpand(node, renderTree);
  renderTree();
});

/* 右键菜单：按选中节点刷新（数据源→库列表 / 库→表 / 表→列） */
var ctxEl = document.createElement('div');
ctxEl.className = 'wb-ctx';
  ctxEl.innerHTML =
    '<button class="wb-mi" data-cmd="refresh" type="button"><svg class="ic ic-xs"><use href="#i-refresh"/></svg><span>刷新</span></button>' +
  '<button class="wb-mi" data-cmd="newConsole" type="button"><svg class="ic ic-xs"><use href="#i-console"/></svg><span>新建控制台</span></button>';
document.getElementById('wbApp').appendChild(ctxEl);
function hideCtx() { ctxEl.classList.remove('is-open'); }
function consoleNode(n) { return n && (n.kind === 'ds' || n.kind === 'schema' || n.kind === 'table'); }
treeEl.addEventListener('contextmenu', function (e) {
  var row = e.target.closest('.tree-row');
  if (!row) return;
  e.preventDefault();
  var node = nodeById[row.dataset.id];
  if (!node) return;
  selectNode(node);
  renderTree();
  ctxEl.querySelector('[data-cmd="newConsole"]').style.display = consoleNode(node) ? '' : 'none';
  ctxEl.classList.add('is-open');
  ctxEl.style.left = Math.min(e.clientX + 2, window.innerWidth - 170) + 'px';
  ctxEl.style.top = Math.min(e.clientY + 2, window.innerHeight - 104) + 'px';
});
ctxEl.addEventListener('click', function (e) {
  e.stopPropagation();
  var mi = e.target.closest('.wb-mi');
  var node = state.selectedId ? nodeById[state.selectedId] : null;
  hideCtx();
  if (!mi) return;
  if (mi.dataset.cmd === 'newConsole') {
    if (consoleNode(node)) newConsoleAt(node);
    else WB.toast('请选中数据源、库或表', 'info');
    return;
  }
  if (consoleNode(node)) refreshNode(node);
  else WB.toast('该节点无需刷新', 'info');
});
document.addEventListener('click', hideCtx);
document.addEventListener('keydown', function (e) { if (e.key === 'Escape') hideCtx(); });

treeEl.addEventListener('dblclick', function (e) {
  var row = e.target.closest('.tree-row');
  if (!row) return;
  var node = nodeById[row.dataset.id];
  if (!node) return;
  if (node.kind === 'table') openTableTab(node);
  else toggleExpand(node, renderTree);
});

treeEl.addEventListener('keydown', function (e) {
  var vis = state.treeVis;
  var idx = vis.findIndex(function (n) { return n.id === state.selectedId; });
  var cur = idx >= 0 ? vis[idx] : null;
  function move(i) { if (i >= 0 && i < vis.length) { state.selectedId = vis[i].id; renderTree(); scrollSelIntoView(false); } e.preventDefault(); }
  switch (e.key) {
    case 'ArrowDown': move(idx + 1); break;
    case 'ArrowUp': move(idx - 1); break;
    case 'ArrowRight':
      if (cur && (cur.lazy || (cur.children && cur.children.length)) && !state.expanded.has(cur.id)) { state.expanded.add(cur.id); if (cur.lazy && !cur.children) ensureChildren(cur, renderTree); else renderTree(); }
      else move(idx + 1);
      e.preventDefault(); break;
    case 'ArrowLeft':
      if (cur && cur.children && cur.children.length && state.expanded.has(cur.id)) { state.expanded.delete(cur.id); renderTree(); }
      else {
        var parent = vis[idx - 1];
        while (parent && parent.kind === 'column') parent = vis[vis.indexOf(parent) - 1];
        if (parent) { state.selectedId = parent.id; renderTree(); scrollSelIntoView(false); }
      }
      e.preventDefault(); break;
    case 'Home': move(0); break;
    case 'End': move(vis.length - 1); break;
    case 'Enter':
      if (cur) {
        if (cur.kind === 'table') openTableTab(cur);
        else if (cur.lazy || (cur.children && cur.children.length)) { toggleExpand(cur, renderTree); }
      }
      e.preventDefault(); break;
  }
});
