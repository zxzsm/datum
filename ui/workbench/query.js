"use strict";

/* ============ 执行引擎（前端模拟） ============ */
var runTimer = null;
if (typeof state !== 'undefined' && state) state.resolving = !!state.resolving;
/* Run/Explain 在途（异步解析目标 + 执行）期间禁用入口按钮：state.resolving 覆盖 resolveRunTarget 等待期，state.running 覆盖执行期 */
function syncRunControls() {
  var busy = !!state.running || !!state.resolving;
  var kind = currentDriverKind();
  document.querySelectorAll('[data-cmd="runQuery"]').forEach(function (el) { el.disabled = busy; });
  document.querySelectorAll('[data-cmd="explainQuery"]').forEach(function (el) { el.disabled = busy || !can(kind, 'query.explain'); });
  var stopBtn = document.getElementById('btnStop');
  if (stopBtn) stopBtn.disabled = !state.running || !can(kind, 'query.cancel');
}
/* 发起时快照：tab、连接条目、命名空间绑定。异步解析恢复后必须仍是同一 tab 且仍 active、未 busy、连接未变，否则丢弃 */
function runOriginSnapshot() {
  var tab = activeTab();
  var en = activeConn();
  return { tab: tab, en: en, db: String((tab && tab.db) || ''), dsId: String((tab && tab.dsId !== undefined && tab.dsId !== null) ? tab.dsId : '') };
}
function runOriginValid(snap) {
  var tab = snap && snap.tab;
  if (!tab || state.tabs.indexOf(tab) < 0 || activeTab() !== tab) return false;
  if (state.running || state.txBusy) return false;
  if (activeConn() !== snap.en) return false;
  return String(tab.db || '') === snap.db && String((tab.dsId !== undefined && tab.dsId !== null) ? tab.dsId : '') === snap.dsId;
}
/* 新建库/新建表或数据源模态打开（含 DDL 在途）时，全局快捷键与 runQuery 一律不触发后台控制台 SQL */
function anyModalOpen() {
  var ds = document.getElementById('dsMask'), dm = document.getElementById('ddlMask'), am = document.getElementById('alterMask');
  return !!((ds && ds.classList.contains('is-open')) || (dm && dm.classList.contains('is-open')) || (am && am.classList.contains('is-open')) || (typeof ddl !== 'undefined' && ddl && ddl.submitting));
}
async function runQuery() {
  if (anyModalOpen()) return;
  if (!requireConsoleTab()) return;
  if (state.running || state.resolving) return;
  if (!activeTab()) { WB.toast('没有控制台，先新建查询控制台', 'info'); return; }
  var snap = runOriginSnapshot();
  state.resolving = true;
  syncRunControls();
  try {
    var target = await resolveRunTarget();
    if (!runOriginValid(snap)) return;
    if (!target) { if (!resolveRunTarget._toasted) WB.toast('当前没有可执行的 SQL 语句', 'info', 2400); return; }
    execConsoleSql(target, false);
  } finally {
    state.resolving = false;
    syncRunControls();
  }
}
/* Explain：真实模式调后端 explain_query（单条语句；独立只读短会话，不触碰手动事务）；不再改写 SQL 加 EXPLAIN 前缀。
   预览模式仅用旧 JS 模拟切分（preview only）。一次只允许一条可执行语句，多语句直接拒绝。 */
