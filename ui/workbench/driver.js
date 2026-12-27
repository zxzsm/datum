"use strict";
/* ============ 驱动描述符 / 能力 / 连接信封（唯一前端描述符基础设施；无方言 SQL，不持有业务状态） ============ */
var DRIVERS = Object.create(null), DRIVER_LIST = [], driversLoaded = false, driversError = "", driversPromise = null;

/* 预览夹具：仅 !REAL_MODE 使用；真实模式描述符完全来自后端 list_drivers */
function installPreviewDrivers() {
  if (driversLoaded) return;
  /* preview only：演示词表仅用于浏览器预览；真实模式由后端 list_drivers 的 editor 提供 */
  var previewKeywords = ('SELECT FROM WHERE AND OR NOT NULL IS IN EXISTS BETWEEN LIKE ILIKE GROUP BY ORDER LIMIT OFFSET AS JOIN LEFT RIGHT INNER OUTER FULL ON USING UNION ALL DISTINCT INSERT INTO VALUES UPDATE SET DELETE CREATE TABLE ALTER DROP INDEX VIEW SCHEMA PRIMARY KEY FOREIGN REFERENCES DEFAULT CONSTRAINT EXPLAIN ANALYZE BUFFERS VERBOSE INTERVAL CASE WHEN THEN ELSE END ASC DESC HAVING WITH RECURSIVE RETURNING TRUNCATE CASCADE IF BEGIN COMMIT ROLLBACK').split(' ');
  var previewFunctions = ('COUNT SUM AVG MIN MAX COALESCE DATE_TRUNC NOW LOWER UPPER LENGTH ROUND CAST PG_SIZE_PRETTY PG_TOTAL_RELATION_SIZE PG_RELATION_SIZE SUBSTRING CONCAT').split(' ');
  var mysql = {
    id: 'mysql',
    label: 'MySQL',
    badge: { text: 'My', color: '#0e739a' },
    defaultName: 'MySQL@localhost',
    urlPrefix: 'jdbc:mysql://',
    namespaceLabel: '数据库',
    connectionFields: [
      { key: 'host', label: '主机', type: 'text', required: true, default: 'localhost' },
      { key: 'port', label: '端口', type: 'number', required: true, default: 3306 },
      { key: 'user', label: '用户', type: 'text', required: true, default: 'root' },
      { key: 'password', label: '密码', type: 'password', required: false, default: '' },
      { key: 'defaultDb', label: '默认数据库', type: 'namespaces', required: false, default: '', placeholder: '先「测试连接」加载服务器数据库', clearOnCopy: true }
    ],
    capabilities: {
      query: { cancel: 'serverSide', readonly: 'serverTx', explain: true },
      transaction: { manual: true },
      table: { edit: true, valuesFilter: true, showCreate: true },
      alter: { table: true, createDatabase: true, createTable: true, add: true, drop: true, rename: true, changeType: true, changeNullable: true, changeDefault: true },
      export: { fullTable: true, sqlInsert: true }
    },
    ddl: {
      types: [
        { name: 'INT', params: 'optional', autoIncrement: true },
        { name: 'BIGINT', params: 'optional', autoIncrement: true },
        { name: 'TINYINT', params: 'optional', autoIncrement: true },
        { name: 'SMALLINT', params: 'optional', autoIncrement: true },
        { name: 'MEDIUMINT', params: 'optional', autoIncrement: true },
        { name: 'INT UNSIGNED', params: 'optional', autoIncrement: true },
        { name: 'BIGINT UNSIGNED', params: 'optional', autoIncrement: true },
        { name: 'TINYINT UNSIGNED', params: 'optional', autoIncrement: true },
        { name: 'SMALLINT UNSIGNED', params: 'optional', autoIncrement: true },
        { name: 'MEDIUMINT UNSIGNED', params: 'optional', autoIncrement: true },
        { name: 'VARCHAR', params: 'required', placeholder: '如 100', autoIncrement: false },
        { name: 'CHAR', params: 'optional', placeholder: '如 100', autoIncrement: false },
        { name: 'TEXT', params: 'none', autoIncrement: false },
        { name: 'DATETIME', params: 'optional', autoIncrement: false },
        { name: 'TIMESTAMP', params: 'optional', autoIncrement: false },
        { name: 'DATE', params: 'none', autoIncrement: false },
        { name: 'DECIMAL', params: 'optional', placeholder: '如 10,2', autoIncrement: false },
        { name: 'DECIMAL UNSIGNED', params: 'optional', placeholder: '如 10,2', autoIncrement: false },
        { name: 'FLOAT UNSIGNED', params: 'optional', autoIncrement: false },
        { name: 'DOUBLE UNSIGNED', params: 'optional', autoIncrement: false },
        { name: 'JSON', params: 'none', autoIncrement: false }
      ],
      databaseFields: [
        { key: 'charset', label: '字符集', type: 'select', required: false, default: 'utf8mb4', options: [{ value: 'utf8mb4', label: 'utf8mb4' }, { value: 'utf8', label: 'utf8' }, { value: 'latin1', label: 'latin1' }] },
        { key: 'collation', label: '排序规则', type: 'text', required: false, default: '', placeholder: '留空使用数据库默认，如 utf8mb4_general_ci' }
      ]
    },
    editor: { keywords: previewKeywords, functions: previewFunctions, identifierQuote: '\u0060' }
  };
  DRIVERS.mysql = mysql;
  DRIVER_LIST = [mysql];
  /* 预览静态 TREE 里的演示用 pg 徽标展示项：不在 DRIVER_LIST 中（不可新建/连接），空能力 */
  DRIVERS.pg = {
    id: 'pg', label: 'PostgreSQL', badge: { text: 'Pg', color: '#3f7fd6' }, defaultName: 'PostgreSQL@localhost', urlPrefix: null,
    namespaceLabel: 'Schema', connectionFields: [], capabilities: {}, ddl: { types: [], databaseFields: [] },
    editor: { keywords: [], functions: [], identifierQuote: '"' }
  };
  driversLoaded = true;
  driversError = '';
}

