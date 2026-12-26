"use strict";
/* workbench.js — Datum 工作台原型主逻辑（自写实现，数据全部静态/占位生成） */

/* ============ 常量与静态数据 ============ */
var KEYWORD_LIST = ('SELECT FROM WHERE AND OR NOT NULL IS IN EXISTS BETWEEN LIKE ILIKE GROUP BY ORDER LIMIT OFFSET AS JOIN LEFT RIGHT INNER OUTER FULL ON USING UNION ALL DISTINCT INSERT INTO VALUES UPDATE SET DELETE CREATE TABLE ALTER DROP INDEX VIEW SCHEMA PRIMARY KEY FOREIGN REFERENCES DEFAULT CONSTRAINT EXPLAIN ANALYZE BUFFERS VERBOSE INTERVAL CASE WHEN THEN ELSE END ASC DESC HAVING WITH RECURSIVE RETURNING TRUNCATE CASCADE IF BEGIN COMMIT ROLLBACK').split(' ');
var KEYWORDS = new Set(KEYWORD_LIST);
var TYPE_WORDS = new Set(('INT INTEGER BIGINT SMALLINT TEXT VARCHAR CHAR NUMERIC DECIMAL BOOLEAN DATE TIMESTAMP TIMESTAMPTZ JSON JSONB UUID SERIAL REAL DOUBLE BYTEA').split(' '));
var FUNC_WORDS = new Set(('COUNT SUM AVG MIN MAX COALESCE DATE_TRUNC NOW LOWER UPPER LENGTH ROUND CAST PG_SIZE_PRETTY PG_TOTAL_RELATION_SIZE PG_RELATION_SIZE SUBSTRING CONCAT').split(' '));

var TABLES = ['crm_calendar', 'crm_ddi', 'crm_ddi_by_window', 'crm_ddi_sync', 'crm_dict_type', 'crm_drugstore_affiliation', 'crm_drugstore_affiliation_by_window', 'crm_drugstore_affiliation_sync', 'crm_estimate_sale', 'crm_f1_f2', 'crm_f1_f2_sync', 'crm_fill_config', 'crm_hospital_property', 'crm_index', 'crm_index_by_window', 'crm_job_agent_ym', 'crm_job_by_window', 'crm_job_hospital_by_window', 'crm_job_hospital_ym', 'crm_job_hospital_ym_sync', 'crm_job_ym', 'crm_job_ym_f1_f2_period'];

var COL_DEF = {
  crm_calendar: [['id', 'bigint', 'pk'], ['title', 'varchar(128)'], ['clinic_id', 'int'], ['doctor_id', 'int'], ['start_time', 'datetime'], ['end_time', 'datetime'], ['status', 'varchar(16)'], ['created_at', 'datetime']],
  crm_index: [['id', 'bigint', 'pk'], ['index_code', 'varchar(32)'], ['index_name', 'varchar(128)'], ['period', 'varchar(8)'], ['value', 'decimal(18,4)']],
  crm_hospital_property: [['id', 'bigint', 'pk'], ['hospital_code', 'varchar(32)'], ['property_key', 'varchar(64)'], ['property_value', 'varchar(255)']],
  crm_dict_type: [['id', 'bigint', 'pk'], ['dict_code', 'varchar(32)', 'uq'], ['dict_name', 'varchar(128)'], ['enabled', 'tinyint(1)']]
};
function colsOf(name) {
  var def = COL_DEF[name] || [['id', 'bigint', 'pk'], ['code', 'varchar(32)'], ['name', 'varchar(128)'], ['status', 'varchar(16)'], ['created_at', 'datetime']];
  return def.map(function (r) { return { name: r[0], type: r[1], pk: r[2] === 'pk', uq: r[2] === 'uq' }; });
}

var PG_SCHEMAS = [['crm_pub', '0/5'], ['demo', '0/3'], ['postgres', '1/3'], ['prj_spic', '0/6'], ['rxsop_601', '5']];
var TREE = [
  { id: 'ds-pg-prd', kind: 'ds', ds: 'pg', label: 'sd-pg-prd', badge: '5', children: PG_SCHEMAS.map(function (s) { return { id: 'pgs-' + s[0], kind: 'schema', ds: 'pg', label: s[0], badge: s[1], children: [] }; }).concat([{ id: 'grp-srv', kind: 'folder', label: '服务器对象', children: [] }]) },
  { id: 'ds-pg-dev', kind: 'ds', ds: 'pg', label: 'sd-pg-dev', badge: '8', children: [] },
  { id: 'ds-mysql', kind: 'ds', ds: 'mysql', label: 'sd-mysql-dev', badge: '12', children: [
    { id: 'sc-dd', kind: 'schema', ds: 'mysql', schema: 'dd_openauthdb', label: 'dd_openauthdb', children: [] },
    { id: 'sc-hs-crm', kind: 'schema', ds: 'mysql', schema: 'hs_crm', label: 'hs_crm', children: [] },
    { id: 'sc-hs-test', kind: 'schema', ds: 'mysql', schema: 'hs_test', label: 'hs_test', children: [
      { id: 'grp-tables', kind: 'folder', ds: 'mysql', schema: 'hs_test', label: '表', badge: '49', children: TABLES.map(function (t) {
        return { id: 't-' + t, kind: 'table', ds: 'mysql', schema: 'hs_test', label: t, children: colsOf(t).map(function (c) {
          return { id: 'col-' + t + '-' + c.name, kind: 'column', label: c.name, type: c.type, pk: c.pk, uq: c.uq, children: null };
        }) };
      }) }
    ] }
  ] }
];
var INIT_EXPANDED = ['ds-pg-prd', 'ds-mysql', 'sc-hs-crm', 'sc-hs-test', 'grp-tables'];

function pad2(n) { return (n < 10 ? '0' : '') + n; }
function timeStr() { var d = new Date(); return pad2(d.getHours()) + ':' + pad2(d.getMinutes()) + ':' + pad2(d.getSeconds()); }

/* §6.2 calendar 数据集（128 行，占位生成公式） */
function buildCalendar() {
  var titles = ['晨间查房', '专家门诊', '复诊随访', '健康宣教', '多学科会诊', '夜间急诊', '术后复查', '慢病管理'];
  var zones = ['一诊区', '二诊区', '三诊区', '特需门诊'];
  var statuses = ['completed', 'confirmed', 'confirmed', 'scheduled', 'completed', 'cancelled', 'confirmed'];
  var rows = [];
  for (var i = 0; i < 128; i++) {
    var day = 1 + (i % 21);
    var hour = 8 + ((i * 5 + 3) % 10);
    var minute = [0, 15, 30, 45][(i * 3) % 4];
    var dur = [30, 45, 60][(i * 7) % 3];
    var endTotal = hour * 60 + minute + dur;
    rows.push({
      id: 880301 + i,
      title: titles[(i * 5 + 1) % 8] + ' · ' + zones[i % 4],
      clinic_id: 101 + ((i * 7) % 28),
      doctor_id: 2001 + ((i * 5) % 22),
      start_time: '2026-12-' + pad2(day) + ' ' + pad2(hour) + ':' + pad2(minute) + ':00',
      end_time: '2026-12-' + pad2(day) + ' ' + pad2(Math.floor(endTotal / 60)) + ':' + pad2(endTotal % 60) + ':00',
      status: statuses[(i * 3 + day) % 7]
    });
  }
  return rows;
}

var CAL_COLS = [
  { name: 'id', type: 'bigint', kind: 'num' },
  { name: 'title', type: 'varchar(128)', kind: 'text' },
  { name: 'clinic_id', type: 'int', kind: 'num' },
  { name: 'doctor_id', type: 'int', kind: 'num' },
  { name: 'start_time', type: 'datetime', kind: 'date' },
  { name: 'end_time', type: 'datetime', kind: 'date' },
  { name: 'status', type: 'varchar(16)', kind: 'text' }
];
var CAL_ROWS = buildCalendar().map(function (r) { return [r.id, r.title, r.clinic_id, r.doctor_id, r.start_time, r.end_time, r.status]; });
var DS_CALENDAR = { name: 'crm_calendar', cols: CAL_COLS, rows: CAL_ROWS };

var DS_PREVIEW = {
  name: 'crm_calendar',
  cols: [CAL_COLS[0], CAL_COLS[1], CAL_COLS[2], CAL_COLS[4], CAL_COLS[6]],
  rows: CAL_ROWS.slice(0, 6).map(function (r) { return [r[0], r[1], r[2], r[4], r[6]]; })
};

var DS_TABLE_STATUS = {
  name: 'table_status',
  cols: [
    { name: 'table_name', type: 'varchar(64)', kind: 'text' },
    { name: 'engine', type: 'varchar(16)', kind: 'text' },
    { name: 'rows_est', type: 'bigint', kind: 'num' },
    { name: 'data_size', type: 'varchar(16)', kind: 'text' },
    { name: 'index_size', type: 'varchar(16)', kind: 'text' },
    { name: 'comment', type: 'varchar(255)', kind: 'text' }
  ],
  rows: [
    ['crm_calendar', 'InnoDB', 1284220, '312 MB', '96 MB', '医生排班与日程'],
    ['crm_ddi', 'InnoDB', 482110, '128 MB', '40 MB', '药物相互作用字典'],
    ['crm_estimate_sale', 'InnoDB', 2044118, '640 MB', '210 MB', '预估销售额'],
    ['crm_job_ym', 'InnoDB', 98211, '44 MB', '12 MB', '年度任务'],
    ['crm_index', 'InnoDB', 1284, '1 MB', '0.2 MB', '指标字典'],
    ['crm_hospital_property', 'InnoDB', 3104, '2 MB', '0.5 MB', '院区属性']
  ]
};

/* ============ 状态 ============ */
var state = {
  theme: 'light', density: 'standard',
  tx: 'auto', schema: 'hs_test',
  hideCounts: false, hideEmpty: false,
  expanded: new Set(INIT_EXPANDED),
  selectedId: 't-crm_calendar',
  tabs: [],
  active: 0, seq: 0,
  dataset: DS_CALENDAR, sort: null, selRow: null, focusCell: null, countCls: '',
  results: [], activeResult: 0,
  pendingEdits: 0, undoStack: [], txStatus: 'idle',
  notes: [], running: false, cancelling: false, txBusy: false, runConn: null,
  treeVis: []
};

/* ============ DOM ============ */
function $(id) { return document.getElementById(id); }
var appEl = $('wbApp'), treeEl = $('tree'), tabList = $('tabList'), bcConsole = $('bcConsole');
var checkIcon = $('checkIcon');
var band = $('band'), resTabs = $('resTabs');
var paneGrid = $('paneGrid'), paneOut = $('paneOut'), panePlan = $('panePlan');
var btnRun = $('btnRun'), btnStop = $('btnStop'), btnTree = $('btnTree');
var txLabelEl = $('txLabel'), schemaLabelEl = $('schemaLabel');
var sbSchema = $('sbSchema'), sbTx = $('sbTx'), sbDensity = $('sbDensity'), sbCursor = $('sbCursor'), sbRefresh = $('sbRefresh'), sbRefreshLabel = $('sbRefreshLabel'), sbRefreshTime = $('sbRefreshTime'), sbRefreshFill = $('sbRefreshFill');
var notifyEmpty = $('notifyEmpty'), notifyList = $('notifyList');