async function explainQuery() {
  if (anyModalOpen()) return;
  if (!requireConsoleTab()) return;
  if (state.running || state.resolving) return;
  if (!activeTab()) { WB.toast('没有控制台，先新建查询控制台', 'info'); return; }
  if (!requireCap(currentDriverKind(), 'query.explain', '执行计划（EXPLAIN）')) return;
  var snap = runOriginSnapshot();
  var tab = snap.tab, en = snap.en;
  state.resolving = true;
  syncRunControls();
  try {
    var target = await resolveRunTarget();
    if (!runOriginValid(snap)) return;
    if (!target) { if (!resolveRunTarget._toasted) WB.toast('当前没有可执行的 SQL 语句', 'info', 2400); return; }
    if (!REAL_MODE) {
      /* preview only：浏览器预览的模拟计划 */
      var pstmts = splitSqlStatements(target);
      if (pstmts.length > 1) { WB.toast('解释执行计划一次只能执行一条语句', 'info', 2800); return; }
      if (!pstmts.length) { WB.toast('当前没有可执行的 SQL 语句', 'info', 2400); return; }
      execConsoleSql(target, true);
      return;
    }
    if (state.txBusy) { WB.toast('事务操作进行中，请稍候', 'info', 2200); return; }
    if (!en) {
      setBand('warning', '未连接', ['尚无数据源'], true);
      setCheck('warn', '请先创建数据源');
      WB.toast('请先新建数据源：左上角 ＋ → 数据源', 'danger', 4200);
      return;
    }
    var conn = connOfEntry(en), dk = conn.kind;
    var defDb = snap.db;
    var stmts;
    try { stmts = await api.splitSql(dk, target); } catch (e) {
      if (!runOriginValid(snap)) return;
      WB.toast('解析 SQL 失败：' + shortErr(errText(e)), 'danger', 4200);
      return;
    }
    if (!runOriginValid(snap)) return;
    if (!stmts || !stmts.length) { WB.toast('当前没有可执行的 SQL 语句', 'info', 2400); return; }
    if (stmts.length > 1) { WB.toast('解释执行计划一次只能执行一条语句', 'info', 2800); return; }
    recordQueryHistory(target);
    state.running = true;
    state.cancelling = false;
    state.runConn = conn;
    btnRun.classList.add('is-running');
    syncRunControls();
    setBand('warning', '正在生成执行计划…', ['等待结果'], true);
    paneOut.innerHTML = '';
    api.explainQuery(conn, stmts[0].text, defDb).then(function (res) {
      if (state.cancelling) { realStopped(); return; }
      if (activeTab() !== tab) return;
      renderRealResults(res && typeof res === 'object' ? [res] : [], true);
    }).catch(function (e) {
      var msg = String(e);
      if (state.cancelling) { realStopped(); return; }
      if (activeTab() !== tab) { notify('err', '执行计划生成失败', tabText(tab) + ' · ' + msg.split('\n')[0]); return; }
      runRealFail(msg);
    }).finally(function () {
      state.cancelling = false; state.runConn = null; stopRunUI(); updateSbTx();
    });
  } finally {
    state.resolving = false;
    syncRunControls();
  }
}
/* runQuery 与 explainQuery 共用：按真实/模拟模式分流；R6 历史只在真正执行前记录（校验通过后）。 */
function execConsoleSql(sql, explain) {
  if (REAL_MODE) { runReal(sql); return; }
  /* preview only：以下为浏览器预览模拟执行 */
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
  syncRunControls();
  setBand('warning', '正在执行…', ['等待结果'], true);
  paneOut.innerHTML = '';
  runTimer = setTimeout(function () { finishRun(sql, explain === true); }, 220);
}

function stopRunUI() {
  state.running = false;
  if (runTimer) { clearTimeout(runTimer); runTimer = null; }
  btnRun.classList.remove('is-running');
  syncRunControls();
}

/* preview only：浏览器预览模拟查询的表名提取 */
function extractTable(code) {
  var m = code.match(/FROM\s+`?(\w+)`?\s*\.\s*`?(\w+)`?/i);
  if (m) return m[2].toLowerCase();
  m = code.match(/FROM\s+`?(\w+)`?/i);
  return m ? m[1].toLowerCase() : null;
}

