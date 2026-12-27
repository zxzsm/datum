"use strict";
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
        db: typeof x.db === 'string' ? x.db : '', dsId: typeof x.dsId === 'string' ? x.dsId : '',
        driverKind: typeof x.driver === 'string' ? x.driver : '', tx: 'auto', txSession: null };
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
      if (tv.sort) tv.orderExpr = ''; /* 旧快照的 sort 优先（旧前端表头排序会同时写入派生 orderExpr），新契约两者互斥 */
      tv.loading = true; /* 占位：数据源加载完成后重新从数据库取数，不恢复任何行/未提交编辑 */
      /* _host/_port/_user 仅用于在数据源 id 变化后按连接身份找回密码（密码不落 localStorage）；hydrate 后删除 */
      t = { kind: 'table', name: (typeof x.name === 'string' && x.name) ? x.name : x.table, table: x.table, db: x.db,
        dsId: typeof x.dsId === 'string' ? x.dsId : '', driverKind: typeof x.driver === 'string' ? x.driver : '', conn: null, pendingRestore: true, dirty: false, tbl: tv,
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

/* 数据源配置就绪后：表页签按 dsId 找回连接并重新加载；旧快照的 _host/_port/_user 只从 entry.options 回退；找不到连接的表页签移除，不伪造数据 */
function hydrateSessionTabs() {
  if (!sessionHydrating) return;
  var changed = false;
  var activeT = state.tabs[state.active] || null;
  var kept = [];
  state.tabs.forEach(function (t) {
    if (!t.pendingRestore) { kept.push(t); return; }
    t.pendingRestore = false;
    var en = t.dsId ? dsList.filter(function (x) { return String(x.id) === String(t.dsId); })[0] : null;
    if (!en && t._host) {
      en = dsList.filter(function (x) {
        var o = (x.options && typeof x.options === 'object') ? x.options : {};
        return o.host === t._host && String(o.port) === String(t._port) && o.user === t._user;
      })[0] || null;
    }
    delete t._host; delete t._port; delete t._user;
    if (!en || !driverOf(entryKind(en))) { changed = true; return; }
    t.conn = connOfEntry(en);
    t.dsId = String(en.id);
    t.driverKind = entryKind(en);
    kept.push(t);
    loadTableData(t);
  });
  if (changed) {
    state.tabs = kept;
    var ai = activeT ? state.tabs.indexOf(activeT) : -1;
    state.active = ai >= 0 ? ai : Math.max(0, Math.min(state.active, state.tabs.length - 1));
  }
  state.tabs.forEach(function (t) {
    if (isConsoleTab(t) && t.dsId && !dsList.some(function (x) { return String(x.id) === String(t.dsId); })) {
      /* 失效 dsId：清空绑定并回退自动提交；不跨数据源兜底 */
      t.dsId = '';
      t.tx = 'auto';
      t.txSession = null;
    }
  });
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
        var co = (t.conn && t.conn.options && typeof t.conn.options === 'object') ? t.conn.options : {};
        return { kind: 'table', name: t.name, table: t.table, db: t.db, dsId: t.dsId || '',
          driver: t.driverKind || (t.conn && t.conn.kind) || '',
          /* 旧字段仅兼容旧快照/旧前端读取：值取自连接快照 options，不参与连接匹配 */
          host: (typeof co.host === 'string') ? co.host : '', port: (co.port === undefined || co.port === null) ? 0 : co.port, user: (typeof co.user === 'string') ? co.user : '',
          whereExpr: tv.whereExpr || '', orderExpr: tv.orderExpr || '', colFilters: tv.colFilters || {},
          sort: tv.sort ? { c: tv.sort.c, dir: tv.sort.dir } : null, limit: tv.limit, offset: tv.offset };
      }
      return { kind: 'console', name: t.name, sql: (t.model && t.model.getValue) ? t.model.getValue() : (t.sql || ''), db: t.db || '', dsId: t.dsId || '', driver: t.driverKind || '' };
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
  try { txResetGate = Promise.resolve(api.txResetAll()).catch(function () {}); } catch (e) { txResetGate = Promise.resolve(); }
}