function esc(s) { return String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;'); }
function activeTab() { return state.tabs[state.active]; }
function tabText(t) { return t.name + (t.db ? ' · ' + t.db : ''); }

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
    TAURI.invoke('tx_rollback', { sessionId: sid }).catch(function (e) {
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
  state.tabs.push({ name: 'console_' + state.seq, sql: '', dirty: false, db: bind.db || '', dsId: bind.dsId || '', tx: 'auto', txSession: null });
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
  var db = (node.kind === 'schema' || node.kind === 'table') ? node.schema : '';
  var dsId = node.kind === 'ds' ? String(node.id).replace(/^rds-/, '') : '';
  if (!dsId) {
    var en = dsList.filter(function (x) { return x.host === node.host && String(x.port) === String(node.port) && x.user === node.user; })[0];
    dsId = en ? String(en.id) : '';
  }
  createConsole({ db: db, dsId: dsId });
}

function markDirty() {
  var t = activeTab();
  if (isConsoleTab(t) && !t.dirty) { t.dirty = true; renderTabs(); }
  scheduleSaveSession();
}

/* ============ 表数据页签（DataGrip 风格可编辑表格） ============ */
var BT = String.fromCharCode(96);
function escId(name) { return BT + String(name).split(BT).join(BT + BT) + BT; }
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
  if (!c || c.host === undefined || c.host === null || c.host === '') return null;
  return c;
}
function tableReqBase(tab) {
  var en = tableConn(tab);
  if (!en) throw new Error('未找到数据源连接');
  return { host: en.host, port: en.port, user: en.user, password: en.password, db: tab.db, table: tab.table };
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
    tv.loading = false; tv.error = '当前为浏览器预览，表数据需要桌面端连接 MySQL';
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
  if (activeTab() === tab) renderTableView();
  TAURI.invoke('table_meta', base).then(function (meta) {
    if (tv.reqSeq !== seq) return null;
    meta = meta || {};
    /* 列可能已被 DROP/RENAME：先按最新 meta.columns 清理失效列筛选，再用清理后的有效 WHERE 请求行，避免 Unknown column 卡死加载 */
    if (meta.columns && meta.columns.length) pruneColFilters(tv, meta.columns);
    var rowArgs = { host: base.host, port: base.port, user: base.user, password: base.password, db: base.db, table: base.table,
      whereExpr: tableWhereExpr(tv), orderExpr: tv.orderExpr || '', limit: tv.limit, offset: tv.offset };
    return TAURI.invoke('table_rows', rowArgs).then(function (rr) { return { meta: meta, rr: rr || {} }; });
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
      return { name: c.name, ty: c.ty || c.type || '', nullable: !!c.nullable, def: c.default, extra: c.extra || '',
        _pk: !!c.pk, auto: !!c.auto || /auto_increment/i.test(c.extra || ''), generated: !!c.generated, binary: !!c.binary };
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
function renderTableGrid(tv) {
  var cols = tv.columns || [];
  var rows = tv.rows.concat(tv.newRows);
  var sel = tv.sel;
  var h = '<table class="result-table tb-table"><thead><tr><th class="rownum" title="行号">#</th>';
  cols.forEach(function (col, c) {
    var sorted = !!(tv.sort && tv.sort.c === c);
    var key = isPkColumn(tv, col) ? '<svg class="ic ic-xs tb-pk" aria-label="主键"><use href="#i-key"/></svg>' : '';
    var binary = isBinaryCol(col);
    var filterOn = !binary && hasColFilter(tv, col.name);
    var filterBtn = binary ? '' : '<button type="button" class="tb-filter-btn' + (filterOn ? ' is-on' : '') + '" data-tbc="' + c + '" title="按值筛选 ' + esc(col.name) + '" aria-label="按值筛选 ' + esc(col.name) + '" aria-haspopup="dialog">' + FUNNEL_SVG + '</button>';
    h += '<th class="' + (sorted ? 'is-sorted ' : '') + (binary ? '' : 'has-filter') + '" data-tbc="' + c + '" title="点击按 ' + esc(col.name) + ' 排序（升序 → 降序 → 取消）">' +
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
      var kind = binary ? 'text' : realColKind(col.ty);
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
    tvEls.grid.innerHTML = renderTableGrid(tv);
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
  setTbBtn('refresh', busy);
  setTbBtn('add', busy || !tv.meta || !tv.editable);
  setTbBtn('del', busy || !tv.meta || !tv.editable || !selRow);
  setTbBtn('null', busy || !canSetNull(tv, tv.sel));
  setTbBtn('commit', busy || !tv.meta || !tv.editable || pc.total === 0);
  setTbBtn('rollback', busy || !tv.meta || !tv.editable || pc.total === 0);
  setTbBtn('ddl', tv.saving);
  setTbBtn('alter', busy || !tv.meta || !tv.editable);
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
  setTbBtn('del', busy || !tv.meta || !tv.editable || !selRow);
  setTbBtn('null', busy || !canSetNull(tv, tv.sel));
  var nullBtn = tvEls.view.querySelector('[data-tb="null"]');
  if (nullBtn) nullBtn.title = !selRow ? '先选中一个单元格' : (tv.sel && tv.columns[tv.sel.c] && !tv.columns[tv.sel.c].nullable ? '该列 NOT NULL，不能设为 NULL' : '把选中单元格设为 NULL（仅 nullable 可写列）；清空输入框是空字符串');
}

/* ---- 编辑：双击 / Enter / F2 ---- */
function applyTableCellValue(tab, row, col, c, raw) {
  var tv = tab.tbl;
  if (tv.loading || tv.saving) return;
  if (row.isNew) {
    if (!colWritableNew(tv, col)) return;
    row.vals[c] = raw;
    row.touched[c] = true;
  } else {
    if (row.deleted || !colWritable(tv, col)) return;
    row.cur[c] = sameCellVal(raw, row.orig[c]) ? row.orig[c] : raw;
  }
  if (raw === '' && (realColKind(col.ty) === 'num' || realColKind(col.ty) === 'date')) {
    WB.toast('“' + col.name + '”为空字符串（不是 NULL）；如需 NULL 请用「设为 NULL」', 'info', 2800);
  }
  refreshTableDirty(tab);
}
function startTableCellEdit(tab, rid, c) {
  var tv = tab.tbl;
  if (tv.loading || tv.saving || tv.editing) return;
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
  TAURI.invoke('table_apply_edits', { host: base.host, port: base.port, user: base.user, password: base.password, db: base.db, table: base.table, edits: edits }).then(function (res) {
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
  tv.editing = null;
  var q = BT + BT;
  var sql = 'SHOW CREATE TABLE ' + BT + String(tab.db).split(BT).join(q) + BT + '.' + BT + String(tab.table).split(BT).join(q) + BT + ';';
  /* 新建控制台并填入 SQL，再走现有 runQuery 真实执行路径 */
  if (!createConsole({ db: tab.db, dsId: tab.dsId || '' })) return;
  edSetValue(sql);
  if (!ed) { var ct = activeTab(); if (ct) ct.sql = sql; }
  if (REAL_MODE && ed) runQuery();
  else WB.toast('已在新的控制台填入 DDL（浏览器预览不执行）', 'info', 2600);
}
function csvField(v) {
  if (v === null || v === undefined) return '';
  var s = String(v);
  return /[",\r\n]/.test(s) ? '"' + s.replace(/"/g, '""') + '"' : s;
}
function downloadText(fname, text, mime) {
  var blob = new Blob([text], { type: mime });
  var url = URL.createObjectURL(blob);
  var a = document.createElement('a');
  a.href = url; a.download = fname; a.style.display = 'none';
  document.body.appendChild(a);
  a.click();
  setTimeout(function () { if (a.parentNode) a.parentNode.removeChild(a); URL.revokeObjectURL(url); }, 1200);
}
/* ============ 控制台 SQL 保存 / 查询历史（localStorage，最多 20 条去重置顶） ============ */
var HIST_KEY = 'datum_query_history', HIST_MAX = 20;
function saveSql() {
  var tab = activeTab();
  if (!isConsoleTab(tab)) { WB.toast('当前没有控制台页签，先新建查询控制台', 'info', 2400); return; }
  var sql = (tab.model && tab.model.getValue) ? tab.model.getValue() : (ed ? edValue() : (tab.sql || ''));
  if (!sql || !String(sql).trim()) { WB.toast('当前控制台 SQL 为空，没有可保存的内容', 'info', 2600); return; }
  var base = String(tab.name || 'query').replace(/[\\/:*?"<>|\s]+/g, '_').replace(/^_+|_+$/g, '') || 'query';
  var fname = base + '.sql';
  downloadText(fname, sql, 'application/sql;charset=utf-8');
  WB.toast('已保存 ' + fname, 'success', 2600);
}
function loadQueryHistory() {
  try {
    var raw = window.localStorage ? window.localStorage.getItem(HIST_KEY) : null;
    var list = raw ? JSON.parse(raw) : [];
    if (!Array.isArray(list)) return [];
    return list.filter(function (x) { return x && typeof x.sql === 'string' && x.sql.trim(); }).slice(0, HIST_MAX);
  } catch (e) { return []; }
}
function saveQueryHistory(list) {
  try { if (window.localStorage) window.localStorage.setItem(HIST_KEY, JSON.stringify(list)); } catch (e) { /* 隐私模式/配额满：忽略写入失败，不阻塞执行 */ }
}
function recordQueryHistory(sql) {
  var text = String(sql === null || sql === undefined ? '' : sql).trim();
  if (!text) return;
  var list = loadQueryHistory().filter(function (x) { return x.sql !== text; });
  list.unshift({ sql: text, time: timeStr() });
  saveQueryHistory(list.slice(0, HIST_MAX));
}
function truncSqlOneLine(sql) {
  var one = String(sql).replace(/\s+/g, ' ').trim();
  return one.length > 72 ? one.slice(0, 72) + '…' : one;
}
function renderHistoryMenu() {
  var el = $('histMenu');
  if (!el) return;
  var list = loadQueryHistory();
  if (!list.length) {
    el.innerHTML = '<div class="wb-hist-empty">暂无查询历史<br><small>执行控制台语句后自动记录（最多 ' + HIST_MAX + ' 条）</small></div>';
    return;
  }
  var h = '<div class="wb-hist-head"><span class="wb-hist-title">查询历史</span><button type="button" class="wb-hist-clear" data-hist-clear="1">清空历史</button></div>';
  list.forEach(function (x, i) {
    h += '<button type="button" class="wb-mi wb-hist-item" data-hist-i="' + i + '" role="menuitem" title="' + esc(x.sql) + '">' +
      '<span class="wb-hist-time">' + esc(x.time || '') + '</span><span class="wb-hist-sql">' + esc(truncSqlOneLine(x.sql)) + '</span></button>';
  });
  el.innerHTML = h;
}
function useHistoryQuery(idx) {
  var item = loadQueryHistory()[idx];
  if (!item) { WB.toast('该历史记录已不存在', 'info', 2000); return; }
  var tab = activeTab();
  if (!isConsoleTab(tab)) {
    var ci = -1;
    for (var k = state.tabs.length - 1; k >= 0; k--) if (isConsoleTab(state.tabs[k])) { ci = k; break; }
    if (ci >= 0) switchTab(ci);
    else createConsole(selDbInfo());
    tab = activeTab();
  }
  if (!isConsoleTab(tab)) return;
  tab.sql = item.sql;
  if (ed && monacoReady) { edSetValue(item.sql); edFocus(); }
  else if (tab.model && tab.model.setValue) tab.model.setValue(item.sql);
  markDirty();
  WB.toast('已载入历史 SQL', 'success', 1800);
}
document.addEventListener('click', function (e) {
  var it = e.target.closest ? e.target.closest('[data-hist-i]') : null;
  if (it) { var idx = Number(it.dataset.histI); closeAllPops(); useHistoryQuery(idx); return; }
  var clr = e.target.closest ? e.target.closest('[data-hist-clear]') : null;
  if (clr) { closeAllPops(); saveQueryHistory([]); WB.toast('查询历史已清空', 'info', 1800); }
});
/* SQL INSERT 数值字面量：仅数值类型且值能完整匹配十进制/科学计数法时裸输出，否则返回 null 走字符串转义 */
var SQL_NUM_TYPES = { tinyint: 1, smallint: 1, mediumint: 1, int: 1, integer: 1, bigint: 1, float: 1, double: 1, real: 1, decimal: 1, numeric: 1, year: 1 };
function sqlNumLiteral(ty, v) {
  var base = String(ty || '').toLowerCase().split('(')[0].trim().split(/\s+/)[0]; /* 去掉长度与 unsigned/zerofill 修饰 */
  if (!SQL_NUM_TYPES[base]) return null;
  var s = String(v).trim();
  return /^[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?$/.test(s) ? s : null;
}
function sqlValue(ty, v) {
  if (v === null || v === undefined) return 'NULL';
  var n = sqlNumLiteral(ty, v);
  return n !== null ? n : sqlStr(v);
}
/* 表数据导出格式（单页导出与全表导出共用）：cols 与行数组下标对齐；二进制/生成列仅 SQL INSERT 跳过；失败返回 {error} */
function tableExportFile(cols, rows, db, table, fmt) {
  var baseName = db + '.' + table;
  if (fmt === 'json') {
    var objs = rows.map(function (cur) {
      var o = Object.create(null); /* 列名可为 __proto__ 等保留字，避免普通对象丢键 */
      cols.forEach(function (c, i) { var v = cur[i]; o[c.name] = (v === null || v === undefined) ? null : String(v); });
      return o;
    });
    return { fmtLabel: 'JSON', text: JSON.stringify(objs, null, 2) + '\n', fname: baseName + '.json', mime: 'application/json;charset=utf-8' };
  }
  if (fmt === 'sql') {
    /* 二进制/bit/空间列只读且显示值（HEX/BIN/WKT）不是原始字面量，生成列不能显式写值：SQL INSERT 跳过这两类列（CSV/JSON 仍全列导出） */
    var icols = [];
    cols.forEach(function (c, i) { if (!isBinaryCol(c) && !c.generated) icols.push({ name: c.name, ty: c.ty, i: i }); });
    if (!icols.length) return { error: '没有可生成 INSERT 的非二进制、非生成列' };
    var head = 'INSERT INTO ' + escId(db) + '.' + escId(table) + ' (' + icols.map(function (c) { return escId(c.name); }).join(', ') + ') VALUES (';
    var stmts = rows.map(function (cur) {
      return head + icols.map(function (c) { return sqlValue(c.ty, cur[c.i]); }).join(', ') + ');';
    });
    return { fmtLabel: 'SQL', text: stmts.length ? stmts.join('\n') + '\n' : '', fname: baseName + '.sql', mime: 'application/sql;charset=utf-8' };
  }
  var lines = [cols.map(function (c) { return csvField(c.name); }).join(',')];
  rows.forEach(function (cur) { lines.push(cols.map(function (_, i) { return csvField(cur[i]); }).join(',')); });
  return { fmtLabel: 'CSV', text: '\ufeff' + lines.join('\r\n') + '\r\n', fname: baseName + '.csv', mime: 'text/csv;charset=utf-8' };
}
/* 表数据单页导出：当前已加载行（row.cur，含未提交编辑），排除待删除，不含待插入新行；列顺序按 meta.columns */
function exportTableData(tab, fmt) {
  var tv = tab.tbl;
  if (tv.loading || tv.saving) return;
  if (!tv.meta || !tv.columns.length) { WB.toast('表数据尚未加载', 'info', 2200); return; }
  var cols = tv.columns;
  var rows = [];
  tv.rows.forEach(function (row) { if (!row.deleted) rows.push(row.cur); });
  var out = tableExportFile(cols, rows, tab.db, tab.table, fmt);
  if (out.error) { WB.toast(out.error, 'info', 2600); return; }
  downloadText(out.fname, out.text, out.mime);
  WB.toast('已导出 ' + out.fmtLabel + '（' + rows.length + ' 行）到 ' + out.fname, 'success', 3000);
}
/* ============ 全表导出：后端在只读 REPEATABLE READ 快照里分批读取（不受单页 ROW_CAP 限制），按发起时的 WHERE/ORDER 导出整表 ============ */
var fullExportJob = null, FULL_EXPORT_PAGE = 1000;
function fullExportBusyUI() {
  var on = !!fullExportJob;
  document.querySelectorAll('[data-tb-export-all]').forEach(function (b) { b.disabled = on; });
  var exBtn = document.getElementById('tbExportBtn');
  if (!exBtn) return;
  if (on) { exBtn.disabled = true; return; }
  var t = activeTab(), tv = t && t.kind === 'table' ? t.tbl : null;
  if (tv) exBtn.disabled = !tv.meta || tv.loading || tv.saving;
}
function paintFullExportProgress() {
  var t = activeTab(), tv = t && t.kind === 'table' ? t.tbl : null;
  if (!tv || !tvEls.footState || tv.loading || tv.saving) return;
  tvEls.footState.textContent = (fullExportJob && fullExportJob.tab === t)
    ? ('正在导出全表 ' + fullExportJob.fetched + '/' + fullExportJob.total + '…') : '';
}
function fullExportEnd(job) {
  if (fullExportJob !== job) return;
  fullExportJob = null;
  fullExportBusyUI();
  paintFullExportProgress();
}
/* ponytail: 全表分批读取，但前端仍在内存聚合整表文本后一次下载；百万行级应改为边取边流式写文件 */
function exportFullTable(tab, fmt) {
  if (!TAURI) { WB.toast('当前为浏览器预览，全表导出需要桌面端连接 MySQL', 'info', 3200); return; }
  var tv = tab && tab.tbl;
  if (!tv || tv.loading || tv.saving) { WB.toast('表数据正在加载或提交中，请稍候', 'info', 2400); return; }
  if (!tv.meta) { WB.toast('表数据尚未加载', 'info', 2200); return; }
  if (fullExportJob) { WB.toast('正在导出全表，请稍候…', 'info', 2400); return; }
  if (pendingCounts(tv).total > 0) { WB.toast('有未提交修改，请先提交或回滚；全表导出只读取数据库已提交快照', 'warning', 3200); return; }
  var base;
  try { base = tableReqBase(tab); } catch (e) { WB.toast('导出全表失败：' + shortErr(errText(e)), 'danger', 4200); return; }
  /* 发起导出时立即快照列元数据（name/ty/binary/generated）：导出期间刷新/ALTER 重命名列也不影响 SQL 跳过 binary/generated 的判定 */
  var colSnap = (tv.columns || []).map(function (c) { return { name: c.name, ty: c.ty, binary: !!c.binary, generated: !!c.generated }; });
  var job = { tab: tab, fmt: fmt, total: 0, fetched: 0, sessionId: null, cols: colSnap };
  fullExportJob = job;
  fullExportBusyUI();
  paintFullExportProgress();
  WB.toast('正在导出全表 ' + (fmt === 'sql' ? 'SQL INSERT' : String(fmt).toUpperCase()) + '…', 'info', 2200);
  /* 捕获发起时的 WHERE/ORDER；后端 open 时固定只读快照，只含已提交数据 */
  var openArgs = { host: base.host, port: base.port, user: base.user, password: base.password, db: base.db, table: base.table,
    whereExpr: tableWhereExpr(tv), orderExpr: tv.orderExpr || '', pageSize: FULL_EXPORT_PAGE };
  var rows = [];
  TAURI.invoke('table_export_open', openArgs).then(function (open) {
    open = open || {};
    job.sessionId = open.sessionId || null;
    job.total = Number(open.total) || 0;
    if (!job.sessionId) throw new Error('后端未返回导出会话');
    paintFullExportProgress();
    function nextBatch() {
      return TAURI.invoke('table_export_fetch', { sessionId: job.sessionId }).then(function (batch) {
        batch = batch || {};
        var got = Array.isArray(batch.rows) ? batch.rows : [];
        /* 分页完整性校验：每批 offset 必须等于已收行数；异常直接抛给 catch（不下载半截、尝试关闭会话） */
        if (batch.offset !== rows.length) throw new Error('导出批次偏移不一致（期望 ' + rows.length + '，实际 ' + batch.offset + '），已中止导出');
        if (!got.length && !batch.done) throw new Error('导出批次为空但未完成，已中止导出');
        for (var i = 0; i < got.length; i++) rows.push(got[i]);
        job.fetched = rows.length;
        if (fullExportJob === job) paintFullExportProgress();
        if (batch.done) { job.sessionId = null; return; } /* done=true 时后端已自动结束会话 */
        return nextBatch();
      });
    }
    return nextBatch().then(function () {
      /* 下载前校验取到的总行数等于快照 COUNT(*)，不一致视为导出不完整 */
      if (rows.length !== job.total) throw new Error('导出数据不完整（已取 ' + rows.length + ' 行，预期 ' + job.total + ' 行），已中止导出');
      /* 导出列头取自 open.columns；SQL 类型/二进制/生成列标记与发起时列快照按列名对齐，复用单页导出的格式与转义 helper */
      var cols = (open.columns || []).map(function (c) {
        var mc = null;
        for (var k = 0; k < job.cols.length; k++) if (job.cols[k].name === c.name) { mc = job.cols[k]; break; }
        return mc || { name: c.name, ty: c.ty, binary: false, generated: false };
      });
      var out = tableExportFile(cols, rows, base.db, base.table, fmt);
      if (out.error) { fullExportEnd(job); WB.toast(out.error, 'info', 2600); return; }
      downloadText(out.fname, out.text, out.mime);
      fullExportEnd(job);
      WB.toast('已导出全表 ' + out.fmtLabel + '（' + rows.length + ' 行）到 ' + out.fname, 'success', 3600);
    });
  }).catch(function (e) {
    var msg = errText(e), sid = job.sessionId;
    job.sessionId = null;
    if (sid) { try { TAURI.invoke('table_export_close', { sessionId: sid }).catch(function () {}); } catch (x) { /* ignore */ } }
    fullExportEnd(job);
    WB.toast('导出全表失败：' + shortErr(msg), 'danger', 5200);
  });
}
/* 控制台查询结果导出：数据源为当前 state.dataset（真实 SELECT 与模拟数据集同一路径）；CSV NULL 输出空，JSON 保留行值原类型（NULL→null） */
function exportResultData(fmt) {
  var d = state.dataset || {};
  var cols = d.cols || [], rows = d.rows || [];
  if (!cols.length) { WB.toast('暂无可导出的查询结果', 'info', 2200); return; }
  var base = String(d.name || 'result').replace(/[^\w.-]+/g, '_') || 'result';
  var fmtLabel, text, fname, mime;
  if (fmt === 'json') {
    var objs = rows.map(function (row) {
      var o = Object.create(null); /* 列名可为 __proto__ 等保留字，避免普通对象丢键 */
      cols.forEach(function (c, i) { var v = row ? row[i] : null; o[c.name] = v === undefined ? null : v; });
      return o;
    });
    fmtLabel = 'JSON'; text = JSON.stringify(objs, null, 2) + '\n'; fname = base + '.json'; mime = 'application/json;charset=utf-8';
  } else {
    var lines = [cols.map(function (c) { return csvField(c.name); }).join(',')];
    rows.forEach(function (row) { lines.push(cols.map(function (_, i) { return csvField(row ? row[i] : null); }).join(',')); });
    fmtLabel = 'CSV'; text = '\ufeff' + lines.join('\r\n') + '\r\n'; fname = base + '.csv'; mime = 'text/csv;charset=utf-8';
  }
  downloadText(fname, text, mime);
  WB.toast('已导出 ' + fmtLabel + '（' + rows.length + ' 行）到 ' + fname, 'success', 3000);
}
document.addEventListener('click', function (e) {
  var fall = e.target.closest ? e.target.closest('[data-tb-export-all]') : null;
  if (fall) {
    var ftab = activeTab();
    closeAllPops();
    if (!fall.disabled && ftab && ftab.kind === 'table' && ftab.tbl) exportFullTable(ftab, fall.dataset.tbExportAll);
    return;
  }
  var tb = e.target.closest ? e.target.closest('[data-tb-export]') : null;
  if (tb) {
    var tab = activeTab();
    closeAllPops();
    if (tab && tab.kind === 'table' && tab.tbl) exportTableData(tab, tb.dataset.tbExport);
    return;
  }
  var rs = e.target.closest ? e.target.closest('[data-res-export]') : null;
  if (rs) { closeAllPops(); exportResultData(rs.dataset.resExport); }
});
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


/* ============ 编辑器（Monaco vendor）============ */
var ed = null, monacoReady = false, emptyModel = null;

function edValue() { return ed ? ed.getValue() : ''; }
function edSetValue(v) { if (ed) ed.setValue(v); }
function edFocus() { if (ed) ed.focus(); }

/* ============ SQL 切分 / 光标语句定位（与后端 split_stmts 同规则：引号/反引号/注释内的 ; 不切） ============ */
/* R10/R11：与后端 is_sql_ws / trim_sql / is_dash_comment 对齐——空白含 BOM(\uFEFF)、NEL(\u0085) 与全部 Unicode 空白(含 \x0B) */
function isSqlWs(c) { return c === '\uFEFF' || /\s/.test(c) || c === '\u0085'; }
function trimSQL(s) {
  s = String(s == null ? '' : s);
  var a = 0, b = s.length;
  while (a < b && isSqlWs(s.charAt(a))) a++;
  while (b > a && isSqlWs(s.charAt(b - 1))) b--;
  return s.slice(a, b);
}
/* `--` 行注释需后跟空白/控制字符/BOM 或位于输入末尾（MySQL 规则）；--x 不是注释 */
function isDashComment(sql, i) {
  if (sql.charAt(i) !== '-' || sql.charAt(i + 1) !== '-') return false;
  var c = sql.charAt(i + 2);
  return c === '' || isSqlWs(c) || /[\x00-\x1F\x7F]/.test(c);
}
/* 返回 [{ start, end, text }]：start/end 为分号间原始片段边界（含前导注释/换行），text 为 trimSQL 后交给后端的原文；纯空白/纯注释片段跳过；/*! 可执行注释保留。 */
function splitSqlStatements(sql) {
  sql = String(sql == null ? '' : sql);
  var stmts = [], start = 0, i = 0, n = sql.length, mode = 'normal';
  function pushRaw(end) {
    var raw = sql.slice(start, end), text = trimSQL(raw);
    if (text) {
      var info = firstSqlKeyword(text);
      if (!info.ok || info.kw) stmts.push({ start: start, end: end, text: text });
    }
  }
  while (i < n) {
    var c = sql.charAt(i);
    if (mode === 'normal') {
      if (c === ';') { pushRaw(i); start = i + 1; i++; continue; }
      if (c === "'" || c === '"' || c === '`') { mode = c === "'" ? 'single' : c === '"' ? 'double' : 'backtick'; }
      else if (c === '#') { mode = 'line'; }
      else if (isDashComment(sql, i)) { mode = 'line'; i++; }
      else if (c === '/' && sql.charAt(i + 1) === '*') { mode = 'block'; i++; }
    } else if (mode === 'line') {
      if (c === '\n') mode = 'normal';
    } else if (mode === 'block') {
      if (c === '*' && sql.charAt(i + 1) === '/') { mode = 'normal'; i++; }
    } else {
      var quote = mode === 'single' ? "'" : mode === 'double' ? '"' : '`';
      /* R5：反引号标识符内反斜杠是普通字符，只处理双写 `` 与闭合；单/双引号保留反斜杠转义与双写 */
      if (mode !== 'backtick' && c === '\\') { i++; }
      else if (c === quote) { if (sql.charAt(i + 1) === quote) i++; else mode = 'normal'; }
    }
    i++;
  }
  pushRaw(n);
  return stmts;
}
/* 镜像后端 first_keyword：跳过 SQL 空白(含 \v/BOM/NEL)/(/行注释/普通块注释；-- 需空白/控制/BOM/EOF 后才算注释；/*! 返回 ok:false（可执行，不能当纯注释丢弃）。 */
function firstSqlKeyword(sql) {
  var i = 0, n = sql.length;
  while (true) {
    while (i < n && (isSqlWs(sql.charAt(i)) || sql.charAt(i) === '(')) i++;
    if (i >= n) return { ok: true, kw: '' };
    if (sql.charAt(i) === '#' || isDashComment(sql, i)) {
      while (i < n && sql.charAt(i) !== '\n') i++;
      continue;
    }
    if (sql.charAt(i) === '/' && sql.charAt(i + 1) === '*') {
      if (sql.charAt(i + 2) === '!') return { ok: false, kw: '' };
      i += 2;
      while (i + 1 < n && !(sql.charAt(i) === '*' && sql.charAt(i + 1) === '/')) i++;
      i = (i + 1 < n) ? i + 2 : n;
      continue;
    }
    break;
  }
  var st = i;
  while (i < n && /[A-Za-z0-9_]/.test(sql.charAt(i))) i++;
  return { ok: true, kw: sql.slice(st, i).toUpperCase() };
}
/* R3：EXPLAIN 判定统一走 firstSqlKeyword（跳过前导 --/#/块注释与空白），不再用 ^\s*EXPLAIN 正则。 */
function isExplainSql(sql) {
  var info = firstSqlKeyword(String(sql == null ? '' : sql));
  return info.ok && info.kw === 'EXPLAIN';
}
/* 光标定位（R9）：片段内（含前导注释/换行）取该条；offset===end+1（分号后紧邻位置）仅当：
   (a) 下一字符是换行 \n/\r 或 EOF（分号后仍在同一行），或 (b) 下一可执行语句 start > offset（中间纯注释/空片段被跳过）时归前一句；
   否则（下一字符是后句代码/注释起点，如 SELECT 1;SELECT 2; 的 offset9）让后句命中。最后 fallback 取 start>=offset 的下一句，否则最后一句。 */
function locateSqlStatement(stmts, offset, sql) {
  if (!stmts.length) return null;
  var src = sql == null ? '' : String(sql), i, j, st, nextStart, nextCh;
  for (i = 0; i < stmts.length; i++) {
    st = stmts[i];
    if (offset >= st.start && offset <= st.end) return st;
    if (offset === st.end + 1) {
      nextCh = src.charAt(st.end + 1);
      nextStart = null;
      for (j = 0; j < stmts.length; j++) {
        /* R13：>= —— 恰好从 offset 开始的紧邻后句也算“后句命中”，不能被更后面的语句抢先判成前句（三语句及以上时原 > 会误归前句） */
        if (stmts[j].start >= offset && (nextStart == null || stmts[j].start < nextStart)) nextStart = stmts[j].start;
      }
      if (nextCh === '' || nextCh === '\n' || nextCh === '\r' || (nextStart != null && nextStart > offset)) return st;
    }
  }
  for (i = 0; i < stmts.length; i++) if (stmts[i].start >= offset) return stmts[i];
  return stmts[stmts.length - 1];
}
/* 执行目标：存在选区（rawSel.length>0）→ 只执行选中原文；全空白/纯注释/空壳选区返回 null 并提示，绝不回退光标。
   无选区（rawSel===''）才按光标定位语句；无可执行语句返回 null。 */
function getRunSql() {
  getRunSql._toasted = false;
  var text, offset = null, pos = null;
  if (ed) {
    var selObj = ed.getSelection ? ed.getSelection() : null;
    var rawSel = ed.getSelectedValue ? (ed.getSelectedValue() || '') : '';
    var model = ed.getModel ? ed.getModel() : null;
    if (!rawSel && selObj && model && model.getValueInRange) rawSel = model.getValueInRange(selObj) || '';
    if (rawSel.length > 0) {
      var sel = trimSQL(rawSel);
      if (sel && splitSqlStatements(sel).length) return sel;
      getRunSql._toasted = true;
      WB.toast('当前没有可执行的 SQL 语句', 'info', 2400);
      return null;
    }
    text = model && model.getValue ? model.getValue() : edValue();
    pos = ed.getPosition ? ed.getPosition() : (selObj && selObj.getEndPosition ? selObj.getEndPosition() : null);
    if (!pos && selObj && selObj.positionLineNumber) pos = { lineNumber: selObj.positionLineNumber, column: selObj.positionColumn };
    if (model && pos && model.getOffsetAt) offset = model.getOffsetAt(pos);
  } else {
    var tab = activeTab();
    text = isConsoleTab(tab) ? String(tab.sql || '') : '';
  }
  var stmts = splitSqlStatements(text);
  if (!stmts.length) return null;
  var stmt = locateSqlStatement(stmts, offset == null ? String(text).length : offset, text);
  return stmt ? stmt.text : null;
}

function loadEditor() {
  var t = activeTab();
  var isConsole = isConsoleTab(t);
  if (ed && monacoReady) {
    if (isConsole) {
      if (!t.model) t.model = monaco.editor.createModel(t.sql || '', 'sql');
      ed.setModel(t.model);
    } else if (!t) {
      if (!emptyModel) emptyModel = monaco.editor.createModel('', 'sql');
      ed.setModel(emptyModel);
    }
    /* 表数据页签不创建/覆盖 Monaco SQL model；编辑器隐藏 */
    if (isConsole) edFocus();
  }
  if (isConsole) {
    if (REAL_MODE) setSchema(t && t.db ? t.db : '未绑定', true);
    renderSchemaMenu();
  }
  syncTableChrome();
  syncTxUI();
}

function insertAtCursor(text) {
  if (!ed || !isConsoleTab(activeTab())) return;
  ed.executeEdits('wb', [{ range: ed.getSelection(), text: text, forceMoveMarkers: true }]);
  edFocus();
  markDirty();
}

/* 只允许在控制台页签上执行的命令：表数据页签激活时给出提示并返回 null */
function requireConsoleTab() {
  var t = activeTab();
  if (isConsoleTab(t)) return t;
  WB.toast(t ? '当前是表数据页签，请切换到控制台后执行 SQL' : '没有控制台，先新建查询控制台', 'info', 2200);
  return null;
}

function commentLine() {
  if (!requireConsoleTab()) return;
  if (ed) ed.trigger('wb', 'editor.action.commentLine');
}

function monacoTheme() {
  return { light: 'wb-light', dark: 'wb-dark', 'hc-light': 'hc-light', 'hc-dark': 'hc-black' }[state.theme] || 'wb-light';
}
/* DataGrip（IntelliJ）配色 */
function defineMonacoThemes() {
  monaco.editor.defineTheme('wb-dark', {
    base: 'vs-dark',
    inherit: true,
    rules: [
      { token: 'keyword', foreground: 'cc7832' },
      { token: 'string', foreground: '6a8759' },
      { token: 'number', foreground: '6897bb' },
      { token: 'comment', foreground: '808080', fontStyle: 'italic' },
      { token: 'type.identifier', foreground: 'bbb529' },
      { token: 'predefined', foreground: 'ffc66d' }
    ],
    colors: { 'editor.background': '#2b2b2b', 'editor.foreground': '#a9b7c6' }
  });
  monaco.editor.defineTheme('wb-light', {
    base: 'vs',
    inherit: true,
    rules: [
      { token: 'keyword', foreground: '0033b3' },
      { token: 'string', foreground: '067d17' },
      { token: 'number', foreground: '1750eb' },
      { token: 'comment', foreground: '8c8c8c', fontStyle: 'italic' },
      { token: 'type.identifier', foreground: '871094' },
      { token: 'predefined', foreground: 'a44e00' }
    ],
    colors: { 'editor.background': '#ffffff', 'editor.foreground': '#000000' }
  });
}

function initMonaco() {
  monacoReady = true;
  defineMonacoThemes();
  ed = monaco.editor.create($('monacoHost'), {
    model: null,
    theme: monacoTheme(),
    fontSize: 13,
    minimap: { enabled: false },
    automaticLayout: true,
    wordBasedSuggestions: 'off',
    scrollbar: { alwaysConsumeMouseWheel: false }
  });
  ed.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.Enter, function () { runQuery(); });
  ed.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.Slash, function () { ed.trigger('wb', 'editor.action.commentLine'); });
  ed.onDidChangeModelContent(function () { markDirty(); });
  ed.onDidChangeCursorPosition(function (e) { sbCursor.textContent = 'Ln ' + e.position.lineNumber + ', Col ' + e.position.column; });
  registerSqlCompletion();
  loadEditor();
}

/* ============ SQL 提示（schema 感知，数据来自树）============ */
function findSchemaNode(db) {
  var hit = null;
  (function walk(nodes) {
    nodes.forEach(function (n) {
      if (hit) return;
      if (n.kind === 'schema' && n.schema === db) { hit = n; return; }
      if (n.children) walk(n.children);
    });
  })(TREE);
  return hit;
}
function registerSqlCompletion() {
  var K = monaco.languages.CompletionItemKind;
  monaco.languages.registerCompletionItemProvider('sql', {
    triggerCharacters: ['.', '`'],
    provideCompletionItems: function (model, pos) {
      var line = model.getValueInRange({ startLineNumber: pos.lineNumber, startColumn: 1, endLineNumber: pos.lineNumber, endColumn: pos.column });
      var word = model.getWordUntilPosition(pos);
      var range = { startLineNumber: pos.lineNumber, endLineNumber: pos.lineNumber, startColumn: word.startColumn, endColumn: word.endColumn };
      var items = [];
      function push(label, kind, detail) { items.push({ label: label, kind: kind, insertText: label, range: range, detail: detail }); }
      var tab = activeTab();
      var db = tab && tab.db ? tab.db : (REAL_MODE ? null : state.schema);
      var node = db ? findSchemaNode(db) : (!REAL_MODE ? findSchemaNode(state.schema) : null);
      var m = /`?([A-Za-z_][\w$]*)`?\.\s*$/.exec(line);
      if (m) {
        var tn = node ? (node.children || []).filter(function (n) { return n.kind === 'table' && n.label === m[1]; })[0] : null;
        if (tn) ensureChildren(tn, function () {});
        if (tn && tn.children) tn.children.forEach(function (c) { push(c.label, K.Field, c.type || '列'); });
      } else {
        if (node) ensureChildren(node, function () {});
        if (node && node.children) node.children.forEach(function (n) { if (n.kind === 'table') push(n.label, K.Class, '表'); });
        KEYWORD_LIST.forEach(function (k) { push(k, K.Keyword, '关键字'); });
        FUNC_WORDS.forEach(function (f) { push(f, K.Function, '函数'); });
      }
      return { suggestions: items };
    }
  });
}

var BREAK_CLAUSES = ['LEFT OUTER JOIN', 'RIGHT OUTER JOIN', 'UNION ALL', 'LEFT JOIN', 'RIGHT JOIN', 'INNER JOIN', 'GROUP BY', 'ORDER BY', 'UNION', 'FROM', 'WHERE', 'HAVING', 'LIMIT', 'OFFSET', 'JOIN', 'VALUES'];
function breakClauses(l) {
  var parts = l.split(/('(?:[^']|'')*')/);
  for (var pi = 0; pi < parts.length; pi++) {
    if (pi % 2 === 1) continue;
    var seg = parts[pi];
    BREAK_CLAUSES.forEach(function (cl) {
      var re = new RegExp('\\s+' + cl.replace(/ /g, '\\s+') + '\\b', 'gi');
      seg = seg.replace(re, function (m) { return '\n' + m.trimStart(); });
    });
    parts[pi] = seg;
  }
  return parts.join('');
}

function formatSQL() {
  if (!requireConsoleTab()) return;
  var kwReSrc = KEYWORD_LIST.map(function (k) { return k.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'); }).join('|');
  var upperRe = new RegExp('\\b(' + kwReSrc + ')\\b', 'gi');
  var outLines = [];
  edValue().split('\n').forEach(function (line) {
    if (line.trimStart().indexOf('--') === 0) { outLines.push(line); return; }
    var l = line.replace(/\s+/g, ' ').trim();
    if (!l) { outLines.push(''); return; }
    l = l.replace(upperRe, function (w) { return w.toUpperCase(); });
    if (l.length > 60) l = breakClauses(l);
    outLines.push(l);
  });
  var text = outLines.join('\n');
  if (ed) ed.getModel().pushEditOperations([], [{ range: ed.getModel().getFullModelRange(), text: text }], function () { return null; });
  markDirty();
  WB.toast('SQL 已格式化（保留注释与参数占位符）', 'success');
}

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
  txLabelEl.textContent = 'Tx: ' + TX_LABEL[state.tx];
  syncChecks();
  updateSbTx();
}
/* 提交/回滚进行中：禁用相关按钮（工具栏/运行菜单/ tx 菜单），并阻断其它入口 */
function setTxBusy(busy) {
  state.txBusy = !!busy;
  document.querySelectorAll('[data-cmd="commitTx"],[data-cmd="rollbackTx"],[data-cmd="tx:auto"],[data-cmd="tx:manual"],[data-cmd="tx:ro"]').forEach(function (el) { el.disabled = !!busy; });
}
/* 提交/回滚 reject 可能是后端返回错误（会话已移除），也可能是 IPC 传输层失败（会话可能仍存活）；
   tx_rollback 幂等，best-effort 再调一次兜底后再清 txSession，避免泄漏。 */
function bestEffortTxRollback(sid, done) {
  var p = null;
  try { p = TAURI.invoke('tx_rollback', { sessionId: sid }); } catch (x) { p = null; }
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
  if (REAL_MODE) {
    if (state.txBusy) return;
    if (state.running) { WB.toast('语句正在执行，请先停止或等待完成再提交', 'warning', 2400); return; }
    if (!tab.txSession) { WB.toast('没有进行中的手动事务', 'info'); return; }
    var sid = tab.txSession;
    setTxBusy(true);
    setBand('warning', '正在提交…', ['COMMIT'], true);
    TAURI.invoke('tx_commit', { sessionId: sid }).then(function () {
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
  if (REAL_MODE) {
    if (state.txBusy) return;
    if (state.running) { WB.toast('语句正在执行，请先停止或等待完成再回滚', 'warning', 2400); return; }
    if (!tab.txSession) { WB.toast('没有可回滚的事务', 'info'); return; }
    var sid = tab.txSession;
    setTxBusy(true);
    setBand('warning', '正在回滚…', ['ROLLBACK'], true);
    TAURI.invoke('tx_rollback', { sessionId: sid }).then(function () {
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

/* ============ 执行引擎（前端模拟） ============ */
var runTimer = null;
/* 新建库/新建表或数据源模态打开（含 DDL 在途）时，全局快捷键与 runQuery 一律不触发后台控制台 SQL */
function anyModalOpen() {
  var ds = document.getElementById('dsMask'), dm = document.getElementById('ddlMask'), am = document.getElementById('alterMask');
  return !!((ds && ds.classList.contains('is-open')) || (dm && dm.classList.contains('is-open')) || (am && am.classList.contains('is-open')) || (typeof ddl !== 'undefined' && ddl && ddl.submitting));
}
function runQuery() {
  if (anyModalOpen()) return;
  if (!requireConsoleTab()) return;
  if (state.running) return;
  if (!activeTab()) { WB.toast('没有控制台，先新建查询控制台', 'info'); return; }
  var target = getRunSql();
  if (!target) { if (!getRunSql._toasted) WB.toast('当前没有可执行的 SQL 语句', 'info', 2400); return; }
  execConsoleSql(target, false);
}
/* Explain 工具栏/菜单/命令面板：对选中/光标语句生成 EXPLAIN（不改写整段编辑器全文）。
   R2：一次只允许一条可执行语句；多语句选区（如 SELECT + UPDATE）直接拒绝、绝不 invoke。 */
function explainQuery() {
  if (anyModalOpen()) return;
  if (!requireConsoleTab()) return;
  if (state.running) return;
  if (!activeTab()) { WB.toast('没有控制台，先新建查询控制台', 'info'); return; }
  var target = getRunSql();
  if (!target) { if (!getRunSql._toasted) WB.toast('当前没有可执行的 SQL 语句', 'info', 2400); return; }
  var stmts = splitSqlStatements(target);
  if (stmts.length > 1) { WB.toast('解释执行计划一次只能执行一条语句', 'info', 2800); return; }
  if (!stmts.length) { WB.toast('当前没有可执行的 SQL 语句', 'info', 2400); return; }
  var info = firstSqlKeyword(stmts[0].text);
  var one = (info.ok && info.kw === 'EXPLAIN') ? stmts[0].text : 'EXPLAIN\n' + stmts[0].text;
  execConsoleSql(one, true);
}
/* runQuery 与 explainQuery 共用：按真实/模拟模式分流；R6 历史只在真正执行前记录（校验通过后）。 */
function execConsoleSql(sql, explain) {
  if (REAL_MODE) { runReal(sql, explain === true); return; }
  var simStmts = splitSqlStatements(sql);
  if (!simStmts.length) { WB.toast('当前没有可执行的 SQL 语句', 'info', 2400); return; }
  /* 模拟只读拒绝是前端校验：整批不执行也不记历史 */
  var roRejected = state.tx === 'ro' && simStmts.some(function (st) {
    var inf = firstSqlKeyword(st.text);
    return inf.ok && SIM_RO_WRITE_KW.indexOf(inf.kw) >= 0;
  });
  if (!roRejected) recordQueryHistory(sql);
  state.running = true;
  btnRun.classList.add('is-running');
  btnRun.disabled = true;
  btnStop.disabled = false;
  setBand('warning', '正在执行…', ['等待结果'], true);
  paneOut.innerHTML = '';
  runTimer = setTimeout(function () { finishRun(sql); }, 220);
}

function stopRunUI() {
  state.running = false;
  if (runTimer) { clearTimeout(runTimer); runTimer = null; }
  btnRun.classList.remove('is-running');
  btnRun.disabled = false;
  btnStop.disabled = true;
}

function extractTable(code) {
  var m = code.match(/FROM\s+`?(\w+)`?\s*\.\s*`?(\w+)`?/i);
  if (m) return m[2].toLowerCase();
  m = code.match(/FROM\s+`?(\w+)`?/i);
  return m ? m[1].toLowerCase() : null;
}

/* R1：模拟模式也逐条执行——每条 SELECT 生成 dataset 进入 results（多结果页签），DML 累加 affected；不把整段多条 SQL 当作一条误报 */
var SIM_RO_WRITE_KW = ['INSERT', 'UPDATE', 'DELETE', 'DROP', 'TRUNCATE', 'ALTER', 'CREATE', 'REPLACE'];
var SIM_DML_KW = { INSERT: 1, UPDATE: 1, DELETE: 1, REPLACE: 1 };
function simCodeOf(text) {
  return String(text || '').replace(/--[^\n]*/g, ' ').replace(/\/\*[\s\S]*?\*\//g, ' ').replace(/^[ \t]*#[^\n]*/gm, ' ').trim();
}
/* R12：模拟结果使用独立数据集副本（列浅拷贝 + 行数组复制），避免多个结果页签或 DS_* 单例共享内存（undoStack 以 ds 身份回滚会串页签） */
function cloneSimDataset(ds) {
  return {
    name: ds.name,
    cols: (ds.cols || []).map(function (c) { return Object.assign({}, c); }),
    rows: (ds.rows || []).map(function (r) { return r.slice(); })
  };
}
/* 单条语句模拟：返回 { ok, kind, outs, band, check, toast, notify, dataset?, rows?, ms?, slow?, affected? } */
function simStatement(text, now, tab) {
  var info = firstSqlKeyword(String(text || ''));
  var kw = info.ok ? info.kw : '';
  var code = simCodeOf(text);
  var lower = code.toLowerCase();
  var txName = TX_LABEL[state.tx];
  if (state.tx === 'ro' && info.ok && SIM_RO_WRITE_KW.indexOf(kw) >= 0) {
    return {
      ok: false,
      outs: [['ERROR 1290 (HY000): The MySQL server is running with the --read-only option so it cannot execute this statement', 'msg-err']],
      band: ['danger', '执行失败', ['ERROR 1290', 'Tx: 只读模式禁止写入']],
      check: ['err', '存在语法或执行错误'],
      toast: ['只读模式拒绝写入 · ERROR 1290', 'danger', 3000],
      notify: ['err', '只读模式拒绝写入', 'ERROR 1290 (HY000) · ' + tab + ' · 请将 Tx 切换为「自动」或「手动」']
    };
  }
  if (SIM_DML_KW[kw]) {
    var affected = 1, dmlMs = 12;
    return {
      ok: true, kind: 'dml', label: kw, affected: affected, ms: dmlMs,
      outs: [['[' + now + '] ' + kw + ' · 影响 ' + affected + ' 行 · ' + dmlMs + ' ms', 'msg-ok']],
      band: ['success', '已执行', ['影响 ' + affected + ' 行', dmlMs + ' ms']],
      check: ['ok', '未检测到语法问题'],
      toast: ['执行完成 · 影响 ' + affected + ' 行 · ' + dmlMs + ' ms', 'success'],
      notify: ['ok', tab + ' 已执行', kw + ' · 影响 ' + affected + ' 行 · ' + dmlMs + ' ms · ' + tab]
    };
  }
  if (kw === 'EXPLAIN' || /^explain\b/i.test(lower)) {
    return {
      ok: true, kind: 'explain', ms: 1.8,
      outs: [['[' + now + '] EXPLAIN FORMAT=TREE 完成 · 1.8 ms · 未执行数据修改', 'msg-ok']],
      band: ['success', '计划已生成', ['扫描 1,284,920 行（预估）', '1.8 ms', '无写入']],
      check: ['ok', '未检测到语法问题'],
      toast: ['执行计划已生成', 'success'],
      notify: ['info', '执行计划已生成', 'EXPLAIN FORMAT=TREE · 1.8 ms · 无写入 · ' + tab]
    };
  }
  if (lower.indexOf('show table status') >= 0 || lower.indexOf('information_schema') >= 0) {
    return {
      ok: true, kind: 'select', dataset: cloneSimDataset(DS_TABLE_STATUS), rows: DS_TABLE_STATUS.rows.length, ms: 18,
      outs: [['[' + now + '] SHOW TABLE STATUS · 6 行 · 18 ms', 'msg-ok']],
      band: ['success', '已执行', ['6 行', '18 ms', '事务：' + txName]],
      check: ['ok', '未检测到语法问题'],
      toast: ['查询完成 · 返回 6 行', 'success'],
      notify: ['ok', tab + ' 已执行', 'SHOW TABLE STATUS · 6 行 · 18 ms · ' + tab]
    };
  }
  if (!/\bFROM\b/i.test(code)) {
    return {
      ok: false,
      outs: [["ERROR 1064 (42000): You have an error in your SQL syntax; check the manual near ';' — 缺少 FROM 子句", 'msg-err']],
      band: ['danger', '语法错误', ['ERROR 1064', '缺乏 FROM 子句']],
      check: ['err', '存在语法或执行错误'],
      toast: ['ERROR 1064 · 语法错误', 'danger'],
      notify: ['err', '语法错误 ERROR 1064', tab + ' · 缺少 FROM 子句 · 检查语句结尾']
    };
  }
  var tbl = extractTable(code);
  if (!tbl || TABLES.indexOf(tbl) < 0) {
    return {
      ok: false,
      outs: [
        ["ERROR 1146 (42S02): Table 'hs_test." + tbl + "' doesn't exist", 'msg-err'],
        ['LINE 1: ... FROM hs_test.' + tbl + ' ... —— 请从左侧「数据库资源管理器」选择已存在的表', 'msg-err']
      ],
      band: ['danger', '执行失败', ['ERROR 1146', "Table 'hs_test." + tbl + "' doesn't exist"]],
      check: ['err', '存在语法或执行错误'],
      toast: ['ERROR 1146 · 表 "' + tbl + '" 不存在', 'danger', 3200],
      notify: ['err', '执行失败 ERROR 1146', "Table 'hs_test." + tbl + "' doesn't exist · 左侧资源管理器中共有 49 张表"]
    };
  }
  if (tbl === 'crm_calendar') {
    if (/group\s+by|now\s*\(|count\s*\(|date_trunc/i.test(code)) {
      return {
        ok: true, kind: 'select', dataset: cloneSimDataset(DS_CALENDAR), rows: DS_CALENDAR.rows.length, ms: 1842, slow: true,
        outs: [['[' + now + '] 聚合查询完成 · 1,842 ms · 触发全表扫描警告', 'msg-warn']],
        band: ['warning', '慢查询', ['1,284,920 行扫描', '1,842 ms', '建议：为 start_time 建索引']],
        check: ['warn', '存在性能提示'],
        toast: ['执行完成，但触发慢查询告警', 'warning', 3200],
        notify: ['warn', '建议：为 start_time 建立索引', '慢查询 1,842 ms · 全表扫描 1,284,920 行 · crm_calendar.start_time']
      };
    }
    return {
      ok: true, kind: 'select', dataset: cloneSimDataset(DS_CALENDAR), rows: DS_CALENDAR.rows.length, ms: 42,
      outs: [['[' + now + '] SELECT 128 · 42 ms · ' + txName + ' 完成', 'msg-ok']],
      band: ['success', '已执行', ['128 行', '42 ms', '事务：' + txName]],
      check: ['ok', '未检测到语法问题'],
      toast: ['查询完成 · 返回 128 行', 'success'],
      notify: ['ok', tab + ' 已执行', 'SELECT 128 · 42 ms · 事务：' + txName]
    };
  }
  return {
    ok: true, kind: 'select', dataset: cloneSimDataset(DS_PREVIEW), rows: DS_PREVIEW.rows.length, ms: 24,
    outs: [['[' + now + '] SELECT 6 · 24 ms · ' + txName + ' 完成', 'msg-ok']],
    band: ['success', '已执行', ['6 行（预览）', '24 ms', '事务：' + txName]],
    check: ['ok', '未检测到语法问题'],
    toast: ['查询完成 · 返回 6 行（预览）', 'success'],
    notify: ['ok', tab + ' 已执行', 'hs_test.' + tbl + ' · 6 行（预览）· 24 ms']
  };
}
function finishRun(sql) {
  var now = timeStr();
  var compressed = sql.replace(/\s+/g, ' ').trim();
  var echo = '[' + now + '] ' + tabText(activeTab()) + ' ▸ ' + (compressed.length > 88 ? compressed.slice(0, 88) + '…' : compressed);
  outLine(echo);
  var tab = tabText(activeTab());
  var stmts = splitSqlStatements(sql);
  if (!stmts.length) {
    setBand('warning', '空查询', ['没有可执行的 SQL'], true);
    setCheck('warn', '存在性能提示');
    WB.toast('编辑器为空', 'warning');
    stopRunUI();
    return;
  }
  /* R8：只有整批仅 1 条可执行语句且首词为 EXPLAIN 才走计划分支；多语句批次逐条模拟，不让某条 EXPLAIN 吞掉其他结果/DML 汇总 */
  var onlyExplain = stmts.length === 1 && isExplainSql(sql);
  var results = [], totalMs = 0, totalRows = 0, affected = 0, hasDml = false, hasSlow = false;
  var notes = [];
  var single = stmts.length === 1 ? null : undefined;
  var fail = null;
  for (var i = 0; i < stmts.length; i++) {
    var r = simStatement(stmts[i].text, now, tab);
    if (!r.ok) { fail = r; break; }
    for (var oi = 0; oi < r.outs.length; oi++) outLine(r.outs[oi][0], r.outs[oi][1]);
    if (r.notify) notes.push(r.notify);
    if (single === null) single = r;
    totalMs += r.ms || 0;
    if (r.kind === 'explain') { continue; }
    if (r.kind === 'dml') { hasDml = true; affected += r.affected || 0; continue; }
    totalRows += r.rows || 0;
    if (r.slow) hasSlow = true;
    results.push({ dataset: r.dataset, label: '结果 ' + (results.length + 1), stmtIndex: i });
  }
  if (fail) {
    /* R7：失败路径清空旧结果页签，避免错误 band 下仍可查看/导出旧结果 */
    clearResults();
    for (var fi = 0; fi < fail.outs.length; fi++) outLine(fail.outs[fi][0], fail.outs[fi][1]);
    setBand(fail.band[0], fail.band[1], fail.band[2]);
    setCheck(fail.check[0], fail.check[1]);
    showPane('out');
    if (fail.toast) WB.toast(fail.toast[0], fail.toast[1], fail.toast[2]);
    if (fail.notify) notify(fail.notify[0], fail.notify[1], fail.notify[2]);
    stopRunUI();
    return;
  }
  if (onlyExplain) {
    /* R7：模拟 EXPLAIN 清空旧结果并切到执行计划 */
    clearResults();
    renderPlan();
    showPane('plan');
    var ex = single && single.kind === 'explain' ? single : null;
    var exBand = ex ? ex.band : ['success', '计划已生成', ['扫描 1,284,920 行（预估）', '1.8 ms', '无写入']];
    var exToast = ex ? ex.toast : ['执行计划已生成', 'success'];
    setBand(exBand[0], exBand[1], exBand[2]);
    setCheck(ex ? ex.check[0] : 'ok', ex ? ex.check[1] : '未检测到语法问题');
    WB.toast(exToast[0], exToast[1]);
    for (var ni = 0; ni < notes.length; ni++) notify(notes[ni][0], notes[ni][1], notes[ni][2]);
    stopRunUI();
    return;
  }
  setResults(results);
  if (results.length) showPane('grid'); else showPane('out');
  for (var nj = 0; nj < notes.length; nj++) notify(notes[nj][0], notes[nj][1], notes[nj][2]);
  if (single) {
    /* 单条语句沿用原有模拟语义带/提示文案（慢查询告警、事务标签、预览行数等） */
    setBand(single.band[0], single.band[1], single.band[2]);
    setCheck(single.check[0], single.check[1]);
    WB.toast(single.toast[0], single.toast[1], single.toast[2]);
  } else {
    var segs = [];
    if (results.length) segs.push(totalRows + ' 行');
    if (hasDml) segs.push('影响 ' + affected + ' 行');
    segs.push(totalMs + ' ms');
    if (hasSlow) {
      segs.push('建议：为 start_time 建索引');
      setBand('warning', '慢查询', segs);
      setCheck('warn', '存在性能提示');
      WB.toast('执行完成，但触发慢查询告警', 'warning', 3200);
    } else {
      setBand('success', '已执行', segs);
      setCheck('ok', '未检测到语法问题');
      var toastSegs = [];
      if (results.length > 1) toastSegs.push(results.length + ' 个结果');
      if (results.length) toastSegs.push(totalRows + ' 行');
      if (hasDml) toastSegs.push('影响 ' + affected + ' 行');
      toastSegs.push(totalMs + ' ms');
      WB.toast('执行完成 · ' + toastSegs.join(' · '), 'success');
    }
  }
  stopRunUI();
}

function stopQuery() {
  if (!requireConsoleTab()) return;
  if (!state.running) { WB.toast('当前没有正在执行的语句', 'info'); return; }
  if (REAL_MODE) {
    if (state.cancelling) return;
    state.cancelling = true;
    setBand('warning', '正在停止…', ['发送取消请求'], true);
    var en = state.runConn || activeConn(); /* 以发起执行时的连接为准（切换 tab 后仍能停对查询） */
    if (!en) { state.cancelling = false; stopRunUI(); return; }
    TAURI.invoke('cancel_query', { host: en.host, port: en.port, user: en.user, password: en.password }).catch(function (e) {
      if (!state.cancelling) return;
      state.cancelling = false;
      setBand('warning', '正在执行…', ['等待结果'], true);
      WB.toast('停止失败：' + String(e), 'danger', 4200);
    });
    return;
  }
  stopRunUI();
  setBand('warning', '已停止', ['用户中断'], true);
  outLine('[' + timeStr() + '] 执行已被用户停止', 'msg-warn');
  WB.toast('已停止执行', 'warning');
}

/* ============ 真实执行（Tauri run_query，REAL_MODE 专用） ============ */
function realColKind(ty) {
  var t = String(ty || '').toUpperCase();
  if (/DATE|TIME/.test(t)) return 'date';
  if (/INT|DECIMAL|FLOAT|DOUBLE|REAL|NUMERIC|BOOL|BIT|SERIAL|YEAR/.test(t)) return 'num';
  return 'text';
}

function selDbInfo() {
  /* 树选中节点向上找：最近 schema 层 = 库名，最近 ds 层 = 数据源 id */
  var path = null;
  (function walk(nodes, acc) {
    if (path) return;
    for (var i = 0; i < nodes.length; i++) {
      acc.push(nodes[i]);
      if (nodes[i].id === state.selectedId) { path = acc.slice(); return; }
      if (nodes[i].children) walk(nodes[i].children, acc);
      acc.pop();
    }
  })(TREE, []);
  var db = null, dsId = null;
  (path || []).forEach(function (m) {
    if (m.kind === 'schema') db = m.schema;
    if (m.kind === 'ds') dsId = String(m.id).replace(/^rds-/, '');
  });
  return { db: db, dsId: dsId };
}
function findDsEntry() {
  /* 连接来源：树选中节点向上找 ds 层 → 对应 dsList 条目；无选中 → 第一个条目 */
  var info = selDbInfo();
  var entry = info.dsId ? dsList.filter(function (x) { return x.id === info.dsId; })[0] : null;
  return entry || dsList[0] || null;
}
function activeConn() {
  /* 当前控制台所用连接：tab 绑定的数据源 → 退回树选中/第一条 */
  var tab = activeTab();
  var en = (tab && tab.dsId) ? dsList.filter(function (x) { return x.id === tab.dsId; })[0] : null;
  return en || findDsEntry();
}

function stmtLabel(s) { return s.kind === 'select' ? 'SELECT' : 'DML'; }
function stmtSummary(s) {
  return s.kind === 'select'
    ? s.rows.length + ' 行' + (s.truncated ? '（已截断）' : '')
    : '影响 ' + (s.affected == null ? 0 : s.affected) + ' 行';
}

/* R4：后端事务会话不存在/已失效（连接断开或事务结束）→ 前端清该控制台会话；普通 SQL 错误保持会话 */
function isTxSessionGone(msg) {
  var s = String(msg || '');
  return s.indexOf('事务会话不存在或已关闭') >= 0 || s.indexOf('事务会话已失效') >= 0;
}

function runReal(sql, explainOpt) {
  var tab = activeTab();
  if (!isConsoleTab(tab)) return;
  /* 空 SQL 在 state.running / tx_open 之前拦下，避免手动模式先开会话留下空事务 */
  if (sql === null || sql === undefined || !trimSQL(sql)) { WB.toast('没有可执行的 SQL', 'warning', 2400); return; }
  var realStmts = splitSqlStatements(sql);
  if (!realStmts.length) { WB.toast('没有可执行的 SQL', 'warning', 2400); return; }
  if (state.txBusy) { WB.toast('事务操作进行中，请稍候', 'info', 2200); return; }
  var en = activeConn();
  var defDb = (tab && tab.db) ? tab.db : (en ? (en.default_db || '') : '');
  if (!en) {
    setBand('warning', '未连接', ['尚无数据源'], true);
    setCheck('warn', '请先创建数据源');
    WB.toast('请先新建数据源：左上角 ＋ → 数据源 → MySQL', 'danger', 4200);
    return;
  }
  var txMode = tab.tx || 'auto';
  /* R3/R8：显式 explain 标志（Explain 按钮单条）或普通 Run 仅整批单条 EXPLAIN 才走计划；多语句批次按普通结果/汇总 */
  var explain = explainOpt === true || (realStmts.length === 1 && isExplainSql(sql));
  var connArgs = { host: en.host, port: en.port, user: en.user, password: en.password, defaultDb: defDb };
  /* R6：所有前置校验（空/无可执行/txBusy/无数据源）通过，确实要 invoke 之前才记历史 */
  recordQueryHistory(sql);
  state.running = true;
  state.cancelling = false;
  state.runConn = { host: en.host, port: en.port, user: en.user, password: en.password };
  btnRun.classList.add('is-running');
  btnRun.disabled = true;
  btnStop.disabled = false;
  setBand('warning', '正在执行…', ['等待结果'], true);
  paneOut.innerHTML = '';
  var p, txAborted = false, txSid = null;
  var startDb = String(tab.db || ''), startDsId = String(tab.dsId == null ? '' : tab.dsId);
  if (txMode === 'manual') {
    /* 手动事务：本 tab 没有会话先 tx_open，再在会话连接上 tx_query；语句失败会话保持 */
    if (tab.txSession) {
      txSid = tab.txSession;
      p = TAURI.invoke('tx_query', { sessionId: tab.txSession, sql: sql });
    } else {
      /* 等启动时的遗留事务清理结束后再开新会话，避免旧页面刷新残留的行锁挡住 tx_open */
      p = txResetGate.then(function () { return TAURI.invoke('tx_open', connArgs); }).then(function (sid) {
        /* resolve 时复核：发起 tab 仍在、仍为手动模式、未被取消、库/schema 绑定未变（R2）；否则立即 best-effort 回滚丢弃会话 */
        if (state.tabs.indexOf(tab) < 0 || tab.tx !== 'manual' || state.cancelling ||
            String(tab.db || '') !== startDb || String(tab.dsId == null ? '' : tab.dsId) !== startDsId) {
          txAborted = true;
          try { TAURI.invoke('tx_rollback', { sessionId: sid }).catch(function () {}); } catch (x) { /* ignore */ }
          return [];
        }
        tab.txSession = sid;
        txSid = sid;
        updateSbTx();
        return TAURI.invoke('tx_query', { sessionId: sid, sql: sql });
      });
    }
  } else if (txMode === 'ro') {
    p = TAURI.invoke('run_readonly_query', Object.assign({ sql: sql }, connArgs));
  } else {
    p = TAURI.invoke('run_query', Object.assign({ sql: sql }, connArgs));
  }
  p.then(function (stmts) {
    if (state.cancelling) { realStopped(); return; }
    if (txAborted) { if (activeTab() === tab) clearResults(); updateSbTx(); return; } /* tx_open 返回后会话已回滚丢弃：不渲染“已执行”假成功，清旧结果 */
    if (activeTab() !== tab) { updateSbTx(); return; } /* 发起 tab 已不是当前页：不把结果画到别的页签 */
    renderRealResults(stmts || [], explain);
  }).catch(function (e) {
    var msg = String(e);
    /* R4：仅 tx_query 报会话不存在/已失效时清该 tab 的会话；普通 SQL 错误保留会话 */
    if (txSid && tab.txSession === txSid && isTxSessionGone(msg)) {
      tab.txSession = null;
      updateSbTx();
      notify('warn', '事务会话已失效', tabText(tab) + ' · 已退出该控制台的手动事务，请重新执行');
    }
    if (state.cancelling) { realStopped(); return; }
    if (activeTab() !== tab) { notify('err', '查询失败', tabText(tab) + ' · ' + msg.split('\n')[0]); return; }
    runRealFail(msg);
  }).finally(function () { state.cancelling = false; state.runConn = null; stopRunUI(); updateSbTx(); });
}

function realStopped() {
  clearResults();
  showPane('out');
  setBand('warning', '已停止', ['用户中断'], true);
  outLine('[' + timeStr() + '] 执行已被用户停止', 'msg-warn');
  WB.toast('已停止执行', 'warning');
  notify('warn', '执行已停止', tabText(activeTab()) + ' · 用户中断');
}

/* 真实 EXPLAIN 结果（MySQL 经典 12 列 / JSON 单列）→ 执行计划面板里的只读表 */
function renderRealPlan(res) {
  var cols = res.columns || [], rows = res.rows || [];
  var h = '<table class="result-table"><thead><tr>';
  cols.forEach(function (c) { h += '<th title="' + esc(c.ty || '') + '">' + esc(c.name) + '</th>'; });
  h += '</tr></thead><tbody>';
  rows.forEach(function (row) {
    h += '<tr>';
    row.forEach(function (v) { h += '<td>' + (v === null ? '<i class="nullcell">NULL</i>' : esc(v)) + '</td>'; });
    h += '</tr>';
  });
  h += '</tbody></table>';
  panePlan.innerHTML = h;
}

function renderRealResults(stmts, explain) {
  var totalMs = 0, rows = 0, affected = 0, lastSelect = null, hasDml = false, results = [];
  stmts.forEach(function (s, i) {
    totalMs += s.ms || 0;
    outLine('[' + timeStr() + '] ' + (i + 1) + '. ' + (explain ? 'EXPLAIN' : stmtLabel(s)) + ' · ' + stmtSummary(s) + ' · ' + (s.ms || 0) + ' ms', 'msg-ok');
    if (s.kind === 'select') {
      rows += s.rows.length; lastSelect = s;
      /* 每个 SELECT（按语句顺序）建一个结果集；DML 不建页签，只进输出/band；EXPLAIN 仅进执行计划 */
      if (!explain) {
        results.push({
          dataset: {
            name: 'result',
            cols: (s.columns || []).map(function (c) { return { name: c.name, type: c.ty, kind: realColKind(c.ty) }; }),
            rows: s.rows || []
          },
          label: '结果 ' + (results.length + 1),
          stmtIndex: i
        });
      }
    } else { hasDml = true; affected += s.affected || 0; }
  });
  /* 每次新执行替换全部旧结果页签（setResults 缺省激活最后一个 SELECT） */
  setResults(results);
  if (explain && lastSelect) {
    renderRealPlan(lastSelect); showPane('plan');
  } else if (results.length) {
    showPane('grid');
  } else {
    showPane('out');
  }
  if (explain && lastSelect) {
    setBand('success', '计划已生成', ['EXPLAIN · ' + rows + ' 行', totalMs + ' ms']);
    setCheck('ok', '未检测到语法问题');
    WB.toast('执行计划已生成', 'success');
    notify('info', '执行计划已生成', 'EXPLAIN · ' + rows + ' 行 · ' + totalMs + ' ms · ' + tabText(activeTab()));
    return;
  }
  var segs = [];
  if (results.length) segs.push(rows + ' 行');
  if (hasDml) segs.push('影响 ' + affected + ' 行');
  segs.push(totalMs + ' ms');
  setBand('success', '已执行', segs);
  setCheck('ok', '未检测到语法问题');
  var toastSegs = [];
  if (results.length > 1) toastSegs.push(results.length + ' 个结果');
  if (results.length) toastSegs.push(rows + ' 行');
  if (hasDml) toastSegs.push('影响 ' + affected + ' 行');
  toastSegs.push(totalMs + ' ms');
  WB.toast('执行完成 · ' + toastSegs.join(' · '), 'success');
}

function runRealFail(msg) {
  clearResults();
  var first = msg.split('\n')[0] || msg;
  if (first.length > 120) first = first.slice(0, 120) + '…';
  setBand('danger', '执行失败', [first]);
  setCheck('err', '存在语法或执行错误');
  outLine('[' + timeStr() + '] ERROR · ' + msg, 'msg-err');
  showPane('out');
  WB.toast('执行失败：' + first, 'danger', 4200);
  notify('err', '执行失败', first);
}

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
  if (!silent) WB.toast('目标 schema：' + v, 'info');
}
/* 真实模式：schema 下拉动态填真实库（纯库名，不带表数） */
function renderSchemaMenu() {
  var menu = $('schemaMenu');
  if (!menu || !REAL_MODE) return;
  var tab = activeTab();
  var dsId = tab && tab.dsId ? String(tab.dsId) : (dsList[0] ? dsList[0].id : null);
  var node = null;
  TREE.forEach(function (n) { if (n.kind === 'ds' && String(n.id).replace(/^rds-/, '') === String(dsId)) node = n; });
  var dbs = node && node.children ? node.children.map(function (n) { return n.schema; }) : [];
  menu.innerHTML = dbs.length
    ? dbs.map(function (d) {
      return '<button class="wb-mi wb-mi-check" data-cmd="schema:' + esc(d) + '" role="menuitemradio" aria-checked="' + (state.schema === d) + '"><span class="wb-mi-check-slot"><svg class="ic ic-md"><use href="#i-check"/></svg></span><span>' + esc(d) + '</span></button>';
    }).join('')
    : '<div class="wb-grp">未连接数据源</div>';
}
function applySchemaBinding(v) {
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
      TREE.forEach(function (n) {
        if (n.kind === 'ds' && (n.children || []).some(function (c) { return c.schema === v; })) t.dsId = String(n.id).replace(/^rds-/, '');
      });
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
  state.expanded.add('ds-mysql');
  state.selectedId = 'ds-mysql';
  renderTree();
  scrollSelIntoView(true);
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
  var ref = node.schema ? '`' + node.schema + '`.`' + node.label + '`' : '`' + node.label + '`';
  if (navigator.clipboard && navigator.clipboard.writeText) {
    navigator.clipboard.writeText(ref).then(function () { WB.toast('已复制 ' + ref, 'success'); },
      function () { WB.toast('引用：' + ref, 'info', 1800); });
  } else {
    WB.toast('引用：' + ref, 'info', 1800);
  }
}

function insertDDL() {
  var node = nodeById[state.selectedId];
  if (!node || node.kind !== 'table') { WB.toast('请先在左侧资源管理器中选择一张表', 'info'); return; }
  if (!isConsoleTab(activeTab())) { WB.toast('请在控制台中插入 DDL；表数据页签可直接用 DDL 按钮查看建表语句', 'info', 2800); return; }
  insertAtCursor('\nSHOW CREATE TABLE `' + node.schema + '`.`' + node.label + '`;');
  markDirty();
  WB.toast('已插入 SHOW CREATE TABLE `' + node.schema + '`.`' + node.label + '`', 'success');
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
  WB.toast(state.hideEmpty ? '已隐藏空 schema（0/n）' : '已显示全部 schema', 'info', 1800);
}

function refreshData() {
  if (!REAL_MODE) { WB.toast('数据源已刷新 · 3 个在线 · 42 ms', 'success'); return; }
  var sel = state.selectedId ? nodeById[state.selectedId] : null;
  if (sel && (sel.kind === 'ds' || sel.kind === 'schema' || sel.kind === 'table')) { refreshNode(sel); return; }
  var dsNodes = TREE.filter(function (n) { return n.kind === 'ds'; });
  if (!dsNodes.length) { WB.toast('尚无数据源，先在左上角 ＋ 新建连接', 'info'); return; }
  var left = dsNodes.length;
  dsNodes.forEach(function (n) { refreshNode(n, function () { if (--left === 0) WB.toast('已刷新全部数据源', 'success'); }); });
}

function execCommand(id, el) {
  if (id.indexOf('setTheme:') === 0) { setTheme(id.slice(9)); return; }
  if (id.indexOf('setDensity:') === 0) { setDensity(id.slice(11)); return; }
  if (id.indexOf('schema:') === 0 && REAL_MODE) { applySchemaBinding(id.slice(7)); return; }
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
    case 'schema:hs_test': setSchema('hs_test'); break;
    case 'schema:hs_crm': setSchema('hs_crm'); break;
    case 'schema:dd_openauthdb': setSchema('dd_openauthdb'); break;
    case 'cycleTheme': cycleTheme(); break;
    case 'about': WB.toast('Datum Design System v1.1 · New UI 工作台外壳', 'info', 2600); break;
    case 'openDsDialog': if (WB.openDsDialog) WB.openDsDialog(el ? el.dataset.variant : 'MySQL'); break;
    default: WB.toast('未知命令：' + id, 'warning');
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
  { id: 'explain', cat: '查询', icon: 'i-run-config', label: '解释执行计划 EXPLAIN（选中/当前语句）', cmd: 'explainQuery' },
  { id: 'format', cat: '查询', icon: 'i-format', label: '格式化 SQL', cmd: 'formatSQL' },
  { id: 'commit', cat: '事务', icon: 'i-check-square', label: '提交事务 COMMIT', cmd: 'commitTx' },
  { id: 'rollback', cat: '事务', icon: 'i-rollback', label: '回滚事务 ROLLBACK', cmd: 'rollbackTx' },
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

/* ============ 工作台会话恢复（localStorage；只存页签/草稿/表查询条件/外观，不存密码、未提交编辑或事务会话） ============ */
var SESSION_KEY = 'datum_workbench_session', SESSION_VER = 1, SESSION_MAX_TABS = 24, SESSION_SAVE_MS = 250, SESSION_PAGE_SIZES = [50, 100, 200, 500];
var sessionReady = false, sessionHydrating = false, sessionPending = false, sessionTimer = 0, sessionDroppedWarned = false, sessionSavedDropped = 0;

/* 列筛选只接受 列名 → (字符串|null)[]；原型置空，列名可为 __proto__ 等保留字 */
function sessionColFilters(raw) {
  var cf = Object.create(null), n = 0;
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return cf;
  Object.keys(raw).forEach(function (name) {
    var arr = raw[name];
    if (n >= 40 || !Array.isArray(arr)) return;
    var vals = [];
    for (var i = 0; i < arr.length && i < 500; i++) if (arr[i] === null || typeof arr[i] === 'string') vals.push(arr[i]);
    if (vals.length) { cf[name] = vals; n++; }
  });
  return cf;
}

/* 读并校验本地快照：损坏/缺失/版本不符一律当作无会话，回退默认启动；返回原始快照或 null */
function restoreSession() {
  var saved = null;
  try {
    var raw = window.localStorage ? window.localStorage.getItem(SESSION_KEY) : null;
    saved = raw ? JSON.parse(raw) : null;
  } catch (e) { saved = null; }
  if (!saved || typeof saved !== 'object' || saved.v !== SESSION_VER) return null;
  if (typeof saved.theme === 'string' && Object.prototype.hasOwnProperty.call(THEME_LABEL, saved.theme)) setTheme(saved.theme, true);
  if (typeof saved.density === 'string' && Object.prototype.hasOwnProperty.call(DENSITY_LABEL, saved.density)) setDensity(saved.density, true);
  if (typeof saved.schema === 'string' && saved.schema) setSchema(saved.schema, true);
  var list = Array.isArray(saved.tabs) ? saved.tabs.slice(0, SESSION_MAX_TABS) : [];
  var wantActive = (typeof saved.active === 'number' && isFinite(saved.active)) ? Math.floor(saved.active) : 0;
  var tabs = [], active = 0, activeMatched = false, maxSeq = 0, unnamed = [];
  list.forEach(function (x, idx) {
    if (!x || typeof x !== 'object') return;
    var t = null;
    if (x.kind === 'console') {
      t = { kind: 'console', name: (typeof x.name === 'string' && x.name) ? x.name : '', sql: typeof x.sql === 'string' ? x.sql : '', dirty: false,
        db: typeof x.db === 'string' ? x.db : '', dsId: typeof x.dsId === 'string' ? x.dsId : '', tx: 'auto', txSession: null };
      if (!t.name) unnamed.push(t);
      var m = /^console_(\d+)$/.exec(t.name);
      if (m) maxSeq = Math.max(maxSeq, Number(m[1]));
    } else if (x.kind === 'table' && REAL_MODE && typeof x.table === 'string' && x.table && typeof x.db === 'string' && x.db) {
      var tv = newTableState();
      var lim = Number(x.limit);
      tv.limit = SESSION_PAGE_SIZES.indexOf(lim) >= 0 ? lim : 50;
      tv.offset = (typeof x.offset === 'number' && isFinite(x.offset) && x.offset > 0) ? Math.floor(x.offset) : 0;
      tv.whereExpr = typeof x.whereExpr === 'string' ? x.whereExpr : '';
      tv.orderExpr = typeof x.orderExpr === 'string' ? x.orderExpr : '';
      tv.colFilters = sessionColFilters(x.colFilters);
      tv.sort = (x.sort && typeof x.sort === 'object' && typeof x.sort.c === 'number' && isFinite(x.sort.c) && x.sort.c >= 0 && (x.sort.dir === 'asc' || x.sort.dir === 'desc'))
        ? { c: Math.floor(x.sort.c), dir: x.sort.dir } : null;
      tv.loading = true; /* 占位：数据源加载完成后重新从数据库取数，不恢复任何行/未提交编辑 */
      /* _host/_port/_user 仅用于在数据源 id 变化后按连接身份找回密码（密码不落 localStorage）；hydrate 后删除 */
      t = { kind: 'table', name: (typeof x.name === 'string' && x.name) ? x.name : x.table, table: x.table, db: x.db,
        dsId: typeof x.dsId === 'string' ? x.dsId : '', conn: null, pendingRestore: true, dirty: false, tbl: tv,
        _host: typeof x.host === 'string' ? x.host : '', _port: x.port, _user: typeof x.user === 'string' ? x.user : '' };
    }
    if (!t) return;
    if (idx === wantActive) { activeMatched = true; active = tabs.length; }
    tabs.push(t);
  });
  unnamed.forEach(function (t) { t.name = 'console_' + (++maxSeq); });
  state.tabs = tabs;
  state.active = activeMatched ? active : Math.max(0, Math.min(state.active, tabs.length - 1));
  var seq = (typeof saved.seq === 'number' && isFinite(saved.seq) && saved.seq >= 0) ? Math.floor(saved.seq) : 0;
  state.seq = Math.max(seq, maxSeq);
  sessionHydrating = tabs.some(function (t) { return !!t.pendingRestore; });
  sessionSavedDropped = (typeof saved.dropped === 'number' && isFinite(saved.dropped) && saved.dropped > 0) ? Math.floor(saved.dropped) : 0;
  return saved;
}

/* 数据源配置就绪后：表页签按 dsId（或 host/port/user）找回连接并重新加载；找不到连接的表页签移除，不伪造数据 */
function hydrateSessionTabs() {
  if (!sessionHydrating) return;
  var changed = false;
  var activeT = state.tabs[state.active] || null;
  var kept = [];
  state.tabs.forEach(function (t) {
    if (!t.pendingRestore) { kept.push(t); return; }
    t.pendingRestore = false;
    var en = t.dsId ? dsList.filter(function (x) { return String(x.id) === String(t.dsId); })[0] : null;
    if (!en && t._host) en = dsList.filter(function (x) { return x.host === t._host && String(x.port) === String(t._port) && x.user === t._user; })[0] || null;
    delete t._host; delete t._port; delete t._user;
    if (!en) { changed = true; return; }
    t.conn = { host: en.host, port: en.port, user: en.user, password: en.password };
    t.dsId = String(en.id);
    kept.push(t);
    loadTableData(t);
  });
  if (changed) {
    state.tabs = kept;
    var ai = activeT ? state.tabs.indexOf(activeT) : -1;
    state.active = ai >= 0 ? ai : Math.max(0, Math.min(state.active, state.tabs.length - 1));
  }
  if (dsList.length) {
    state.tabs.forEach(function (t) {
      if (isConsoleTab(t) && t.dsId && !dsList.some(function (x) { return String(x.id) === String(t.dsId); })) t.dsId = '';
    });
  }
  sessionHydrating = false;
  if (changed) { loadEditor(); renderTabs(); }
  saveSessionNow();
}

function sessionSnapshot() {
  var all = state.tabs, n = all.length, start = 0;
  if (n > SESSION_MAX_TABS) {
    /* 超过上限：保存包含激活页签的连续窗口（约一半在前一半在后），窗口内草稿完整保留，active 存窗口内相对下标 */
    var half = Math.floor(SESSION_MAX_TABS / 2);
    start = Math.min(Math.max(0, state.active - half), n - SESSION_MAX_TABS);
  }
  var win = all.slice(start, start + SESSION_MAX_TABS);
  return {
    v: SESSION_VER, theme: state.theme, density: state.density, schema: state.schema, seq: state.seq,
    active: Math.max(0, Math.min(state.active - start, win.length - 1)), dropped: Math.max(0, n - win.length),
    tabs: win.map(function (t) {
      if (t.kind === 'table') {
        var tv = t.tbl || {};
        return { kind: 'table', name: t.name, table: t.table, db: t.db, dsId: t.dsId || '',
          host: t.conn ? t.conn.host : '', port: t.conn ? t.conn.port : 0, user: t.conn ? t.conn.user : '',
          whereExpr: tv.whereExpr || '', orderExpr: tv.orderExpr || '', colFilters: tv.colFilters || {},
          sort: tv.sort ? { c: tv.sort.c, dir: tv.sort.dir } : null, limit: tv.limit, offset: tv.offset };
      }
      return { kind: 'console', name: t.name, sql: (t.model && t.model.getValue) ? t.model.getValue() : (t.sql || ''), db: t.db || '', dsId: t.dsId || '' };
    })
  };
}

/* 超过上限丢弃部分页签时提示用户（每次越过上限只提示一次；回落到上限内后重置） */
function sessionDropNotice(n) {
  if (n > SESSION_MAX_TABS) {
    if (!sessionDroppedWarned) {
      sessionDroppedWarned = true;
      WB.toast('已打开 ' + n + ' 个页签，超过会话恢复上限 ' + SESSION_MAX_TABS + '：仅保存包含当前页签的 ' + SESSION_MAX_TABS + ' 个，其余 ' + (n - SESSION_MAX_TABS) + ' 个页签及草稿不会保存', 'warning', 5600);
    }
  } else sessionDroppedWarned = false;
}
function saveSessionNow() {
  sessionPending = false;
  if (!sessionReady || sessionHydrating) return;
  try {
    if (window.localStorage) {
      window.localStorage.setItem(SESSION_KEY, JSON.stringify(sessionSnapshot()));
      sessionDropNotice(state.tabs.length);
    }
  } catch (e) { /* 隐私模式/配额满：放弃本次保存，不阻塞工作台 */ }
}
/* 节流：首个变更 250ms 后落盘一次，期间的后续变更合并到同一次读取最新状态 */
function scheduleSaveSession() {
  if (!sessionReady || sessionHydrating) return;
  sessionPending = true;
  if (sessionTimer) return;
  sessionTimer = setTimeout(function () { sessionTimer = 0; if (sessionPending) saveSessionNow(); }, SESSION_SAVE_MS);
}
function flushSession() {
  if (sessionTimer) { clearTimeout(sessionTimer); sessionTimer = 0; }
  if (sessionPending) saveSessionNow();
}
/* 刷新/关闭/切后台时立刻落盘，避免节流窗口内丢失最后一次输入 */
window.addEventListener('pagehide', flushSession);
window.addEventListener('beforeunload', flushSession);
document.addEventListener('visibilitychange', function () { if (document.visibilityState === 'hidden') flushSession(); });

/* 启动/刷新时回滚后端遗留的手动事务会话并释放行锁：前端从不恢复旧 txSession；新的 tx_open 会等清理结束再发起；
   浏览器预览无 TAURI 跳过。后端命令幂等且始终 resolve，旧构建无此命令时 reject 也被吞掉，不阻塞启动。 */
var txResetGate = Promise.resolve();
function resetStaleTx() {
  if (!TAURI) return;
  try { txResetGate = Promise.resolve(TAURI.invoke('tx_reset_all')).catch(function () {}); } catch (e) { txResetGate = Promise.resolve(); }
}

/* ============ 初始化 ============ */
(function init() {
  resetStaleTx();
  restoreSession();
  if (REAL_MODE) {
    TREE.length = 0; reindexTree(); bootReal();
    state.dataset = { name: '', cols: [], rows: [] };
  } else {
    state.results = [{ dataset: state.dataset, label: '结果 1', stmtIndex: 0 }];
    state.activeResult = 0;
  }
  renderTree();
  renderTabs();
  loadEditor();
  renderResultTabs();
  renderGrid();
  if (REAL_MODE) {
    setBand('success', '就绪', ['新建查询控制台开始'], true);
    setCheck('ok', '未检测到语法问题');
    var roHint = document.querySelector('.wb-subtab-hint');
    if (roHint) roHint.textContent = '结果只读 · 双击左侧表打开表数据编辑';
  } else {
    outLine('[16:02:11] 已连接 sd-mysql-dev · MySQL 8.0.36 · schema hs_test');
    outLine('[16:02:11] SELECT 128 · 42 ms · 自动提交完成');
    setBand('success', '就绪', ['上次执行 42 ms', '128 行'], true);
    setCheck('ok', '未检测到语法问题');
    setSchema(state.schema, true);
  }
  setTx('auto', true);
  setTxStatus('idle');
  setTheme(state.theme, true);
  setDensity(state.density, true);
  if (/Mac/i.test(navigator.platform)) {
    document.querySelectorAll('kbd[data-kbd]').forEach(function (k) {
      k.textContent = k.textContent.split('+').map(function (t) {
        if (t === 'Ctrl') return '\u2318';
        if (t === 'Shift') return '\u21e7';
        if (t === 'Alt') return '\u2325';
        return t;
      }).join('');
    });
  }
  syncChecks();
  sessionReady = true;
  scheduleSaveSession();
  if (sessionSavedDropped > 0) WB.toast('上次会话有 ' + sessionSavedDropped + ' 个页签超出 ' + SESSION_MAX_TABS + ' 个上限未保存；已恢复包含激活页签的 ' + state.tabs.length + ' 个页签', 'warning', 6000);

  /* ============ 数据源菜单（当前仅支持 MySQL 单一真实项）+ MySQL 数据源对话框 ============ */
  var dsFlyoutEl = document.getElementById('dsFlyout');
  if (dsFlyoutEl) dsFlyoutEl.innerHTML = '<div class="wb-grp">当前仅支持 MySQL</div>'
    + '<button class="wb-mi" data-cmd="openDsDialog" data-variant="MySQL" role="menuitem" title="当前仅支持 MySQL">'
    + '<span class="wb-mi-ic"><span class="drv-ic" style="background:#0e739a">My</span></span>'
    + '<span>MySQL</span></button>';

  /* 浮层定位：fixed 定位避开卡片 overflow 裁剪，按触发行位置摆放 */
  function placeFly(row, fly) {
    fly.style.display = 'flex';
    fly.style.visibility = 'hidden';
    var r = row.getBoundingClientRect();
    var w = fly.offsetWidth, h = fly.offsetHeight;
    fly.style.left = Math.max(8, Math.min(r.right + 4, window.innerWidth - w - 8)) + 'px';
    fly.style.top = Math.max(8, Math.min(r.top - 4, window.innerHeight - h - 8)) + 'px';
    fly.style.display = '';
    fly.style.visibility = '';
  }
  var rowDs = dsFlyoutEl ? dsFlyoutEl.closest('.wb-mi-sub') : null;
  if (rowDs) {
    rowDs.addEventListener('mouseenter', function () { placeFly(rowDs, dsFlyoutEl); });
    rowDs.addEventListener('focus', function () { placeFly(rowDs, dsFlyoutEl); }, true);
  }

  /* MySQL 数据源对话框（静态原型：不发起真实连接） */
  var dsMask = document.getElementById('dsMask');
  var dsTitle = document.getElementById('dsTitle');
  var dsName = document.getElementById('dsName');
  var dsHost = document.getElementById('dsHost');
  var dsPort = document.getElementById('dsPort');
  var dsUser = document.getElementById('dsUser');
  var dsPass = document.getElementById('dsPass');
  var dsDb = document.getElementById('dsDb');
  var dsUrl = document.getElementById('dsUrl');
  var dsStatus = document.getElementById('dsStatus');
  var dsSeq = 0;
  var dsSavedList = document.getElementById('dsSavedList');
  var dsEditId = null;   // null=新增模式；非空=正在编辑该 id 的已保存连接
  var dsSelId = null;    // 左侧列表当前选中
  function fillDsForm(en) {
    dsName.value = en.name;
    dsHost.value = en.host;
    dsPort.value = String(en.port);
    dsUser.value = en.user;
    dsPass.value = en.password || '';
    dsDb.disabled = true;
    dsDb.innerHTML = '<option value="' + esc(en.default_db || '') + '">' + esc(en.default_db || '先「测试连接」加载服务器数据库') + '</option>';
    syncDsUrl();
    dsStatus.className = 'fm-status';
    dsStatus.textContent = '';
  }
  function resetDsForm() {
    dsName.value = 'MySQL@localhost';
    dsHost.value = 'localhost';
    dsPort.value = '3306';
    dsUser.value = 'root';
    dsPass.value = '';
    dsDb.disabled = true;
    dsDb.innerHTML = '<option value="">先「测试连接」加载服务器数据库</option>';
    syncDsUrl();
    dsStatus.className = 'fm-status';
    dsStatus.textContent = '';
  }
  function renderDsSaved() {
    if (!dsSavedList) return;
    if (!REAL_MODE) {
      dsSavedList.innerHTML = '<div class="ds-saved-empty">浏览器预览无持久化<br>仅桌面端可用</div>';
      return;
    }
    dsSavedList.innerHTML = dsList.length
      ? dsList.map(function (en) {
          return '<div class="ds-saved-row' + (en.id === dsSelId ? ' is-selected' : '') + '" role="option" data-id="' + esc(en.id) + '" title="' + esc(en.name) + '">' + esc(en.name) + '</div>';
        }).join('')
      : '<div class="ds-saved-empty">尚无已保存数据源<br>填写右侧表单后点「确定」</div>';
  }
  function syncDsUrl() {
    if (!dsUrl) return;
    var host = dsHost.value.trim() || 'localhost';
    var port = dsPort.value.trim() || '3306';
    var db = dsDb.value.trim();
    dsUrl.textContent = 'jdbc:mysql://' + host + ':' + port + (db ? '/' + db : '');
  }
  function openDsDialog() {
    if (!dsMask) return;
    dsTitle.textContent = 'MySQL 数据源';
    dsEditId = null; dsSelId = null;
    resetDsForm();
    renderDsSaved();
    dsMask.classList.add('is-open');
    dsName.focus(); dsName.select();
  }
  WB.openDsDialog = openDsDialog;
  if (dsMask) {
    [dsHost, dsPort].forEach(function (inp) { inp.addEventListener('input', syncDsUrl); });
    dsDb.addEventListener('change', syncDsUrl);
    dsMask.addEventListener('mousedown', function (e) { if (e.target === dsMask) dsMask.classList.remove('is-open'); });
    document.getElementById('dsCancel').addEventListener('click', function () { dsMask.classList.remove('is-open'); });
    document.getElementById('dsTest').addEventListener('click', function () {
      dsStatus.className = 'fm-status';
      if (REAL_MODE) {
        var conn = { host: dsHost.value.trim(), port: parseInt(dsPort.value, 10) || 3306, user: dsUser.value.trim(), password: dsPass.value };
        dsStatus.textContent = '正在连接 ' + dsUrl.textContent + ' …';
        TAURI.invoke('test_connection', conn).then(function (msg) {
          dsStatus.className = 'fm-status ok';
          dsStatus.textContent = msg;
          return TAURI.invoke('list_databases', conn);
        }).then(function (dbs) {
          dsDb.disabled = false;
          dsDb.innerHTML = '<option value="">（不指定默认库）</option>'
            + dbs.map(function (d) { return '<option>' + esc(d) + '</option>'; }).join('');
          WB.toast('测试连接成功', 'success');
        }).catch(function (e) {
          dsStatus.className = 'fm-status err';
          dsStatus.textContent = '连接失败：' + e;
        });
        return;
      }
      dsStatus.textContent = '正在连接 ' + dsUrl.textContent + ' …（原型模拟）';
      setTimeout(function () {
        dsStatus.className = 'fm-status ok';
        dsStatus.textContent = '已成功 · 47 ms（原型模拟，未发起真实连接）';
        WB.toast('测试连接成功（原型模拟）', 'success');
        dsDb.disabled = false;
        dsDb.innerHTML = '<option value="">（不指定默认库）</option>'
          + ['dd_openauthdb', 'hs_crm', 'hs_test'].map(function (d) { return '<option>' + d + '</option>'; }).join('');
      }, 700);
    });
    dsSavedList.addEventListener('click', function (e) {
      var row = e.target.closest('.ds-saved-row');
      if (!row) return;
      var en = dsList.filter(function (x) { return x.id === row.dataset.id; })[0];
      if (!en) return;
      dsSelId = en.id;
      dsEditId = en.id;
      fillDsForm(en);
      renderDsSaved();
    });
    document.getElementById('dsNew').addEventListener('click', function () {
      dsEditId = null; dsSelId = null;
      resetDsForm();
      renderDsSaved();
      dsName.focus(); dsName.select();
    });
    document.getElementById('dsDel').addEventListener('click', function () {
      if (!REAL_MODE) { WB.toast('浏览器预览无持久化', 'danger'); return; }
      var en = dsList.filter(function (x) { return x.id === dsSelId; })[0];
      if (!en) { WB.toast('先在左侧选择要删除的数据源', 'danger'); return; }
      if (!window.confirm('删除数据源「' + en.name + '」？该操作不可恢复。')) return;
      dsList = dsList.filter(function (x) { return x.id !== en.id; });
      TREE = TREE.filter(function (n) { return n.id !== 'rds-' + en.id; });
      reindexTree(); renderTree();
      TAURI.invoke('save_datasources', { list: dsList }).then(function () {
        WB.toast('已删除 ' + en.name, 'success');
      }).catch(function (err) { WB.toast('保存配置失败：' + err, 'danger', 4200); });
      dsEditId = null; dsSelId = null;
      resetDsForm(); renderDsSaved();
    });
    document.getElementById('dsCopy').addEventListener('click', function () {
      var en = dsList.filter(function (x) { return x.id === dsSelId; })[0];
      if (!en) { WB.toast('先在左侧选择要复制的数据源', 'danger'); return; }
      dsEditId = null; dsSelId = null;
      fillDsForm({ name: en.name + ' 副本', host: en.host, port: en.port, user: en.user, password: en.password, default_db: '' });
      dsName.value = en.name + ' 副本';
      renderDsSaved();
      dsName.focus(); dsName.select();
    });
    document.getElementById('dsOk').addEventListener('click', function () {
      var label = dsName.value.trim() || 'MySQL';
      if (!REAL_MODE) {
        var db = dsDb.value;
        var id = 'ds-user-' + (++dsSeq);
        var node = { id: id, kind: 'ds', ds: 'mysql', label: label, badge: db ? '1' : '0', children: db
          ? [{ id: 'sc-' + id, kind: 'schema', ds: 'mysql', schema: db, label: db, children: [] }]
          : [] };
        TREE.push(node); nodeById[id] = node;
        if (db) nodeById['sc-' + id] = node.children[0];
        state.expanded.add(id); state.selectedId = id;
        renderTree();
        dsMask.classList.remove('is-open');
        WB.toast('已创建数据源 ' + label + '（原型 · 静态）', 'success');
        return;
      }
      var base = dsEditId ? dsList.filter(function (x) { return x.id === dsEditId; })[0] : null;
      var entry = {
        id: base ? base.id : 'ds-' + Date.now(),
        name: label,
        host: dsHost.value.trim(),
        port: parseInt(dsPort.value, 10) || 3306,
        user: dsUser.value.trim(),
        password: dsPass.value,
        default_db: dsDb.value || ''
      };
      var conn = { host: entry.host, port: entry.port, user: entry.user, password: entry.password };
      TAURI.invoke('list_databases', conn).then(function (dbs) {
        if (base) {
          dsList = dsList.map(function (x) { return x.id === base.id ? entry : x; });
        } else {
          dsList.push(entry);
        }
        return TAURI.invoke('save_datasources', { list: dsList }).then(function () { return dbs; });
      }).then(function (dbs) {
        var node = makeRealDsNode(entry, dbs);
        if (base) {
          TREE = TREE.map(function (n) { return n.id === 'rds-' + base.id ? node : n; });
        } else {
          TREE.push(node);
        }
        reindexTree();
        state.expanded.add(node.id); state.selectedId = node.id;
        renderTree();
        dsSelId = entry.id; dsEditId = null;
        renderDsSaved();
        dsMask.classList.remove('is-open');
        WB.toast((base ? '已更新 ' : '已连接 ') + label + ' · ' + dbs.length + ' 个数据库', 'success');
      }).catch(function (e) {
        dsStatus.className = 'fm-status err';
        dsStatus.textContent = '连接失败：' + e;
      });
    });
    document.addEventListener('keydown', function (e) {
      if (e.key === 'Escape' && dsMask.classList.contains('is-open')) dsMask.classList.remove('is-open');
    });
  }
})();

/* Monaco 引导：vendor 免构建 AMD；worker 指向同目录最小兼容桩（vendor 未附带官方 worker 包，避免请求缺失的 workerMain.js） */
if (!window.MonacoEnvironment) window.MonacoEnvironment = {};
if (!window.MonacoEnvironment.getWorkerUrl) window.MonacoEnvironment.getWorkerUrl = function () { return 'lib/vendor/monaco/min/vs/base/worker/workerMain.js'; };
require.config({ paths: { vs: 'lib/vendor/monaco/min/vs' } });
require(['vs/editor/editor.main'], initMonaco);

/* ============ 新建数据库 / 新建表 DDL 表单（实时 SQL 预览 → run_query 执行 → 刷新树） ============ */
var DDL_TYPES = ['INT', 'BIGINT', 'TINYINT', 'SMALLINT', 'MEDIUMINT', 'VARCHAR', 'CHAR', 'TEXT', 'DATETIME', 'TIMESTAMP', 'DATE', 'DECIMAL', 'JSON'];
var DDL_INT_TYPES = { TINYINT: 1, SMALLINT: 1, MEDIUMINT: 1, INT: 1, BIGINT: 1 };
function ddlIsIntType(ty) { return !!DDL_INT_TYPES[String(ty || '').toUpperCase()]; }
var ddlMask = document.getElementById('ddlMask'), ddlTitle = document.getElementById('ddlTitle');
var ddlDbForm = document.getElementById('ddlDbForm'), ddlTableForm = document.getElementById('ddlTableForm');
var ddlDbName = document.getElementById('ddlDbName'), ddlCharset = document.getElementById('ddlCharset'), ddlCollate = document.getElementById('ddlCollate'), ddlDbTarget = document.getElementById('ddlDbTarget');
var ddlDsName = document.getElementById('ddlDsName'), ddlSchema = document.getElementById('ddlSchema'), ddlTableName = document.getElementById('ddlTableName');
var ddlColsBody = document.getElementById('ddlColsBody'), ddlAddCol = document.getElementById('ddlAddCol');
var ddlPreview = document.getElementById('ddlPreview'), ddlStatus = document.getElementById('ddlStatus'), ddlOk = document.getElementById('ddlOk'), ddlCancel = document.getElementById('ddlCancel');
var ddl = { mode: null, ctx: null, cols: [], submitting: false, seq: 0 };

/* 从树选中节点向上取 ds / schema 上下文；无选中则按 activeTab 的 dsId/db，再退回 dsList[0] */
function ddlTreePath(id) {
  var res = null;
  (function walk(nodes, acc) {
    for (var i = 0; i < nodes.length && !res; i++) {
      acc.push(nodes[i]);
      if (nodes[i].id === id) { res = acc.slice(); break; }
      if (nodes[i].children && nodes[i].children.length) walk(nodes[i].children, acc);
      acc.pop();
    }
  })(TREE, []);
  return res || [];
}
function ddlResolveCtx() {
  var path = state.selectedId ? ddlTreePath(state.selectedId) : [];
  var dsNodeSel = null, schemaNode = null;
  path.forEach(function (n) { if (n.kind === 'ds') dsNodeSel = n; if (n.kind === 'schema') schemaNode = n; });
  var tab = activeTab();
  var entry = null;
  if (dsNodeSel && String(dsNodeSel.id).indexOf('rds-') === 0) entry = dsList.filter(function (x) { return String(x.id) === String(dsNodeSel.id).slice(4); })[0] || null;
  if (!entry && dsNodeSel) entry = dsList.filter(function (x) { return x.name === dsNodeSel.label; })[0] || null;
  if (!entry && path.length) {
    var cn = path.filter(function (n) { return n.host; })[0];
    if (cn) entry = dsList.filter(function (x) { return x.host === cn.host && String(x.port) === String(cn.port) && x.user === cn.user; })[0] || null;
  }
  if (!entry && tab && tab.dsId) entry = dsList.filter(function (x) { return String(x.id) === String(tab.dsId); })[0] || null;
  if (!entry && tab && tab.conn && tab.conn.host) entry = dsList.filter(function (x) { return x.host === tab.conn.host && String(x.port) === String(tab.conn.port) && x.user === tab.conn.user; })[0] || null;
  if (!entry) entry = dsList[0] || null;
  if (!entry) return null;
  var dsNode = TREE.filter(function (n) { return n.kind === 'ds' && (String(n.id) === 'rds-' + entry.id || n.label === entry.name); })[0] || null;
  var schema = schemaNode ? (schemaNode.schema || schemaNode.label) : '';
  if (!schema && tab && tab.kind === 'table' && tab.db) schema = tab.db;
  if (!schema && tab && tab.db) schema = tab.db;
  return { entry: entry, dsNode: dsNode, schema: schema || '' };
}
function ddlSchemaList(ctx) {
  var out = [];
  var ds = ctx.dsNode;
  if (ds && ds.children) ds.children.forEach(function (n) { if (n.kind === 'schema') { var s = n.schema || n.label; if (s && out.indexOf(s) < 0) out.push(s); } });
  if (ctx.schema && out.indexOf(ctx.schema) < 0) out.push(ctx.schema);
  return out;
}

/* ---- SQL 生成 ---- */
function buildCreateDbSql() {
  var name = String(ddlDbName.value || '').trim();
  if (!name) return { error: '请输入数据库名' };
  if (name.indexOf(';') >= 0) return { error: '数据库名不能包含分号' }; /* run_query 按 ; 朴素切分，任何拼入 DDL 的字段都不允许分号 */
  if (name.length > 64) return { error: '数据库名不能超过 64 个字符' };
  var cs = String(ddlCharset.value || 'utf8mb4');
  if (['utf8mb4', 'utf8', 'latin1'].indexOf(cs) < 0) cs = 'utf8mb4';
  var collate = String(ddlCollate.value || '').trim();
  if (collate.indexOf(';') >= 0) return { error: '排序规则不能包含分号' };
  if (collate && !/^[A-Za-z0-9_]+$/.test(collate)) return { error: '排序规则只能包含字母、数字和下划线' };
  return { sql: 'CREATE DATABASE ' + escId(name) + ' DEFAULT CHARACTER SET ' + cs + (collate ? ' COLLATE ' + collate : '') + ';' };
}
function ddlNewCol() { return { name: '', ty: 'INT', params: '', nullable: true, pk: false, auto: false, def: '' }; }
function buildCreateTableSql() {
  var schema = String(ddlSchema.value || '');
  var table = String(ddlTableName.value || '').trim();
  if (!schema) return { error: '请选择目标库' };
  if (schema.indexOf(';') >= 0) return { error: '目标库名不能包含分号' };
  if (!table) return { error: '请输入表名' };
  if (table.indexOf(';') >= 0) return { error: '表名不能包含分号' };
  if (table.length > 64) return { error: '表名不能超过 64 个字符' };
  if (!ddl.cols.length) return { error: '至少需要定义 1 列' };
  var defs = [], pkCols = [], seen = Object.create(null); /* 列名查重不受 Object.prototype 键影响（如 toString/__proto__） */
  for (var i = 0; i < ddl.cols.length; i++) {
    var c = ddl.cols[i];
    var name = String(c.name || '').trim();
    var label = '第 ' + (i + 1) + ' 列';
    if (!name) return { error: label + '：请输入列名' };
    if (name.indexOf(';') >= 0) return { error: label + '：列名不能包含分号' };
    if (name.length > 64) return { error: label + '：列名不能超过 64 个字符' };
    var key = name.toLowerCase();
    if (seen[key]) return { error: '列名重复：' + name };
    seen[key] = 1;
    var ty = String(c.ty || '').toUpperCase();
    if (DDL_TYPES.indexOf(ty) < 0) return { error: label + '：请选择数据类型' };
    var params = String(c.params || '').trim();
    if (params.indexOf(';') >= 0) return { error: label + '：长度/参数不能包含分号' };
    if (params && !/^[0-9]+(?:\s*,\s*[0-9]+)*$/.test(params)) return { error: label + '：长度/参数只能包含数字、逗号和空白（如 100 或 10,2）' };
    var def = String(c.def || '').trim();
    if (def.indexOf(';') >= 0) return { error: label + '：默认值不能包含分号' };
    if (c.auto && !c.pk) return { error: label + '：自增列必须同时设为主键' };
    if (c.auto && !ddlIsIntType(ty)) return { error: label + '：仅整数类型可设自增' };
    if (c.auto && def) return { error: label + '：自增列不能设置默认值' };
    var line = escId(name) + ' ' + ty + (params ? '(' + params.replace(/\s+/g, '') + ')' : '') + ((c.nullable && !c.pk && !c.auto) ? ' NULL' : ' NOT NULL');
    if (def) line += ' DEFAULT ' + def;
    if (c.auto) line += ' AUTO_INCREMENT';
    defs.push('  ' + line);
    if (c.pk) pkCols.push(escId(name));
  }
  if (pkCols.length) defs.push('  PRIMARY KEY (' + pkCols.join(', ') + ')');
  return { sql: 'CREATE TABLE ' + escId(schema) + '.' + escId(table) + ' (\n' + defs.join(',\n') + '\n) ENGINE=InnoDB;' };
}
function ddlCurrentSql() { return ddl.mode === 'database' ? buildCreateDbSql() : buildCreateTableSql(); }
function updateDdlPreview() {
  if (!ddlPreview) return;
  var r = ddlCurrentSql();
  ddlPreview.value = r.sql || ('-- 无法生成 SQL：' + r.error);
}
function ddlClearErr() { if (ddlStatus.classList.contains('err')) { ddlStatus.className = 'fm-status'; ddlStatus.textContent = ''; } }
function ddlSetBusy(busy) {
  /* 提交中仅禁用确定（防重复）与添加列；取消保持可用，Esc/遮罩同样允许关闭 */
  ddlOk.disabled = !!busy; ddlCancel.disabled = false; ddlAddCol.disabled = !!busy;
  ddlOk.textContent = busy ? '执行中…' : '确定';
}

/* ---- 列定义表格（新建表） ---- */
function ddlTypeOptions(cur) { return DDL_TYPES.map(function (t) { return '<option value="' + t + '"' + (t === cur ? ' selected' : '') + '>' + t + '</option>'; }).join(''); }
function renderDdlCols() {
  ddlColsBody.innerHTML = ddl.cols.map(function (c, i) {
    var isInt = ddlIsIntType(c.ty);
    var nullDisabled = c.pk || c.auto;
    var autoDisabled = !(isInt && c.pk);
    var ph = c.ty === 'DECIMAL' ? '如 10,2' : ((c.ty === 'VARCHAR' || c.ty === 'CHAR') ? '如 100' : '可选');
    return '<tr>' +
      '<td><input class="ddl-in" type="text" data-col-i="' + i + '" data-k="name" value="' + esc(c.name) + '" placeholder="列名" spellcheck="false" autocomplete="off" aria-label="第 ' + (i + 1) + ' 列 列名"></td>' +
      '<td><select class="ddl-sel" data-col-i="' + i + '" data-k="ty" aria-label="第 ' + (i + 1) + ' 列 类型">' + ddlTypeOptions(c.ty) + '</select></td>' +
      '<td><input class="ddl-in ddl-in--params" type="text" data-col-i="' + i + '" data-k="params" value="' + esc(c.params) + '" placeholder="' + ph + '" spellcheck="false" autocomplete="off" aria-label="第 ' + (i + 1) + ' 列 长度或参数"></td>' +
      '<td class="ddl-c"><input type="checkbox" data-col-i="' + i + '" data-k="nullable"' + (c.nullable && !nullDisabled ? ' checked' : '') + (nullDisabled ? ' disabled' : '') + ' title="允许 NULL（主键/自增列必须 NOT NULL）" aria-label="第 ' + (i + 1) + ' 列 允许 NULL"></td>' +
      '<td class="ddl-c"><input type="checkbox" data-col-i="' + i + '" data-k="pk"' + (c.pk ? ' checked' : '') + ' title="主键（可多列组合）" aria-label="第 ' + (i + 1) + ' 列 主键"></td>' +
      '<td class="ddl-c"><input type="checkbox" data-col-i="' + i + '" data-k="auto"' + (c.auto ? ' checked' : '') + (autoDisabled ? ' disabled' : '') + ' title="自增（仅整数类型且为主键时可用）" aria-label="第 ' + (i + 1) + ' 列 自增"></td>' +
      '<td><input class="ddl-in ddl-in--def" type="text" data-col-i="' + i + '" data-k="def" value="' + esc(c.def) + '" placeholder="如 0、&#39;x&#39;、CURRENT_TIMESTAMP" spellcheck="false" autocomplete="off" aria-label="第 ' + (i + 1) + ' 列 默认值"></td>' +
      '<td class="ddl-c"><button class="wb-tbtn ddl-delcol" type="button" data-del-col="' + i + '" title="删除该列" aria-label="删除第 ' + (i + 1) + ' 列"' + (ddl.cols.length <= 1 ? ' disabled' : '') + '>×</button></td>' +
      '</tr>';
  }).join('');
}

/* ---- 打开 / 关闭 ---- */
function ddlOpen(mode) {
  var ctx = ddlResolveCtx();
  if (!ctx) { WB.toast('尚无数据源，请先新建数据源（左上角 ＋ → 数据源 → MySQL）', 'warning', 3200); return; }
  var schemas = mode === 'table' ? ddlSchemaList(ctx) : [];
  if (mode === 'table' && !schemas.length) { WB.toast('该数据源尚未加载数据库列表，请先刷新数据源', 'warning', 3200); return; }
  ddl.mode = mode; ddl.ctx = ctx; ddl.submitting = false; ddl.seq++;
  ddlDbForm.hidden = mode !== 'database'; ddlTableForm.hidden = mode !== 'table';
  var modal = ddlMask.querySelector('.wb-modal');
  if (modal) modal.classList.toggle('wb-modal--db', mode === 'database');
  ddlTitle.textContent = mode === 'database' ? '新建数据库' : '新建表';
  ddlStatus.className = 'fm-status'; ddlStatus.textContent = '';
  ddlSetBusy(false);
  if (mode === 'database') {
    ddlDbName.value = ''; ddlCharset.value = 'utf8mb4'; ddlCollate.value = '';
    ddlDbTarget.textContent = '数据源：' + ctx.entry.name + '（' + ctx.entry.host + ':' + ctx.entry.port + '）';
  } else {
    ddlSchema.innerHTML = schemas.map(function (s) { return '<option value="' + esc(s) + '">' + esc(s) + '</option>'; }).join('');
    ddlSchema.value = schemas.indexOf(ctx.schema) >= 0 ? ctx.schema : schemas[0];
    ddlDsName.textContent = ctx.entry.name + '（' + ctx.entry.host + ':' + ctx.entry.port + '）';
    ddlDsName.title = ddlDsName.textContent;
    ddlTableName.value = '';
    ddl.cols = [ddlNewCol()];
    renderDdlCols();
  }
  updateDdlPreview();
  ddlMask.classList.add('is-open');
  var first = mode === 'database' ? ddlDbName : ddlTableName;
  try { first.focus(); } catch (x) { /* ignore */ }
}
function closeDdlDialog() {
  if (!ddlMask || !ddlMask.classList.contains('is-open')) return;
  /* 提交中也允许关闭：seq++ 让在途回调过期（不更新模态状态、不刷新树、不弹过期错误/成功 toast），并复位忙态 */
  ddl.seq++; ddl.mode = null; ddl.ctx = null;
  ddl.submitting = false; ddlSetBusy(false);
  ddlStatus.className = 'fm-status'; ddlStatus.textContent = ''; /* 清掉「正在创建…」等在途状态 */
  ddlMask.classList.remove('is-open');
}

/* ---- 执行：run_query（defaultDb 新建库为空串、新建表为目标库） ---- */
function ddlSubmit() {
  if (ddl.submitting || !ddl.mode) return;
  var isDb = ddl.mode === 'database';
  var built = ddlCurrentSql();
  if (built.error) { ddlStatus.className = 'fm-status err'; ddlStatus.textContent = built.error; return; }
  var ctx = ddl.ctx, sql = built.sql, seq = ddl.seq;
  var schemaVal = isDb ? '' : String(ddlSchema.value || '');
  var targetName = isDb ? String(ddlDbName.value || '').trim() : String(ddlTableName.value || '').trim();
  if (!TAURI) { ddlStatus.className = 'fm-status err'; ddlStatus.textContent = '当前为浏览器预览，DDL 需要桌面端连接 MySQL 执行'; return; }
  ddl.submitting = true; ddlSetBusy(true);
  ddlStatus.className = 'fm-status'; ddlStatus.textContent = isDb ? '正在创建数据库…' : '正在创建表…';
  TAURI.invoke('run_query', { sql: sql, host: ctx.entry.host, port: ctx.entry.port, user: ctx.entry.user, password: ctx.entry.password, defaultDb: schemaVal }).then(function () {
    if (seq !== ddl.seq) return;
    ddl.submitting = false; ddlSetBusy(false); ddl.seq++;
    ddl.mode = null; ddl.ctx = null;
    ddlMask.classList.remove('is-open');
    WB.toast(isDb ? ('已创建数据库 ' + targetName) : ('已创建表 ' + schemaVal + '.' + targetName), 'success', 3000);
    if (isDb) ddlRefreshAfterDb(ctx); else ddlRefreshAfterTable(ctx, schemaVal);
  }, function (e) {
    if (seq !== ddl.seq) return;
    ddl.submitting = false; ddlSetBusy(false);
    ddlStatus.className = 'fm-status err';
    ddlStatus.textContent = (isDb ? '创建数据库失败：' : '创建表失败：') + errText(e);
  });
}

/* ---- 成功后刷新树：新建库刷新数据源节点；新建表刷新对应 schema 节点 ---- */
function ddlRefreshAfterDb(ctx) {
  var node = ctx.dsNode || TREE.filter(function (n) { return n.kind === 'ds' && String(n.id) === 'rds-' + ctx.entry.id; })[0];
  if (!node || String(node.id).indexOf('rds-') !== 0) {
    if (REAL_MODE) { bootReal(); WB.toast('正在重新加载数据源树…', 'info', 2600); }
    else WB.toast('数据库已创建，请手动刷新左侧数据库树', 'info', 2800);
    return;
  }
  state.expanded.add(node.id);
  if (REAL_MODE) refreshNode(node); else renderTree();
}
function ddlFindSchemaNode(ctx, schema) {
  var ds = ctx.dsNode || TREE.filter(function (n) { return n.kind === 'ds' && String(n.id) === 'rds-' + ctx.entry.id; })[0];
  var kids = (ds && ds.children) || [];
  for (var i = 0; i < kids.length; i++) if (kids[i].kind === 'schema' && (kids[i].schema || kids[i].label) === schema) return kids[i];
  var found = null;
  (function walk(nodes) { nodes.forEach(function (n) { if (found) return; if (n.kind === 'schema' && (n.schema || n.label) === schema) { found = n; return; } if (n.children) walk(n.children); }); })(TREE);
  return found;
}
function ddlRefreshAfterTable(ctx, schema) {
  var sc = ddlFindSchemaNode(ctx, schema);
  if (!sc) { WB.toast('表已创建，但未找到库节点，请手动刷新左侧数据库树', 'info', 3200); return; }
  state.expanded.add(sc.id);
  if (REAL_MODE) refreshNode(sc); else WB.toast('表已创建，请手动刷新左侧数据库树', 'info', 2800);
}

/* ---- 事件绑定 ---- */
if (ddlMask) {
  if (ddlDbForm) ddlDbForm.classList.add('ddl-form');
  [ddlDbName, ddlCharset, ddlCollate, ddlSchema, ddlTableName].forEach(function (el) {
    if (!el) return;
    el.addEventListener('input', function () { ddlClearErr(); updateDdlPreview(); });
    el.addEventListener('change', function () { ddlClearErr(); updateDdlPreview(); });
  });
  ddlColsBody.addEventListener('input', function (e) {
    var el = e.target;
    if (!el || el.dataset.colI === undefined || el.tagName === 'SELECT' || el.type === 'checkbox') return;
    var c = ddl.cols[Number(el.dataset.colI)];
    if (!c) return;
    var k = el.dataset.k;
    if (k === 'name') c.name = el.value; else if (k === 'params') c.params = el.value; else if (k === 'def') c.def = el.value;
    ddlClearErr(); updateDdlPreview();
  });
  ddlColsBody.addEventListener('change', function (e) {
    var el = e.target;
    if (!el || el.dataset.colI === undefined) return;
    if (el.tagName !== 'SELECT' && el.type !== 'checkbox') return; /* 文本列由 input 事件更新，避免 change 重渲染吞掉后续点击 */
    var c = ddl.cols[Number(el.dataset.colI)];
    if (!c) return;
    var k = el.dataset.k;
    if (el.tagName === 'SELECT') {
      c[k] = el.value;
      if (k === 'ty' && c.auto && !ddlIsIntType(c.ty)) c.auto = false;
    } else if (el.type === 'checkbox') {
      c[k] = el.checked;
      if (k === 'pk') { if (c.pk) c.nullable = false; else c.auto = false; }
      else if (k === 'auto') { if (c.auto) c.nullable = false; }
      else if (k === 'nullable') { if (c.pk || c.auto) c.nullable = false; }
    }
    ddlClearErr(); renderDdlCols(); updateDdlPreview();
  });
  ddlColsBody.addEventListener('click', function (e) {
    var b = e.target.closest('[data-del-col]');
    if (!b || b.disabled || ddl.submitting) return;
    if (ddl.cols.length <= 1) return;
    ddl.cols.splice(Number(b.dataset.delCol), 1);
    ddlClearErr(); renderDdlCols(); updateDdlPreview();
  });
  ddlAddCol.addEventListener('click', function () {
    if (ddl.submitting) return;
    ddl.cols.push(ddlNewCol());
    ddlClearErr(); renderDdlCols(); updateDdlPreview();
    var el = ddlColsBody.querySelector('[data-col-i="' + (ddl.cols.length - 1) + '"][data-k="name"]');
    if (el) { try { el.focus(); } catch (x) { /* ignore */ } }
  });
  ddlOk.addEventListener('click', ddlSubmit);
  ddlCancel.addEventListener('click', closeDdlDialog);
  ddlMask.addEventListener('mousedown', function (e) { if (e.target === ddlMask) closeDdlDialog(); });
  document.addEventListener('keydown', function (e) {
    if (e.key === 'Escape' && ddlMask.classList.contains('is-open')) { e.preventDefault(); closeDdlDialog(); }
  });
}

/* ============ 修改表结构（改表）：列级 ADD / DROP / MODIFY；后端 dry-run 校验并生成 SQL 预览，确认后执行同一条 ALTER ============ */
var alterMask = document.getElementById('alterMask'), alterTarget = document.getElementById('alterTarget');
var alterColsBody = document.getElementById('alterColsBody'), alterAddCol = document.getElementById('alterAddCol');
var alterPreview = document.getElementById('alterPreview'), alterStatus = document.getElementById('alterStatus');
var alterOk = document.getElementById('alterOk'), alterCancel = document.getElementById('alterCancel');
var ALTER_ORIG = '__orig__';
/* 常见 UNSIGNED 变体仅用于改表类型下拉（新建表 DDL 表单行为不变）；参数始终插在基础类型与修饰符之间 */
var ALTER_TYPE_EXTRA = ['INT UNSIGNED', 'BIGINT UNSIGNED', 'TINYINT UNSIGNED', 'SMALLINT UNSIGNED', 'MEDIUMINT UNSIGNED', 'DECIMAL UNSIGNED', 'FLOAT UNSIGNED', 'DOUBLE UNSIGNED'];
var ALTER_TYPE_CHOICES = DDL_TYPES.concat(ALTER_TYPE_EXTRA);
var alter = { tab: null, rows: [], busy: false, previewOk: false, previewSeq: 0, execSeq: 0, timer: 0 };

function alterBase(tab) {
  var b = tableReqBase(tab);
  return { host: b.host, port: b.port, user: b.user, password: b.password, db: b.db, table: b.table };
}
function alterNormTy(s) { return String(s || '').toLowerCase().replace(/\s+/g, ''); }
function alterTypeParts(ty) {
  var s = String(ty || '').trim();
  var m = /^([A-Za-z]+)(?:\s*\(([^)]*)\))?\s*(.*)$/.exec(s);
  if (!m) return { base: s, params: '', mods: '' };
  return { base: m[1], params: m[2] || '', mods: m[3] || '' };
}
/* 保留原类型时允许修改长度参数：原类型括号内为纯数字（或原类型支持可选长度参数）才开放，enum/set 等复杂类型保持禁用 */
function alterOrigParamsEditable(ty) {
  var p = alterTypeParts(ty);
  if (p.params !== '') return /^\s*\d+(?:\s*,\s*\d+)*\s*$/.test(p.params);
  return /^(tinyint|smallint|mediumint|int|integer|bigint|decimal|numeric|float|double|real|char|varchar|binary|varbinary|bit|year|datetime|timestamp|time)$/i.test(p.base);
}
function alterOriginalWithParams(ty, params) {
  var p = alterTypeParts(ty), np = String(params || '').replace(/\s+/g, '');
  return p.base + (np ? '(' + np + ')' : '') + (p.mods ? ' ' + p.mods : '');
}
function alterNewRow() { return { isNew: true, name: '', newName: '', ty: 'INT', params: '', nullable: true, origNullable: true, defOn: false, defVal: '', origDef: null, auto: false, generated: false, drop: false }; }
function alterRowOf(c) {
  var hasDef = c.def !== null && c.def !== undefined;
  return { isNew: false, name: c.name, origTy: c.ty || '', ty: ALTER_ORIG, params: '', newName: c.name,
    nullable: !!c.nullable, origNullable: !!c.nullable, defOn: hasDef, defVal: hasDef ? String(c.def) : '', origDef: hasDef ? String(c.def) : null,
    auto: !!c.auto, generated: !!c.generated, binary: !!c.binary, drop: false, origParamsEditable: alterOrigParamsEditable(c.ty || '') };
}
function alterTypeText(r) {
  var p = String(r.params || '').replace(/\s+/g, '');
  if (!r.isNew && r.ty === ALTER_ORIG) return (p && r.origParamsEditable) ? alterOriginalWithParams(r.origTy, p) : r.origTy;
  var m = /^([A-Za-z]+)(?:\s+(.+))?$/.exec(String(r.ty || '').trim());
  if (!m) return String(r.ty || '').trim() + (p ? '(' + p + ')' : '');
  return m[1] + (p ? '(' + p + ')' : '') + (m[2] ? ' ' + m[2] : '');
}
/* 只为『改动过的行』生成 op；新列未填列名时忽略；modify 始终回传完整目标状态（含 default 的 null/空串语义） */
function buildAlterOps() {
  var ops = [];
  alter.rows.forEach(function (r) {
    if (r.isNew) {
      var name = String(r.name || '').trim();
      if (!name) return;
      ops.push({ op: 'add', name: name, ty: alterTypeText(r), nullable: !!r.nullable, default: r.defOn ? String(r.defVal) : null });
      return;
    }
    if (r.drop) { ops.push({ op: 'drop', name: r.name }); return; }
    var rename = String(r.newName == null ? '' : r.newName).trim() || r.name;
    var tyText = alterTypeText(r);
    var tyChanged = alterNormTy(tyText) !== alterNormTy(r.origTy);
    var tyOut = tyChanged ? String(tyText).trim() : r.origTy;
    var locked = r.auto || r.generated; /* 自增/生成列的可空性与默认值由后端保留原值 */
    var targetDef = locked ? r.origDef : (r.defOn ? String(r.defVal) : null);
    var nullable = locked ? r.origNullable : !!r.nullable;
    var changed = rename !== r.name || tyChanged || nullable !== r.origNullable || targetDef !== r.origDef;
    if (r.generated) changed = rename !== r.name; /* 生成列仅支持重命名 */
    if (!changed) return;
    ops.push({ op: 'modify', name: r.name, newName: rename, ty: tyOut, nullable: nullable, default: targetDef });
  });
  return ops;
}
function setAlterStatus(cls, text) { alterStatus.className = 'fm-status' + (cls ? ' ' + cls : ''); alterStatus.textContent = text; }
function alterSyncButtons() { alterOk.disabled = alter.busy || !alter.previewOk; alterCancel.disabled = alter.busy; alterAddCol.disabled = alter.busy; }

function alterTypeSelect(r, i) {
  var opts = '';
  if (!r.isNew) opts += '<option value="' + ALTER_ORIG + '"' + (r.ty === ALTER_ORIG ? ' selected' : '') + '>保留原类型（' + esc(r.origTy) + '）</option>';
  ALTER_TYPE_CHOICES.forEach(function (t) { opts += '<option value="' + esc(t) + '"' + (r.ty === t ? ' selected' : '') + '>' + esc(t) + '</option>'; });
  var lock = alter.busy || r.drop || r.generated;
  return '<select class="ddl-sel" data-alt-i="' + i + '" data-alt-k="ty" aria-label="第 ' + (i + 1) + ' 行类型"' + (lock ? ' disabled' + (r.generated ? ' title="生成列仅支持重命名，不能修改类型"' : '') : '') + '>' + opts + '</select>';
}
function renderAlterRows() {
  if (!alterColsBody) return;
  alterColsBody.innerHTML = alter.rows.map(function (r, i) {
    var bz = alter.busy, off = bz || r.drop;
    var origCell;
    if (r.isNew) origCell = '<span class="alter-tag alter-tag--new">新列</span>';
    else origCell = '<span class="alter-orig" title="' + esc(r.name) + '">' + esc(r.name) + '</span>' +
      (r.auto ? '<span class="alter-tag" title="自增列可改名/改类型，不可改可空性或默认值">自增</span>' : '') +
      (r.generated ? '<span class="alter-tag" title="生成列仅支持重命名">生成列</span>' : '');
    var tySel = alterTypeSelect(r, i);
    var origSelected = !r.isNew && r.ty === ALTER_ORIG;
    var origParamsEditable = origSelected && !!r.origParamsEditable;
    var paramsDis = bz || r.drop || r.generated || (origSelected && !r.origParamsEditable);
    var paramsPh = '如 64 / 10,2';
    if (origSelected) { var oparts = alterTypeParts(r.origTy); paramsPh = r.origParamsEditable ? ('原 ' + (oparts.params || '—') + '；留空不改') : '—'; }
    var params = '<input class="ddl-in ddl-in--params" type="text" data-alt-i="' + i + '" data-alt-k="params" value="' + esc(r.params || '') + '" placeholder="' + paramsPh + '"' + (origParamsEditable ? ' title="只改长度参数，保留原类型修饰符（如 unsigned/zerofill）"' : '') + ' spellcheck="false" autocomplete="off" aria-label="第 ' + (i + 1) + ' 行长度或参数"' + (paramsDis ? ' disabled' : '') + '>';
    var nullDis = bz || r.drop || r.generated || r.auto;
    var nullCb = '<input type="checkbox" data-alt-i="' + i + '" data-alt-k="nullable"' + (r.nullable ? ' checked' : '') + (nullDis ? ' disabled title="生成列/自增列不可修改可空性"' : '') + ' aria-label="第 ' + (i + 1) + ' 行允许 NULL">';
    var defDis = bz || r.drop || r.generated || r.auto;
    var modeSel = '<select class="ddl-sel" data-alt-i="' + i + '" data-alt-k="defOn" aria-label="第 ' + (i + 1) + ' 行默认值模式"' + (defDis ? ' disabled' : '') + '>' +
      '<option value="0"' + (!r.defOn ? ' selected' : '') + '>无默认值</option><option value="1"' + (r.defOn ? ' selected' : '') + '>值</option></select>';
    var valDis = bz || r.drop || r.generated || r.auto || !r.defOn;
    var defInput = '<input class="ddl-in ddl-in--def" type="text" data-alt-i="' + i + '" data-alt-k="defVal" value="' + esc(r.defVal || '') + '" placeholder="' + (r.defOn ? '留空=空串；或 0 / CURRENT_TIMESTAMP' : '无默认值') + '" spellcheck="false" autocomplete="off" aria-label="第 ' + (i + 1) + ' 行默认值内容"' + (valDis ? ' disabled' : '') + '>';
    var actText = r.isNew ? '移除' : (r.drop ? '撤销删除' : '删除');
    var act = '<button type="button" class="wb-btn alter-act" data-alt-act="' + (r.isNew ? 'remove' : 'drop') + '" data-alt-i="' + i + '"' + (bz ? ' disabled' : '') + '>' + actText + '</button>';
    var nameKey = r.isNew ? 'name' : 'newName';
    var nameVal = r.isNew ? (r.name || '') : (r.newName == null ? '' : r.newName);
    var namePh = r.isNew ? '新列名' : (r.name || '');
    return '<tr class="alter-row' + (r.drop ? ' is-dropped' : '') + (r.isNew ? ' is-new' : '') + '" data-alt-i="' + i + '">' +
      '<td>' + origCell + '</td>' +
      '<td><input class="ddl-in" type="text" data-alt-i="' + i + '" data-alt-k="' + nameKey + '" value="' + esc(nameVal) + '" placeholder="' + esc(namePh) + '" spellcheck="false" autocomplete="off" aria-label="第 ' + (i + 1) + ' 行新列名"' + (off ? ' disabled' : '') + '></td>' +
      '<td>' + tySel + '</td><td>' + params + '</td><td class="ddl-c">' + nullCb + '</td><td>' + modeSel + '</td><td>' + defInput + '</td><td class="ddl-c">' + act + '</td></tr>';
  }).join('');
  alterSyncButtons();
}

/* 节流调用后端 alter_table(dryRun:true)；只接受最新一次请求的响应，失败内联显示后端错误 */
function scheduleAlterPreview() {
  if (!alter.tab) return;
  var seq = ++alter.previewSeq;
  alter.previewOk = false;
  if (alter.timer) { clearTimeout(alter.timer); alter.timer = 0; }
  alterOk.disabled = true;
  var ops = buildAlterOps();
  if (!ops.length) { alterPreview.value = ''; setAlterStatus('', '尚未修改列定义：编辑已有列、删除列或添加新列后，将由后端 dry-run 实时生成 ALTER SQL'); return; }
  alterPreview.value = '-- 正在请求后端校验并生成 SQL 预览…';
  setAlterStatus('', '正在校验并生成 SQL 预览…');
  var tab = alter.tab;
  alter.timer = setTimeout(function () {
    alter.timer = 0;
    if (seq !== alter.previewSeq || alter.tab !== tab) return;
    var curOps = buildAlterOps();
    if (!curOps.length) { alterPreview.value = ''; setAlterStatus('', '尚未修改列定义'); return; }
    var base;
    try { base = alterBase(tab); } catch (e) { alterPreview.value = ''; setAlterStatus('err', '预览失败：' + errText(e)); return; }
    TAURI.invoke('alter_table', Object.assign({ dryRun: true, ops: curOps }, base)).then(function (res) {
      if (seq !== alter.previewSeq || alter.tab !== tab) return;
      var sql = res && typeof res.sql === 'string' ? res.sql : '';
      if (!sql) { alterPreview.value = ''; setAlterStatus('err', '预览失败：后端未返回 SQL'); return; }
      alterPreview.value = sql;
      alter.previewOk = true;
      setAlterStatus('ok', 'SQL 预览已生成（权限/索引/类型长度由 MySQL 在执行时校验）');
      alterSyncButtons();
    }, function (e) {
      if (seq !== alter.previewSeq || alter.tab !== tab) return;
      alterPreview.value = '';
      alter.previewOk = false;
      setAlterStatus('err', '预览失败：' + errText(e));
      alterSyncButtons();
    });
  }, 250);
}

function openAlterDialog(tab) {
  if (!TAURI) { WB.toast('当前为浏览器预览，改表需要桌面端连接 MySQL', 'info', 3200); return; }
  var tv = tab && tab.tbl;
  if (!tv || !tv.meta || tv.loading || tv.saving) { WB.toast('表数据正在加载或提交中，请稍候', 'info', 2400); return; }
  if (blockIfPending(tab)) return;
  if (!tv.editable) { WB.toast('只读表或视图不支持改表' + (tv.reason ? '：' + tv.reason : ''), 'info', 3000); return; }
  if (!alterMask) return;
  if (alter.timer) { clearTimeout(alter.timer); alter.timer = 0; }
  alter.previewSeq++; alter.execSeq++;
  alter.tab = tab; alter.rows = tv.columns.map(alterRowOf);
  alter.busy = false; alter.previewOk = false;
  alterTarget.textContent = tab.db + '.' + tab.table + (tab.conn ? '（' + tab.conn.user + '@' + tab.conn.host + ':' + tab.conn.port + '）' : '');
  alterPreview.value = '';
  renderAlterRows();
  setAlterStatus('', '尚未修改列定义：编辑已有列、删除列或添加新列后，将由后端 dry-run 实时生成 ALTER SQL');
  alterMask.classList.add('is-open');
  var first = alterColsBody.querySelector('.alter-row input');
  if (first) { try { first.focus(); } catch (x) { /* ignore */ } }
}
function closeAlterDialog() {
  if (!alterMask || !alterMask.classList.contains('is-open') || alter.busy) return;
  if (alter.timer) { clearTimeout(alter.timer); alter.timer = 0; }
  alter.previewSeq++; alter.execSeq++;
  alter.tab = null; alter.rows = []; alter.previewOk = false; alter.busy = false;
  alterMask.classList.remove('is-open');
  if (alterColsBody) alterColsBody.innerHTML = '';
  alterPreview.value = '';
  setAlterStatus('', '');
}
/* 成功后的树刷新：只刷新已在树中加载出来的目标表节点（列列表），未展开的 schema 下次展开自然取最新元数据 */
function alterFindNode(tab) {
  var hit = null, c = tab.conn || {};
  (function walk(nodes) {
    for (var i = 0; i < nodes.length && !hit; i++) {
      var n = nodes[i];
      if (n.kind === 'table' && n.label === tab.table && n.schema === tab.db && n.host === c.host && String(n.port) === String(c.port) && n.user === c.user) { hit = n; break; }
      if (n.children && n.children.length) walk(n.children);
    }
  })(TREE);
  return hit;
}

function alterSubmit() {
  var tab = alter.tab, tv = tab && tab.tbl;
  if (!tab || !tv || alter.busy || !alter.previewOk) return;
  if (blockIfPending(tab)) return;
  var ops = buildAlterOps();
  var sql = alterPreview.value;
  if (!ops.length || !sql) return;
  if (!window.confirm('将对 ' + tab.db + '.' + tab.table + ' 执行以下表结构变更：\n\n' + sql + '\n\n执行后不可撤销，确定继续？')) return;
  if (alter.timer) { clearTimeout(alter.timer); alter.timer = 0; }
  alter.previewSeq++; /* 忽略在途预览响应 */
  var base;
  try { base = alterBase(tab); } catch (e) { setAlterStatus('err', '执行失败：' + errText(e)); return; }
  var seq = ++alter.execSeq;
  alter.busy = true;
  renderAlterRows();
  setAlterStatus('', '正在执行 ALTER TABLE…');
  TAURI.invoke('alter_table', Object.assign({ dryRun: false, ops: ops }, base)).then(function (res) {
    if (seq !== alter.execSeq || alter.tab !== tab) return;
    alter.busy = false;
    var doneSql = res && typeof res.sql === 'string' ? res.sql : sql;
    alter.previewSeq++; alter.execSeq++;
    alter.tab = null; alter.rows = []; alter.previewOk = false;
    alterMask.classList.remove('is-open');
    alterColsBody.innerHTML = ''; alterPreview.value = ''; setAlterStatus('', '');
    WB.toast('已执行表结构变更：' + tab.db + '.' + tab.table, 'success', 3200);
    notify('ok', '表结构已修改', tab.db + '.' + tab.table + ' · ' + shortErr(doneSql));
    /* 表数据页签重新 table_meta + table_rows；左侧树刷新已加载的表节点列 */
    /* 有列被删除或改名时，旧 WHERE/ORDER BY/列筛选/表头排序可能引用已失效列名或错位列序号：一并复位，保证刷新成功 */
    if (ops.some(function (o) { return o.op === 'drop' || (o.op === 'modify' && o.newName && o.newName !== o.name); })) {
      tv.whereExpr = ''; tv.orderExpr = ''; tv.sort = null; tv.colFilters = Object.create(null); tv.offset = 0;
    }
    loadTableData(tab);
    var node = alterFindNode(tab);
    if (node && REAL_MODE) refreshNode(node);
  }, function (e) {
    if (seq !== alter.execSeq || alter.tab !== tab) return;
    alter.busy = false;
    renderAlterRows();
    setAlterStatus('err', '执行失败：' + errText(e));
  });
}

if (alterMask) {
  alterColsBody.addEventListener('input', function (e) {
    var el = e.target, k = el && el.dataset ? el.dataset.altK : '';
    if (!alter.tab || alter.busy || !k || el.tagName === 'SELECT' || el.type === 'checkbox') return;
    var r = alter.rows[Number(el.dataset.altI)];
    if (!r) return;
    if (k === 'newName') r.newName = el.value; else if (k === 'name') r.name = el.value; else if (k === 'params') r.params = el.value; else if (k === 'defVal') r.defVal = el.value; else return;
    scheduleAlterPreview();
  });
  alterColsBody.addEventListener('change', function (e) {
    var el = e.target, k = el && el.dataset ? el.dataset.altK : '';
    if (!alter.tab || alter.busy || !k) return;
    var tr = el.closest ? el.closest('.alter-row') : null;
    var r = alter.rows[Number(el.dataset.altI)];
    if (!r || !tr) return;
    if (k === 'ty') {
      r.ty = el.value;
      var p = tr.querySelector('[data-alt-k="params"]');
      var origSel = !r.isNew && r.ty === ALTER_ORIG;
      if (p) {
        p.disabled = origSel ? !r.origParamsEditable : (r.generated || r.drop);
        if (origSel) { var oparts = alterTypeParts(r.origTy); p.placeholder = r.origParamsEditable ? ('原 ' + (oparts.params || '—') + '；留空不改') : '—'; }
        else p.placeholder = '如 64 / 10,2';
      }
    } else if (k === 'nullable') {
      r.nullable = el.checked;
    } else if (k === 'defOn') {
      r.defOn = el.value === '1';
      var dv = tr.querySelector('[data-alt-k="defVal"]');
      if (dv) { dv.disabled = !r.defOn || r.auto || r.generated || r.drop; dv.placeholder = r.defOn ? '留空=空串；或 0 / CURRENT_TIMESTAMP' : '无默认值'; if (r.defOn) { try { dv.focus(); } catch (x) { /* ignore */ } } }
    } else return;
    scheduleAlterPreview();
  });
  alterColsBody.addEventListener('click', function (e) {
    var b = e.target.closest ? e.target.closest('[data-alt-act]') : null;
    if (!b || !alter.tab || alter.busy) return;
    var i = Number(b.dataset.altI), r = alter.rows[i];
    if (!r) return;
    if (b.dataset.altAct === 'remove') { alter.rows.splice(i, 1); renderAlterRows(); scheduleAlterPreview(); }
    else if (b.dataset.altAct === 'drop') { r.drop = !r.drop; renderAlterRows(); scheduleAlterPreview(); }
  });
  alterAddCol.addEventListener('click', function () {
    if (!alter.tab || alter.busy) return;
    alter.rows.push(alterNewRow());
    renderAlterRows();
    scheduleAlterPreview();
    var inputs = alterColsBody.querySelectorAll('.alter-row.is-new [data-alt-k="name"]');
    var last = inputs[inputs.length - 1];
    if (last) { try { last.focus(); } catch (x) { /* ignore */ } }
  });
  alterOk.addEventListener('click', alterSubmit);
  alterCancel.addEventListener('click', closeAlterDialog);
  alterMask.addEventListener('mousedown', function (e) { if (e.target === alterMask) closeAlterDialog(); });
  document.addEventListener('keydown', function (e) {
    if (e.key === 'Escape' && alterMask.classList.contains('is-open')) { e.preventDefault(); closeAlterDialog(); }
  });
}