/* 真实模式：启动拉一次 list_drivers 并只存内存；失败不伪造能力，保留错误供 UI 降级 */
function loadDrivers() {
  if (!REAL_MODE) { installPreviewDrivers(); return Promise.resolve(DRIVER_LIST); }
  if (driversLoaded) return Promise.resolve(DRIVER_LIST);
  if (driversPromise) return driversPromise;
  driversPromise = Promise.resolve().then(function () { return api.listDrivers(); }).then(function (list) {
    DRIVERS = Object.create(null);
    DRIVER_LIST = [];
    (Array.isArray(list) ? list : []).forEach(function (d) {
      if (!d || typeof d !== 'object' || typeof d.id !== 'string' || !d.id) return;
      DRIVERS[d.id] = d;
      DRIVER_LIST.push(d);
    });
    driversLoaded = true;
    driversError = '';
    return DRIVER_LIST;
  }, function (e) {
    DRIVERS = Object.create(null);
    DRIVER_LIST = [];
    driversLoaded = true;
    driversError = errText(e);
    return DRIVER_LIST;
  });
  return driversPromise;
}

function driverOf(kind) {
  return (typeof kind === 'string' && kind && DRIVERS[kind]) ? DRIVERS[kind] : null;
}
/* 仅旧数据缺 kind 时兜底 mysql；后端 load_datasources 已迁移的条目始终带 kind */
function entryKind(entry) {
  return (entry && entry.kind) || 'mysql';
}
function capValue(kind, path) {
  var d = driverOf(kind);
  if (!d || !d.capabilities || typeof d.capabilities !== 'object') return undefined;
  var cur = d.capabilities, parts = String(path === undefined || path === null ? '' : path).split('.');
  for (var i = 0; i < parts.length; i++) {
    if (cur === null || cur === undefined || typeof cur !== 'object' || !Object.prototype.hasOwnProperty.call(cur, parts[i])) return undefined;
    cur = cur[parts[i]];
  }
  return cur;
}
/* 缺组/缺键/false/未知枚举一律不支持 */
function can(kind, path) {
  var v = capValue(kind, path);
  if (path === 'query.cancel') return v === 'serverSide' || v === 'betweenStatements';
  if (path === 'query.readonly') return v === 'serverTx' || v === 'sessionGuard' || v === 'keywordOnly';
  return v === true;
}
function driverLabel(kind) {
  var d = driverOf(kind);
  return d ? (d.label || d.id) : (kind ? String(kind) : '当前驱动');
}
function requireCap(kind, path, label) {
  if (can(kind, path)) return true;
  WB.toast('当前驱动（' + driverLabel(kind) + '）不支持' + (label || path), 'info', 2800);
  return false;
}
function currentDriverKind() {
  var tab = (typeof activeTab === 'function') ? activeTab() : null;
  if (tab) {
    if (tab.kind === 'table' && tab.conn && tab.conn.kind) return tab.conn.kind;
    if (tab.dsId) { var en = dsEntryById(tab.dsId); if (en) return entryKind(en); }
    if (tab.driverKind) return tab.driverKind;
  }
  var sel = (typeof state !== 'undefined' && state && state.selectedId && typeof nodeById !== 'undefined' && nodeById) ? nodeById[state.selectedId] : null;
  if (sel) {
    if (sel.kind === 'ds' && sel.driverKind) return sel.driverKind;
    if (sel.dsId) { var en2 = dsEntryById(sel.dsId); if (en2) return entryKind(en2); }
    if (sel.driverKind) return sel.driverKind;
  }
  if (typeof dsList !== 'undefined' && dsList && dsList.length) return entryKind(dsList[0]);
  return 'mysql';
}
function driverBadge(kind) {
  var d = driverOf(kind);
  if (!d) {
    var k = kind === undefined || kind === null ? '' : String(kind);
    return '<span class="dbadge dbadge--unknown" title="' + esc(k ? '未知驱动：' + k : '未知驱动') + '">?</span>';
  }
  var b = (d.badge && typeof d.badge === 'object') ? d.badge : {};
  var text = b.text ? String(b.text).slice(0, 3) : String(d.label || d.id || '?').slice(0, 2);
  var color = (typeof b.color === 'string' && /^#[0-9a-fA-F]{6}$/.test(b.color)) ? b.color : '#6b7280';
  return '<span class="dbadge" title="' + esc(d.label || d.id || '') + '" style="background:' + color + '">' + esc(text) + '</span>';
}

/* ---- 连接信封：kind + options，绑定用 db/defaultDb 等按调用附加，绝不写回 options ---- */
function connArgsOf(conn, extra) {
  conn = conn || {};
  var out = {
    kind: conn.kind || entryKind(conn),
    options: (conn.options && typeof conn.options === 'object') ? conn.options : {}
  };
  if (extra) Object.keys(extra).forEach(function (k) { out[k] = extra[k]; });
  return out;
}
function driverInvoke(cmd, args) {
  if (!TAURI) return Promise.reject(new Error('当前为浏览器预览，未连接桌面端'));
  try { return args === undefined ? TAURI.invoke(cmd) : TAURI.invoke(cmd, args); }
  catch (e) { return Promise.reject(e); }
}
/* Tauri invoke 薄封装：命令名与 kind/options 形状只在此集中 */
var api = {
  listDrivers: function () { return driverInvoke('list_drivers'); },
  loadDatasources: function () { return driverInvoke('load_datasources'); },
  saveDatasources: function (list) { return driverInvoke('save_datasources', { list: list }); },
  testConnection: function (conn) { return driverInvoke('test_connection', connArgsOf(conn)); },
  listDatabases: function (conn) { return driverInvoke('list_databases', connArgsOf(conn)); },
  listTables: function (conn, db) { return driverInvoke('list_tables', connArgsOf(conn, { db: db })); },
  listColumns: function (conn, db, table) { return driverInvoke('list_columns', connArgsOf(conn, { db: db, table: table })); },
  runQuery: function (conn, sql, defaultDb) { return driverInvoke('run_query', connArgsOf(conn, { sql: sql, defaultDb: defaultDb || '' })); },
  runReadonlyQuery: function (conn, sql, defaultDb) { return driverInvoke('run_readonly_query', connArgsOf(conn, { sql: sql, defaultDb: defaultDb || '' })); },
  txOpen: function (conn, defaultDb) { return driverInvoke('tx_open', connArgsOf(conn, { defaultDb: defaultDb || '' })); },
  txQuery: function (sessionId, sql) { return driverInvoke('tx_query', { sessionId: sessionId, sql: sql }); },
  txCommit: function (sessionId) { return driverInvoke('tx_commit', { sessionId: sessionId }); },
  txRollback: function (sessionId) { return driverInvoke('tx_rollback', { sessionId: sessionId }); },
  txResetAll: function () { return driverInvoke('tx_reset_all'); },
  cancelQuery: function () { return driverInvoke('cancel_query'); },
  tableMeta: function (args) { return driverInvoke('table_meta', args); },
  tableRows: function (args) { return driverInvoke('table_rows', args); },
  tableValues: function (args) { return driverInvoke('table_values', args); },
  tableApplyEdits: function (args) { return driverInvoke('table_apply_edits', args); },
  alterTable: function (args) { return driverInvoke('alter_table', args); },
  tableExportOpen: function (args) { return driverInvoke('table_export_open', args); },
  tableExportFetch: function (sessionId) { return driverInvoke('table_export_fetch', { sessionId: sessionId }); },
  tableExportClose: function (sessionId) { return driverInvoke('table_export_close', { sessionId: sessionId }); },
  splitSql: function (kind, sql) { return driverInvoke('split_sql', { kind: kind, sql: sql }); },
  explainQuery: function (conn, sql, defaultDb) { return driverInvoke('explain_query', connArgsOf(conn, { sql: sql, defaultDb: defaultDb || '' })); },
  quoteIdentifier: function (kind, parts) { return driverInvoke('quote_identifier', { kind: kind, parts: Array.isArray(parts) ? parts : [] }); },
  getTableDDL: function (conn, db, table) { return driverInvoke('get_table_ddl', connArgsOf(conn, { db: db, table: table })); },
  encodeSqlInsert: function (kind, target, columns, rows) { return driverInvoke('encode_sql_insert', { kind: kind, target: target, columns: columns, rows: rows }); },
  createDatabase: function (conn, spec, dryRun) { return driverInvoke('create_database', connArgsOf(conn, { spec: spec, dryRun: !!dryRun })); },
  createTable: function (conn, spec, dryRun) { return driverInvoke('create_table', connArgsOf(conn, { spec: spec, dryRun: !!dryRun })); }
};

/* ---- 通用表单字段：connectionFields / ddl.databaseFields 共用（text/password/number/select/namespaces） ---- */
function renderFields(container, fields, values, idPrefix) {
  var controls = Object.create(null);
  if (!container) return controls;
  container.innerHTML = '';
  var vals = (values && typeof values === 'object') ? values : {};
  idPrefix = idPrefix ? String(idPrefix) : '';
  (Array.isArray(fields) ? fields : []).forEach(function (f) {
    if (!f || typeof f !== 'object' || f.key === undefined || f.key === null) return;
    var key = String(f.key);
    var row = document.createElement('div');
    row.className = 'fm-row';
    var id = idPrefix + key;
    var label = document.createElement('label');
    label.setAttribute('for', id);
    label.textContent = (f.label !== undefined && f.label !== null) ? String(f.label) : key;
    row.appendChild(label);
    var hasVal = Object.prototype.hasOwnProperty.call(vals, key) && vals[key] !== undefined && vals[key] !== null;
    var fallback = (f.default !== undefined && f.default !== null) ? f.default : '';
    var el;
    if (f.type === 'select' || f.type === 'namespaces') {
      el = document.createElement('select');
      if (f.type === 'namespaces') {
        var nv = hasVal ? String(vals[key]) : '';
        var op = document.createElement('option');
        op.value = nv;
        op.textContent = nv || ((f.placeholder !== undefined && f.placeholder !== null && f.placeholder !== '') ? String(f.placeholder) : '先「测试连接」加载');
        el.appendChild(op);
        el.value = nv;
        el.disabled = true;
      } else {
        (Array.isArray(f.options) ? f.options : []).forEach(function (o) {
          var op2 = document.createElement('option');
          op2.value = (o && o.value !== undefined && o.value !== null) ? String(o.value) : '';
          op2.textContent = (o && o.label !== undefined && o.label !== null) ? String(o.label) : op2.value;
          el.appendChild(op2);
        });
        el.value = hasVal ? String(vals[key]) : String(fallback);
        if (el.selectedIndex < 0 && el.options.length) el.selectedIndex = 0;
      }
    } else {
      el = document.createElement('input');
      el.type = f.type === 'password' ? 'password' : (f.type === 'number' ? 'number' : 'text');
      if (f.type === 'number') el.step = 'any';
      if (f.type === 'password') el.autocomplete = 'off';
      if (f.placeholder !== undefined && f.placeholder !== null) el.placeholder = String(f.placeholder);
      el.value = hasVal ? String(vals[key]) : String(fallback);
    }
    if (id) el.id = id;
    if (f.required) el.required = true;
    controls[key] = el;
    row.appendChild(el);
    container.appendChild(row);
  });
  return controls;
}
function readFields(fields, controls) {
  var out = {};
  (Array.isArray(fields) ? fields : []).forEach(function (f) {
    if (!f || typeof f !== 'object' || f.key === undefined || f.key === null) return;
    var key = String(f.key);
    var el = controls ? controls[key] : null;
    if (!el) return;
    var raw = (el.value === undefined || el.value === null) ? '' : String(el.value);
    if (f.type === 'number') {
      var trimmed = raw.trim();
      var n = trimmed === '' ? NaN : Number(trimmed);
      if (isFinite(n)) out[key] = n;
      else if (typeof f.default === 'number') out[key] = f.default;
      else out[key] = raw;
    } else {
      out[key] = raw;
    }
  });
  return out;
}
function defaultsOf(fields) {
  var out = {};
  (Array.isArray(fields) ? fields : []).forEach(function (f) {
    if (!f || typeof f !== 'object' || f.key === undefined || f.key === null) return;
    var key = String(f.key);
    if (f.default !== undefined && f.default !== null) out[key] = f.default;
    else if (f.type === 'number') out[key] = 0;
    else if (f.type === 'select' && Array.isArray(f.options) && f.options.length && f.options[0]) out[key] = f.options[0].value;
    else out[key] = '';
  });
  return out;
}

/* ---- 能力门控：静态入口 [data-cap] 按当前驱动显示/禁用；标题原因不覆盖原 title ---- */
function syncCapabilities() {
  if (REAL_MODE && !driversLoaded) return;
  var kind = currentDriverKind();
  var reason = '当前驱动（' + driverLabel(kind) + '）不支持此功能';
  document.querySelectorAll('[data-cap]').forEach(function (el) {
    var paths = String(el.getAttribute('data-cap') || '').split(/\s+/).filter(Boolean);
    var ok = paths.length > 0 && paths.every(function (p) { return can(kind, p); });
    if (!Object.prototype.hasOwnProperty.call(el.dataset, 'capTitle')) el.dataset.capTitle = el.getAttribute('title') || '';
    var isMenu = el.classList.contains('wb-mi') || el.classList.contains('wb-grp') || !!el.closest('.wb-pop');
    if (isMenu) {
      el.hidden = !ok;
    } else {
      var busyBlocked = state.txBusy && el.dataset.cmd && ['commitTx', 'rollbackTx', 'tx:auto', 'tx:manual', 'tx:ro'].indexOf(el.dataset.cmd) >= 0;
      el.disabled = !ok || !!busyBlocked;
    }
    if (!ok) {
      el.setAttribute('title', reason);
    } else {
      var title = el.dataset.capTitle || '';
      if (paths.indexOf('query.readonly') >= 0) {
        var ro = capValue(kind, 'query.readonly');
        if (ro === 'sessionGuard') title = '只读模式：由会话/事务守卫限制写入（非服务器强制）';
        else if (ro === 'keywordOnly') title = '只读模式：仅按关键字限制写入（非服务器强制）';
      } else if (paths.indexOf('query.cancel') >= 0 && capValue(kind, 'query.cancel') === 'betweenStatements') {
        title = '停止执行（当前语句结束后生效）';
      }
      if (title) el.setAttribute('title', title); else el.removeAttribute('title');
    }
  });
  var stopBtn = document.getElementById('btnStop');
  if (stopBtn) {
    var cancelMode = capValue(kind, 'query.cancel');
    var cancelOk = can(kind, 'query.cancel');
    stopBtn.disabled = !state.running || !cancelOk;
    stopBtn.title = !cancelOk ? '当前驱动不支持取消查询' : (cancelMode === 'betweenStatements' ? '停止执行（当前语句结束后生效）' : '停止执行');
  }
}

if (typeof WB === 'object' && WB) {
  WB.can = function (path) { return can(currentDriverKind(), path); };
}