/* preview only：以下模拟常量/执行器仅用于浏览器预览；真实模式走 Tauri 后端命令 */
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
/* preview only：模拟计划结果（真实模式由 explain_query 生成） */
function simExplain(now, tab) {
  return {
    ok: true, kind: 'explain', ms: 1.8,
    outs: [['[' + now + '] EXPLAIN · 1.8 ms · 未执行数据修改', 'msg-ok']],
    band: ['success', '计划已生成', ['扫描 1,284,920 行（预估）', '1.8 ms', '无写入']],
    check: ['ok', '未检测到语法问题'],
    toast: ['执行计划已生成', 'success'],
    notify: ['info', '执行计划已生成', '模拟执行计划 · 1.8 ms · 无写入 · ' + tab]
  };
}
/* preview only：单条语句模拟：返回 { ok, kind, outs, band, check, toast, notify, dataset?, rows?, ms?, slow?, affected? } */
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
    return simExplain(now, tab);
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
/* preview only：浏览器预览的模拟执行收尾 */
function finishRun(sql, forceExplain) {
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
  /* R8：Explain 按钮（forceExplain）或整批仅 1 条手写 EXPLAIN 才走计划分支（均为 preview only 模拟） */
  var onlyExplain = forceExplain === true || (stmts.length === 1 && isExplainSql(sql));
  var results = [], totalMs = 0, totalRows = 0, affected = 0, hasDml = false, hasSlow = false;
  var notes = [];
  var single = stmts.length === 1 ? null : undefined;
  var fail = null;
  for (var i = 0; i < stmts.length; i++) {
    var r = forceExplain ? simExplain(now, tab) : simStatement(stmts[i].text, now, tab);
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
    var cancelKind = (state.runConn && state.runConn.kind) || currentDriverKind();
    if (!can(cancelKind, 'query.cancel')) { WB.toast('当前驱动不支持取消查询', 'info', 2600); return; }
    state.cancelling = true;
    setBand('warning', '正在停止…', ['发送取消请求'], true);
    var en = state.runConn || activeConn(); /* 以发起执行时的连接为准（切换 tab 后仍能停对查询） */
    if (!en) { state.cancelling = false; stopRunUI(); return; }
    api.cancelQuery().catch(function (e) {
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

function selDbInfo() {
  /* 树选中节点向上找：最近 namespace 层 = 命名空间，最近 ds 层 = 数据源 id */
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
  var db = null, dsId = null, driverKind = '';
  (path || []).forEach(function (m) {
    if (m.kind === 'namespace') db = m.namespace || m.label || null;
    if (m.kind === 'ds') {
      dsId = (m.dsId !== undefined && m.dsId !== null) ? String(m.dsId) : String(m.id).replace(/^rds-/, '');
      if (m.driverKind) driverKind = m.driverKind;
    }
    if (!driverKind && m.driverKind) driverKind = m.driverKind;
  });
  return { db: db, dsId: dsId, driverKind: driverKind };
}
function findDsEntry() {
  /* 连接来源：树选中节点向上找 ds 层 → 对应 dsList 条目；无选中 → 第一个条目 */
  var info = selDbInfo();
  var entry = info.dsId ? dsEntryById(info.dsId) : null;
  return entry || dsList[0] || null;
}
function activeConn() {
  /* 当前控制台所用连接：tab 绑定的数据源 → 退回树选中/第一条 */
  var tab = activeTab();
  if (tab && tab.dsId) return dsEntryById(tab.dsId);
  return findDsEntry();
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

function runReal(sql) {
  var tab = activeTab();
  if (!isConsoleTab(tab)) return;
  /* 空 SQL 在 state.running / tx_open 之前拦下，避免手动模式先开会话留下空事务 */
  if (sql === null || sql === undefined || !String(sql).trim()) { WB.toast('没有可执行的 SQL', 'warning', 2400); return; }
  if (state.txBusy) { WB.toast('事务操作进行中，请稍候', 'info', 2200); return; }
  var en = activeConn();
  if (!en) {
    setBand('warning', '未连接', ['尚无数据源'], true);
    setCheck('warn', '请先创建数据源');
    WB.toast('请先新建数据源：左上角 ＋ → 数据源', 'danger', 4200);
    return;
  }
  var conn = connOfEntry(en);
  var connKind = conn.kind;
  /* 顶层 defaultDb 是本次调用的命名空间绑定（不写回 options）；空则由驱动使用 options 默认命名空间 */
  var defDb = (tab && tab.db) ? tab.db : '';
  var txMode = tab.tx || 'auto';
  if (txMode === 'manual' && !can(connKind, 'transaction.manual')) txMode = 'auto';
  if (txMode === 'ro' && !can(connKind, 'query.readonly')) {
    WB.toast('当前驱动（' + driverLabel(connKind) + '）不支持只读模式', 'info', 2800);
    return;
  }
  /* R6：所有前置校验（空/无可执行/txBusy/无数据源）通过，确实要 invoke 之前才记历史 */
  recordQueryHistory(sql);
  state.running = true;
  state.cancelling = false;
  state.runConn = conn;
  btnRun.classList.add('is-running');
  syncRunControls();
  setBand('warning', '正在执行…', ['等待结果'], true);
  paneOut.innerHTML = '';
  var p, txAborted = false, txSid = null;
  var startDb = String(tab.db || ''), startDsId = String(tab.dsId == null ? '' : tab.dsId);
  if (txMode === 'manual') {
    /* 手动事务：本 tab 没有会话先 tx_open，再在会话连接上 tx_query；语句失败会话保持 */
    if (tab.txSession) {
      txSid = tab.txSession;
      p = api.txQuery(tab.txSession, sql);
    } else {
      /* 等启动时的遗留事务清理结束后再开新会话，避免旧页面刷新残留的行锁挡住 tx_open */
      p = txResetGate.then(function () { return api.txOpen(conn, defDb); }).then(function (sid) {
        /* resolve 时复核：发起 tab 仍在、仍为手动模式、未被取消、库/schema 绑定未变（R2）；否则立即 best-effort 回滚丢弃会话 */
        if (state.tabs.indexOf(tab) < 0 || tab.tx !== 'manual' || state.cancelling ||
            String(tab.db || '') !== startDb || String(tab.dsId == null ? '' : tab.dsId) !== startDsId) {
          txAborted = true;
          try { api.txRollback(sid).catch(function () {}); } catch (x) { /* ignore */ }
          return [];
        }
        tab.txSession = sid;
        txSid = sid;
        updateSbTx();
        return api.txQuery(sid, sql);
      });
    }
  } else if (txMode === 'ro') {
    p = api.runReadonlyQuery(conn, sql, defDb);
  } else {
    p = api.runQuery(conn, sql, defDb);
  }
  p.then(function (stmts) {
    if (state.cancelling) { realStopped(); return; }
    if (txAborted) { if (activeTab() === tab) clearResults(); updateSbTx(); return; } /* tx_open 返回后会话已回滚丢弃：不渲染“已执行”假成功，清旧结果 */
    if (activeTab() !== tab) { updateSbTx(); return; } /* 发起 tab 已不是当前页：不把结果画到别的页签 */
    renderRealResults(stmts || [], false);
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

/* 真实 EXPLAIN 结果 → 执行计划面板里的通用只读表 */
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
            cols: (s.columns || []).map(function (c) { return { name: c.name, type: c.ty, kind: c.kind || 'text' }; }),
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
