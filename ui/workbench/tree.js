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

function dsEntryById(id) {
  if (id === null || id === undefined || id === '') return null;
  for (var i = 0; i < dsList.length; i++) if (String(dsList[i].id) === String(id)) return dsList[i];
  return null;
}
/* 连接快照 {kind, options}；options 复制一份，数据源编辑/删除不影响已打开对象 */
function connOfEntry(entry) {
  return { kind: entryKind(entry), options: (entry && entry.options && typeof entry.options === 'object') ? Object.assign({}, entry.options) : {} };
}

function nodeIcon(n) {
  if (n.kind === 'ds') return driverBadge(n.driverKind || (n.conn && n.conn.kind) || n.ds);
  if (n.kind === 'namespace') return '<svg class="ic ic-sm"><use href="#i-schema"/></svg>';
  if (n.kind === 'table') return '<svg class="ic ic-sm"><use href="#i-table"/></svg>';
  if (n.kind === 'folder') return '<svg class="ic ic-sm"><use href="#i-folder"/></svg>';
  return '<svg class="ic ic-sm"><use href="#' + (n.pk ? 'i-key' : 'i-column') + '"/></svg>';
}

function walkTree(nodes, depth, out) {
  nodes.forEach(function (n) {
    if (state.hideEmpty && n.kind === 'namespace' && /^0\//.test(n.badge || '')) return;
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
    : (REAL_MODE ? '<div class="wb-tree-empty">尚无数据源<br>点击左上角 ＋ → 数据源 新建连接</div>' : '');
}

function rowHtml(n, depth) {
  var expandable = !!(n.children && n.children.length) || !!n.lazy;
  var isExpanded = expandable && state.expanded.has(n.id);
  var sel = state.selectedId === n.id;
  var cls = ['tree-row', n.kind === 'ds' ? 'is-ds' : '', expandable ? (isExpanded ? 'is-expanded' : '') : 'is-leaf', sel ? 'is-selected' : ''].filter(Boolean).join(' ');
  var inner = '<button class="tree-arrow" tabindex="-1" aria-label="展开或折叠"><svg class="ic ic-xs"><use href="#i-chev-right"/></svg></button>';
  inner += '<span class="tree-ic' + (n.kind === 'namespace' || n.kind === 'folder' ? ' blue' : '') + '">' + nodeIcon(n) + '</span>';
  var titleAttr = '';
  if (n.kind === 'ds' && !driverOf(n.driverKind || (n.conn && n.conn.kind))) {
    titleAttr = ' title="' + esc(driversError ? '驱动列表不可用' : ('未知驱动：' + (n.driverKind || ''))) + '"';
  }
  inner += '<span class="tree-label"' + titleAttr + '>' + esc(n.label) + '</span>';
  if (n.kind === 'column' && (n.pk || n.uq)) inner += '<span class="tree-flag">' + (n.pk ? 'PK' : 'UQ') + '</span>';
  if (n.badge) inner += '<span class="tree-badge">' + esc(n.badge) + '</span>';
  if (n.kind === 'column') inner += '<span class="tree-type">' + esc(n.type) + '</span>';
  return '<div class="' + cls + '" role="treeitem" tabindex="' + (sel ? '0' : '-1') + '" data-id="' + n.id + '" aria-level="' + (depth + 1) + '"' +
    (expandable ? ' aria-expanded="' + isExpanded + '"' : '') + (sel ? ' aria-selected="true"' : '') +
    ' style="padding-left:' + (8 + depth * 14) + 'px">' + inner + '</div>';
}

function toggleNode(n) { if (n.children && n.children.length) { if (state.expanded.has(n.id)) state.expanded.delete(n.id); else state.expanded.add(n.id); } }
/* 真实节点 id 含 dsId：同名库/表的两个数据源不共用 id / 展开状态 */
function realTableNode(nsNode, t) {
  return { id: 'tbl-' + nsNode.dsId + '-' + nsNode.namespace + '-' + t, kind: 'table', dsId: nsNode.dsId, driverKind: nsNode.driverKind, conn: nsNode.conn, namespace: nsNode.namespace, label: t, lazy: 'columns', children: null };
}
function realColumnNodes(tableNode, cs) {
  return (cs || []).map(function (c) {
    return { id: 'col-' + tableNode.dsId + '-' + tableNode.namespace + '-' + tableNode.label + '-' + c.name, kind: 'column', dsId: tableNode.dsId, driverKind: tableNode.driverKind, conn: tableNode.conn, namespace: tableNode.namespace, table: tableNode.label, label: c.name, type: c.ty, pk: !!c.pk, uq: !!c.uq, children: null };
  });
}
function ensureChildren(n, done, silent) {
  if (!n.lazy) { if (done) done(); return; }
  var lazy = n.lazy;
  function fail(e) {
    if (silent) { if (done) done(e); return; }
    n.lazy = null; n.children = []; reindexTree(); WB.toast((lazy === 'tables' ? '加载表' : '加载列') + '失败：' + e, 'danger', 4200); if (done) done();
  }
  if (lazy === 'tables') {
    api.listTables(n.conn, n.namespace).then(function (ts) {
      n.children = (ts || []).map(function (t) { return realTableNode(n, t); });
      n.lazy = null; reindexTree(); if (done) done();
    }, fail);
  } else if (lazy === 'columns') {
    api.listColumns(n.conn, n.namespace, n.label).then(function (cs) {
      n.children = realColumnNodes(n, cs || []);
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
/* 递归刷新到最下级：数据源→命名空间→表→列；命名空间→表→列；表→列。
   元数据请求限并发（每项单独开连接，整库/整源一次打满会拖垮服务端）；单项失败不阻断其他节点 */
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
function listTablesOf(n) { return api.listTables(n.conn, n.namespace); }
function listColumnsOf(n) { return api.listColumns(n.conn, n.namespace, n.label); }
async function refreshRec(n, job) {
  function step(add) { job.done += 1; job.total += (add || 0); paintRefresh(); }
  async function tableCols(tb) {
    try {
      var cs = await limitRefresh(function () { return listColumnsOf(tb); });
      tb.children = realColumnNodes(tb, cs || []);
      tb.lazy = null;
    } catch (e) { job.failed += 1; }
    step(0);
  }
  async function schemaTables(sc) {
    try {
      var ts = await limitRefresh(function () { return listTablesOf(sc); });
      sc.children = (ts || []).map(function (t) { return realTableNode(sc, t); });
      sc.lazy = null;
      step(sc.children.length);
      await Promise.all(sc.children.map(tableCols));
    } catch (e) { job.failed += 1; step(0); }
  }
  if (n.kind === 'ds') {
    var en = dsEntryById(n.dsId);
    if (!en) throw new Error('未找到数据源配置');
    var kind = entryKind(en);
    if (!driverOf(kind)) throw new Error('未知驱动：' + kind);
    var dbs = await limitRefresh(function () { return api.listDatabases(connOfEntry(en)); });
    n.children = makeRealDsNode(en, dbs || []).children;
    n.badge = String(n.children.length);
    step(n.children.length);
    await Promise.all(n.children.map(schemaTables));
  } else if (n.kind === 'namespace') {
    var ts = await limitRefresh(function () { return listTablesOf(n); });
    n.children = (ts || []).map(function (t) { return realTableNode(n, t); });
    n.lazy = null;
    step(n.children.length);
    await Promise.all(n.children.map(tableCols));
  } else if (n.kind === 'table') {
    var cs = await limitRefresh(function () { return listColumnsOf(n); });
    n.children = realColumnNodes(n, cs || []);
    n.lazy = null;
    step(0);
  }
}
async function refreshNode(n, done) {
  if (!REAL_MODE) { WB.toast('数据源已刷新 · 3 个在线 · 42 ms', 'success'); if (done) done(); return; }
  if (!consoleNode(n)) { if (done) done(); return; }
  if (n.kind === 'ds') {
    var kind = n.driverKind || (n.conn && n.conn.kind) || '';
    if (!driverOf(kind)) {
      WB.toast(driversError ? '驱动列表不可用，无法刷新' : ('未知驱动：' + kind + '，无法刷新'), 'info', 3000);
      if (done) done();
      return;
    }
  }
  var nsWord = n.kind === 'namespace' ? ((driverOf(n.driverKind) || {}).namespaceLabel || '命名空间') : '';
  var job = { label: (n.kind === 'ds' ? '数据源 ' : n.kind === 'namespace' ? nsWord + ' ' : '表 ') + n.label, t0: Date.now(), done: 0, total: 1, failed: 0 };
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
/* 后端 list_databases 已按驱动剔除系统命名空间；前端不再过滤 */
function makeRealDsNode(entry, dbs) {
  var kind = entryKind(entry);
  var conn = connOfEntry(entry);
  var kids = (dbs || []).map(function (d) {
    return { id: 'rdb-' + entry.id + '-' + d, kind: 'namespace', dsId: String(entry.id), driverKind: kind, conn: conn, namespace: d, label: d, lazy: 'tables', children: null };
  });
  return { id: 'rds-' + entry.id, kind: 'ds', dsId: String(entry.id), driverKind: kind, conn: conn, label: entry.name, badge: String(kids.length), children: kids };
}
function bootReal() {
  return api.loadDatasources().then(function (list) {
    dsList = Array.isArray(list) ? list : [];
    hydrateSessionTabs();
    TREE.length = 0; reindexTree();
    dsList.forEach(function (entry) {
      var kind = entryKind(entry);
      if (!driverOf(kind)) {
        /* 未知 kind 或驱动列表不可用：只读展示，不尝试连接、不伪造能力 */
        TREE.push({ id: 'rds-' + entry.id, kind: 'ds', dsId: String(entry.id), driverKind: kind, conn: connOfEntry(entry), label: entry.name, children: [] });
        reindexTree(); renderTree(); renderSchemaMenu(); syncCapabilities();
        return;
      }
      api.listDatabases(connOfEntry(entry)).then(function (dbs) {
        TREE.push(makeRealDsNode(entry, dbs || [])); reindexTree(); renderTree(); renderSchemaMenu(); syncCapabilities();
      }).catch(function (e) {
        TREE.push({ id: 'rds-' + entry.id, kind: 'ds', dsId: String(entry.id), driverKind: kind, conn: connOfEntry(entry), label: entry.name, badge: '离线', children: [] });
        reindexTree(); renderTree(); renderSchemaMenu(); syncCapabilities();
        WB.toast('连接 ' + entry.name + ' 失败：' + e, 'danger', 4200);
      });
    });
    renderTree(); renderSchemaMenu(); syncCapabilities();
  }).catch(function (e) { hydrateSessionTabs(); WB.toast('读取数据源配置失败：' + e, 'danger', 4200); });
}
function selectNode(n) {
  state.selectedId = n.id;
  if (typeof syncCapabilities === 'function') syncCapabilities();
}
function scrollSelIntoView(smooth) {
  var el = treeEl.querySelector('[data-id="' + state.selectedId + '"]');
  if (el) el.scrollIntoView({ block: 'nearest', behavior: smooth ? 'smooth' : 'auto' });
}

/* 打开（或激活已存在的）表数据页签；按 node.dsId 取当前 entry 做独立连接快照 {kind,options} 存入 tab；去重按 dsId+namespace+table+driverKind */
function openTableTab(node) {
  if (!node || node.kind !== 'table') return;
  /* 查询执行中或事务提交/回滚中禁止新建并切走当前页签：避免结果画错页/会话回写错位 */
  if (state.txBusy) { WB.toast('事务提交/回滚中，请稍候', 'warning', 2400); return; }
  if (state.running) { WB.toast('查询执行中，请稍候或先停止', 'warning', 2400); return; }
  blurTableInputs();
  var dsId = (node.dsId === undefined || node.dsId === null) ? '' : String(node.dsId);
  var en = dsId ? dsEntryById(dsId) : null;
  var kind = node.driverKind || (en ? entryKind(en) : '') || (node.conn && node.conn.kind) || '';
  if (!driverOf(kind)) {
    WB.toast(driversError ? '驱动列表不可用，无法打开表' : ('未知驱动' + (kind ? '：' + kind : '') + '，无法打开表'), 'danger', 3600);
    return;
  }
  var conn = en ? connOfEntry(en) : (node.conn ? connOfEntry(node.conn) : null);
  if (!conn) { WB.toast('未找到数据源连接', 'danger', 3000); return; }
  var namespace = node.namespace || '', tbl = node.label;
  for (var k = 0; k < state.tabs.length; k++) {
    var t = state.tabs[k];
    if (t.kind === 'table' && t.table === tbl && t.db === namespace && String(t.dsId || '') === dsId &&
        (t.driverKind || (t.conn && t.conn.kind) || '') === kind) {
      if (k !== state.active) switchTab(k); else loadEditor();
      return;
    }
  }
  var tab = { kind: 'table', name: tbl, table: tbl, db: namespace, dsId: dsId, driverKind: kind, conn: conn, dirty: false, tbl: newTableState() };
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
  if (node.kind === 'ds' || node.kind === 'namespace' || node.kind === 'folder' || node.lazy) toggleExpand(node, renderTree);
  renderTree();
});

/* 右键菜单：按选中节点刷新（数据源→命名空间列表 / 命名空间→表 / 表→列） */
var ctxEl = document.createElement('div');
ctxEl.className = 'wb-ctx';
  ctxEl.innerHTML =
    '<button class="wb-mi" data-cmd="refresh" type="button"><svg class="ic ic-xs"><use href="#i-refresh"/></svg><span>刷新</span></button>' +
  '<button class="wb-mi" data-cmd="newConsole" type="button"><svg class="ic ic-xs"><use href="#i-console"/></svg><span>新建控制台</span></button>';
document.getElementById('wbApp').appendChild(ctxEl);
function hideCtx() { ctxEl.classList.remove('is-open'); }
function consoleNode(n) { return n && (n.kind === 'ds' || n.kind === 'namespace' || n.kind === 'table'); }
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
    else WB.toast('请选中数据源、命名空间或表', 'info');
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
