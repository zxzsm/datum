"use strict";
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
/* ============ 编辑器（Monaco vendor）============ */
var ed = null, monacoReady = false, emptyModel = null;

function edValue() { return ed ? ed.getValue() : ''; }
function edSetValue(v) { if (ed) ed.setValue(v); }
function edFocus() { if (ed) ed.focus(); }

/* ============ preview only：浏览器预览的旧 JS 切分/首词/EXPLAIN 判定（真实执行一律调用后端 split_sql） ============ */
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
/* 光标/选区定位（Phase 1 新规则）：stmts 为后端 split_sql 的 trim 后半开区间 [start,end)。
   落在语句区间内命中该句；区间之间/分号后空白归下一句；无下一句归最后一句；空列表返回 null。 */
function locateSqlStatement(stmts, offset, sql) {
  if (!stmts.length) return null;
  var i;
  for (i = 0; i < stmts.length; i++) if (offset >= stmts[i].start && offset < stmts[i].end) return stmts[i];
  for (i = 0; i < stmts.length; i++) if (stmts[i].start >= offset) return stmts[i];
  return stmts[stmts.length - 1];
}
/* 执行目标（async）：存在选区（rawSel.length>0）→ 只执行选中原文 trim 后的文本，先经后端 split_sql 验证可执行；
   全空白/纯注释/空壳选区返回 null 并提示，绝不回退光标。无选区（rawSel===''）按新规则用光标定位语句。
   真实模式调用后端 split_sql(kind, text)；!REAL_MODE 才走上方 preview only 的旧 JS 切分。 */
async function resolveRunTarget() {
  resolveRunTarget._toasted = false;
  var text, offset = null, pos = null;
  var tab = activeTab();
  var en = (typeof activeConn === 'function') ? activeConn() : null;
  var kind = en ? entryKind(en) : ((tab && tab.driverKind) || currentDriverKind());
  if (ed) {
    var selObj = ed.getSelection ? ed.getSelection() : null;
    var rawSel = ed.getSelectedValue ? (ed.getSelectedValue() || '') : '';
    var model = ed.getModel ? ed.getModel() : null;
    if (!rawSel && selObj && model && model.getValueInRange) rawSel = model.getValueInRange(selObj) || '';
    if (rawSel.length > 0) {
      var sel = String(rawSel).trim();
      if (sel) {
        if (!REAL_MODE) { if (splitSqlStatements(sel).length) return sel; }
        else {
          try {
            var selStmts = await api.splitSql(kind, sel);
            if (selStmts && selStmts.length) return sel;
          } catch (e) {
            resolveRunTarget._toasted = true;
            WB.toast('解析 SQL 失败：' + shortErr(errText(e)), 'danger', 3600);
            return null;
          }
        }
      }
      resolveRunTarget._toasted = true;
      WB.toast('当前没有可执行的 SQL 语句', 'info', 2400);
      return null;
    }
    text = model && model.getValue ? model.getValue() : edValue();
    pos = ed.getPosition ? ed.getPosition() : (selObj && selObj.getEndPosition ? selObj.getEndPosition() : null);
    if (!pos && selObj && selObj.positionLineNumber) pos = { lineNumber: selObj.positionLineNumber, column: selObj.positionColumn };
    if (model && pos && model.getOffsetAt) offset = model.getOffsetAt(pos);
  } else {
    text = isConsoleTab(tab) ? String(tab.sql || '') : '';
  }
  if (!REAL_MODE) {
    /* preview only：旧 JS 切分仅用于浏览器预览 */
    var stmts = splitSqlStatements(text);
    if (!stmts.length) return null;
    var stmt = locateSqlStatement(stmts, offset == null ? String(text).length : offset, text);
    return stmt ? stmt.text : null;
  }
  try {
    var list = await api.splitSql(kind, text == null ? '' : String(text));
    if (!list || !list.length) return null;
    var hit = locateSqlStatement(list, offset == null ? String(text).length : offset, text);
    return hit ? hit.text : null;
  } catch (e) {
    resolveRunTarget._toasted = true;
    WB.toast('解析 SQL 失败：' + shortErr(errText(e)), 'danger', 3600);
    return null;
  }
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

/* ============ SQL 提示（dsId+namespace 感知，数据来自树；不按同名库跨源匹配）============ */
function findNamespaceNode(dsId, ns) {
  var hit = null, ciHit = null;
  (function walk(nodes) {
    (nodes || []).forEach(function (n) {
      if (hit) return;
      if (n.kind === 'namespace' && (n.namespace || n.label) === ns && (!dsId || String(n.dsId || '') === String(dsId))) { hit = n; return; }
      if (n.kind === 'namespace' && !ciHit && String(n.namespace || n.label || '').toLowerCase() === String(ns == null ? '' : ns).toLowerCase() && (!dsId || String(n.dsId || '') === String(dsId))) { ciHit = n; }
      if (n.children) walk(n.children);
    });
  })(TREE);
  return hit || ciHit;
}
function sqlUnquoteIdent(raw) {
  raw = String(raw || '');
  var q = raw.charAt(0);
  if (raw.length >= 2 && (q === '"' || q === '`') && raw.charAt(raw.length - 1) === q) return raw.slice(1, -1).split(q + q).join(q);
  return raw;
}
function sqlCiEq(a, b) { return String(a == null ? '' : a).toLowerCase() === String(b == null ? '' : b).toLowerCase(); }

/* 轻量 SQL 词法：只为补全解析 FROM/JOIN 别名与表引用；跳过字符串/注释/美元引用，保留引号标识符与字符偏移 */
function sqlTokenize(s) {
  s = String(s == null ? '' : s);
  var toks = [], i = 0, n = s.length, inLiteral = false;
  function identStart(c) { var k = c.charCodeAt(0); return c === '_' || c === '$' || (k >= 65 && k <= 90) || (k >= 97 && k <= 122) || k > 127; }
  function identPart(c) { var k = c.charCodeAt(0); return identStart(c) || (k >= 48 && k <= 57); }
  while (i < n) {
    var c = s.charAt(i);
    if (isSqlWs(c)) { i++; continue; }
    if (c === '-' && s.charAt(i + 1) === '-' && isDashComment(s, i)) {
      i += 2; while (i < n && s.charAt(i) !== '\n') i++;
      if (i >= n) inLiteral = true;
      continue;
    }
    if (c === '#') {
      i++; while (i < n && s.charAt(i) !== '\n') i++;
      if (i >= n) inLiteral = true;
      continue;
    }
    if (c === '/' && s.charAt(i + 1) === '*') {
      i += 2;
      var bClosed = false;
      while (i < n) { if (s.charAt(i) === '*' && s.charAt(i + 1) === '/') { i += 2; bClosed = true; break; } i++; }
      if (!bClosed) { inLiteral = true; i = n; }
      continue;
    }
    if (c === "'") {
      i++;
      var sClosed = false;
      while (i < n) {
        var sc = s.charAt(i);
        if (sc === '\\') { i += 2; continue; }
        if (sc === "'") { if (s.charAt(i + 1) === "'") { i += 2; continue; } i++; sClosed = true; break; }
        i++;
      }
      if (!sClosed) { inLiteral = true; i = n; }
      continue;
    }
    if (c === '"' || c === '`') {
      var q = c, start = i, qClosed = false;
      i++;
      while (i < n) {
        if (s.charAt(i) === q) { if (s.charAt(i + 1) === q) { i += 2; continue; } i++; qClosed = true; break; }
        i++;
      }
      if (!qClosed) { inLiteral = true; i = n; continue; }
      toks.push({ type: 'ident', v: s.slice(start + 1, i - 1).split(q + q).join(q), raw: s.slice(start, i), start: start, end: i });
      continue;
    }
    if (c === '$') {
      var dm = /^\$([A-Za-z_][A-Za-z0-9_]*)?\$/.exec(s.slice(i));
      if (dm) {
        var tag = dm[0], endTag = s.indexOf(tag, i + tag.length);
        if (endTag < 0) { inLiteral = true; i = n; } else { i = endTag + tag.length; }
        continue;
      }
    }
    if (c >= '0' && c <= '9') {
      var ns0 = i; i++;
      while (i < n && /[0-9A-Za-z_.]/.test(s.charAt(i))) i++;
      toks.push({ type: 'num', v: s.slice(ns0, i), start: ns0, end: i });
      continue;
    }
    if (identStart(c)) {
      var ws0 = i; i++;
      while (i < n && identPart(s.charAt(i))) i++;
      toks.push({ type: 'word', v: s.slice(ws0, i), start: ws0, end: i });
      continue;
    }
    toks.push({ type: 'punct', v: c, start: i, end: i + 1 });
    i++;
  }
  return { tokens: toks, inLiteral: inLiteral };
}
var SQL_NOT_ALIAS = (function (list) { var o = {}; list.split(' ').forEach(function (w) { o[w] = 1; }); return o; })('WHERE GROUP ORDER HAVING LIMIT OFFSET UNION INTERSECT EXCEPT JOIN INNER LEFT RIGHT FULL OUTER CROSS NATURAL STRAIGHT_JOIN ON USING SET VALUES SELECT FROM FOR LOCK WINDOW FETCH RETURNING INTO DUPLICATE UPDATE DELETE INSERT PARTITION USE FORCE IGNORE INDEX KEY AS ASC DESC AND OR NOT NULL IS IN LIKE BETWEEN EXISTS CASE WHEN THEN ELSE END DISTINCT ALL ANY SOME WITH RECURSIVE LATERAL OVER');
var SQL_FROM_END = (function (list) { var o = {}; list.split(' ').forEach(function (w) { o[w] = 1; }); return o; })('WHERE GROUP ORDER HAVING LIMIT OFFSET UNION INTERSECT EXCEPT WINDOW FETCH FOR RETURNING LOCK');

/* 解析当前语句内 FROM/JOIN（含逗号连接、嵌套子查询里的基表）→ [{alias, table, namespace, scope}]；派生别名不产出 */
function sqlCollectTableRefs(stmtText) {
  var toks = sqlTokenize(stmtText).tokens, refs = [];
  function isP(t, c) { return t && t.type === 'punct' && t.v === c; }
  function isIdentTok(t) { return t && (t.type === 'word' || t.type === 'ident'); }
  function isReserved(t) { return t && t.type === 'word' && SQL_NOT_ALIAS[t.v.toUpperCase()]; }
  function matchParen(open) {
    var depth = 0;
    for (var k = open; k < toks.length; k++) {
      if (isP(toks[k], '(')) depth++;
      else if (isP(toks[k], ')')) { depth--; if (depth === 0) return k; }
    }
    return -1;
  }
  function charScope(lo, hi) {
    return { lo: (lo < toks.length && toks[lo]) ? toks[lo].start : stmtText.length, hi: (hi > 0 && toks[hi - 1]) ? toks[hi - 1].end : 0 };
  }
  function parseRef(j) {
    if (j >= toks.length) return { ref: null, next: j };
    if (isP(toks[j], '(')) {
      var close = matchParen(j);
      if (close < 0) return { ref: null, next: toks.length };
      var nx = close + 1;
      if (toks[nx] && toks[nx].type === 'word' && toks[nx].v.toUpperCase() === 'AS') nx++;
      if (isIdentTok(toks[nx]) && !isReserved(toks[nx])) nx++;
      return { ref: null, next: nx, sub: { lo: j + 1, hi: close } };
    }
    if (!isIdentTok(toks[j]) || isReserved(toks[j])) return { ref: null, next: j };
    var parts = [toks[j].v], k = j + 1;
    while (isP(toks[k], '.') && isIdentTok(toks[k + 1])) { parts.push(toks[k + 1].v); k += 2; }
    var table = parts[parts.length - 1], ns = parts.length >= 2 ? parts[parts.length - 2] : '';
    var next = k, alias = '';
    if (toks[next] && toks[next].type === 'word' && toks[next].v.toUpperCase() === 'AS') {
      if (isIdentTok(toks[next + 1]) && !isReserved(toks[next + 1])) { alias = toks[next + 1].v; next += 2; } else next += 1;
    } else if (isIdentTok(toks[next]) && !isReserved(toks[next])) {
      alias = toks[next].v; next += 1;
    }
    return { ref: { alias: alias, table: table, namespace: ns, scope: null }, next: next };
  }
  function scanRefs(lo, hi, allowFrom, scope) {
    var i = lo;
    while (i < hi) {
      var t = toks[i];
      if (isP(t, '(')) {
        var close = matchParen(i);
        if (close < 0 || close >= hi) { i++; continue; }
        var q = i + 1;
        while (q < close && isP(toks[q], '(')) q++;
        var isSub = toks[q] && toks[q].type === 'word' && /^(SELECT|WITH)$/i.test(toks[q].v);
        if (isSub) scanRefs(i + 1, close, true, charScope(i + 1, close));
        i = close + 1;
        continue;
      }
      if (allowFrom && t && t.type === 'word') {
        var up = t.v.toUpperCase();
        if (up === 'FROM') {
          var j = i + 1, expecting = true;
          while (j < hi) {
            var tt = toks[j];
            if (expecting) {
              var r = parseRef(j);
              if (r.sub) scanRefs(r.sub.lo, r.sub.hi, true, charScope(r.sub.lo, r.sub.hi));
              if (r.ref) { r.ref.scope = scope; refs.push(r.ref); }
              if (r.next <= j) { j++; expecting = false; continue; }
              j = r.next; expecting = false; continue;
            }
            if (isP(tt, ',')) { expecting = true; j++; continue; }
            if (tt && tt.type === 'word') {
              var tu = tt.v.toUpperCase();
              if (tu === 'JOIN' || tu === 'STRAIGHT_JOIN') { expecting = true; j++; continue; }
              if (SQL_FROM_END[tu]) break;
            }
            if (isP(tt, '(')) {
              var cl = matchParen(j);
              if (cl < 0 || cl >= hi) { j++; continue; }
              var q2 = j + 1;
              while (q2 < cl && isP(toks[q2], '(')) q2++;
              if (toks[q2] && toks[q2].type === 'word' && /^(SELECT|WITH)$/i.test(toks[q2].v)) scanRefs(j + 1, cl, true, charScope(j + 1, cl));
              j = cl + 1; continue;
            }
            j++;
          }
          i = j > i ? j : i + 1;
          continue;
        }
        if (up === 'JOIN' || up === 'STRAIGHT_JOIN') {
          var r2 = parseRef(i + 1);
          if (r2.sub) scanRefs(r2.sub.lo, r2.sub.hi, true, charScope(r2.sub.lo, r2.sub.hi));
          if (r2.ref) { r2.ref.scope = scope; refs.push(r2.ref); }
          i = r2.next > i ? r2.next : i + 1;
          continue;
        }
      }
      i++;
    }
  }
  scanRefs(0, toks.length, true, { lo: 0, hi: stmtText.length });
  return refs;
}
function sqlPickAliasRef(refs, qualLower, cursorLocal) {
  var hit = null, best = 0;
  for (var i = 0; i < refs.length; i++) {
    var r = refs[i];
    if (!r.alias || r.alias.toLowerCase() !== qualLower) continue;
    var sc = r.scope || { lo: 0, hi: Infinity };
    if (cursorLocal < sc.lo || cursorLocal > sc.hi) continue;
    var width = sc.hi - sc.lo;
    if (!hit || width < best) { hit = r; best = width; }
  }
  return hit;
}
function findTableNodeIn(nsNode, table) {
  var hit = null, ciHit = null, want = String(table || '');
  function walk(nodes) {
    (nodes || []).forEach(function (n) {
      if (hit) return;
      if (n.kind === 'table') {
        if (n.label === want) { hit = n; return; }
        if (!ciHit && sqlCiEq(n.label, want)) ciHit = n;
        return;
      }
      if (n.kind === 'folder' && n.children) walk(n.children);
    });
  }
  if (nsNode) walk(nsNode.children);
  return hit || ciHit;
}
function sqlLoadChildren(n) {
  return new Promise(function (resolve, reject) {
    ensureChildren(n, function (err) { if (err) reject(err); else resolve(); }, true);
  });
}
function sqlLoadTargetColumns(dsId, ns, table, conn) {
  var nsNode = ns ? findNamespaceNode(dsId, ns) : null;
  if (!nsNode) {
    if (!REAL_MODE || !conn || !ns || !table) return Promise.resolve(null);
    return api.listColumns(conn, ns, table).then(function (cs) {
      var fallbackCols = (cs || []).map(function (c) { return { label: c.name, type: c.ty || '' }; });
      return fallbackCols.length ? fallbackCols : null;
    }, function () { return null; });
  }
  return sqlLoadChildren(nsNode).then(function () {
    var tn = findTableNodeIn(nsNode, table);
    if (!tn) return null;
    return sqlLoadChildren(tn).then(function () {
      var cols = [];
      (tn.children || []).forEach(function (c) { if (c.kind === 'column') cols.push({ label: c.label, type: c.type || '' }); });
      return cols.length ? cols : null;
    });
  }, function () { return null; });
}
function sqlResolveColumns(ctx, tab) {
  var dsId = tab && tab.dsId ? String(tab.dsId) : '';
  var db = tab && tab.db ? tab.db : (REAL_MODE ? '' : state.schema);
  var refs = sqlCollectTableRefs(ctx.stmtText);
  var qLower = String(ctx.qual || '').toLowerCase();
  var aliasRef = sqlPickAliasRef(refs, qLower, ctx.cursorLocal);
  var targets = [];
  if (aliasRef) {
    targets.push({ ns: aliasRef.namespace || db, table: aliasRef.table });
  } else {
    if (db) targets.push({ ns: db, table: ctx.qual });
    for (var i = 0; i < refs.length; i++) {
      var r = refs[i];
      if (r.table.toLowerCase() !== qLower) continue;
      var ns = r.namespace || db;
      if (!ns) continue;
      var dup = false;
      for (var k = 0; k < targets.length; k++) if (sqlCiEq(targets[k].ns, ns) && sqlCiEq(targets[k].table, r.table)) { dup = true; break; }
      if (!dup) targets.push({ ns: ns, table: r.table });
    }
  }
  var en = dsId ? dsEntryById(dsId) : null;
  var fallbackConn = (REAL_MODE && en) ? connOfEntry(en) : null;
  var p = Promise.resolve(null);
  targets.forEach(function (t) {
    p = p.then(function (found) {
      if (found || !t.ns) return found;
      return sqlLoadTargetColumns(dsId, t.ns, t.table, fallbackConn);
    });
  });
  return p.then(function (found) { return found || []; });
}
function sqlCompletionContext(model, pos) {
  var full = model.getValue();
  var selRange = null, selRaw = '', selMatch = null;
  if (ed && ed.getModel && ed.getModel() === model && ed.getSelection) {
    var curSel = ed.getSelection();
    if (curSel && curSel.startLineNumber === curSel.endLineNumber && curSel.startColumn !== curSel.endColumn) {
      selRange = curSel; selRaw = model.getValueInRange(curSel);
      selMatch = /^\s*(`[^`]+`|"[^"]+"|[A-Za-z_][\w$]*)\.\s*\*\s*$/.exec(selRaw);
    }
  }
  var selOff = selMatch ? model.getOffsetAt({ lineNumber: selRange.startLineNumber, column: selRange.startColumn }) : null;
  var offset = selOff != null ? selOff : model.getOffsetAt(pos);
  var stmts = splitSqlStatements(full);
  var stmt = locateSqlStatement(stmts, offset, full);
  if (!stmt) return null;
  var raw = full.slice(stmt.start, stmt.end), stmtText = stmt.text;
  var lead = raw.indexOf(stmtText);
  if (lead < 0) lead = 0;
  var base = stmt.start + lead;
  var cursorLocal = Math.max(0, Math.min(stmtText.length, offset - base));
  if (selMatch) {
    return { stmtText: stmtText, cursorLocal: cursorLocal, qual: sqlUnquoteIdent(selMatch[1]), rawQual: selMatch[1], mode: 'expand', partial: false, insertRange: selRange };
  }
  var tk = sqlTokenize(stmtText.slice(0, cursorLocal));
  if (tk.inLiteral) return { suppress: true };
  var ts = tk.tokens;
  function isP(t, c) { return t && t.type === 'punct' && t.v === c; }
  function isIdentTok(t) { return t && (t.type === 'word' || t.type === 'ident'); }
  var last = ts[ts.length - 1];
  var mode = null, qualTok = null, lastTok = null, partial = false;
  if (last && isP(last, '*') && ts.length >= 3 && isP(ts[ts.length - 2], '.') && isIdentTok(ts[ts.length - 3])) {
    mode = 'expand'; qualTok = ts[ts.length - 3]; lastTok = last;
  } else if (last && isP(last, '.') && ts.length >= 2 && isIdentTok(ts[ts.length - 2])) {
    mode = 'columns'; qualTok = ts[ts.length - 2]; lastTok = last; partial = false;
  } else if (last && last.type === 'word' && ts.length >= 3 && isP(ts[ts.length - 2], '.') && isIdentTok(ts[ts.length - 3])) {
    mode = 'columns'; qualTok = ts[ts.length - 3]; lastTok = last; partial = true;
  }
  if (!mode) {
    if (last && (isP(last, '.') || isP(last, '*'))) return { suppress: true };
    return null;
  }
  var startPos = model.getPositionAt(base + qualTok.start);
  var endPos = model.getPositionAt(base + lastTok.end);
  if (startPos.lineNumber !== endPos.lineNumber || endPos.lineNumber !== pos.lineNumber) return { suppress: true };
  var insertRange = { startLineNumber: startPos.lineNumber, startColumn: startPos.column, endLineNumber: endPos.lineNumber, endColumn: endPos.column };
  return { stmtText: stmtText, cursorLocal: cursorLocal, qual: qualTok.v, rawQual: stmtText.slice(qualTok.start, qualTok.end), mode: mode, partial: partial, insertRange: insertRange };
}
function sqlExpandCompletion(K, ctx, cols, wordRange) {
  var text = ctx.rawQual + '.' + cols.map(function (c) { return c.label; }).join(', ' + ctx.rawQual + '.');
  return { label: '* 展开为列清单', kind: K.Snippet, insertText: text, range: wordRange, additionalTextEdits: [{ range: ctx.insertRange, text: '' }], detail: '展开为 ' + cols.length + ' 列' };
}
function registerSqlCompletion() {
  var K = monaco.languages.CompletionItemKind;
  var triggers = ['.'];
  DRIVER_LIST.forEach(function (d) {
    var q0 = (d && d.editor && typeof d.editor.identifierQuote === 'string') ? d.editor.identifierQuote : '';
    if (q0 && triggers.indexOf(q0) < 0) triggers.push(q0);
  });
  monaco.languages.registerCompletionItemProvider('sql', {
    triggerCharacters: triggers,
    provideCompletionItems: function (model, pos) {
      var word = model.getWordUntilPosition(pos);
      var range = { startLineNumber: pos.lineNumber, endLineNumber: pos.lineNumber, startColumn: word.startColumn, endColumn: word.endColumn };
      var ctx = sqlCompletionContext(model, pos);
      if (ctx && ctx.suppress) return { suggestions: [] };
      if (ctx) {
        var curTab = activeTab();
        if (!curTab || !isConsoleTab(curTab)) return { suggestions: [] };
        return sqlResolveColumns(ctx, curTab).then(function (cols) {
          if (!cols || !cols.length) return { suggestions: [] };
          var items;
          if (ctx.mode === 'expand') {
            items = [sqlExpandCompletion(K, ctx, cols, range)];
          } else {
            items = cols.map(function (c) {
              return { label: c.label, kind: K.Field, insertText: c.label, range: range, detail: c.type || '列' };
            });
            if (!ctx.partial) items.push(sqlExpandCompletion(K, ctx, cols, range));
          }
          return { suggestions: items };
        }, function () { return { suggestions: [] }; });
      }
      var items = [];
      function push(label, kind, detail) { items.push({ label: label, kind: kind, insertText: label, range: range, detail: detail }); }
      var tab = activeTab();
      var dsId = tab && tab.dsId ? String(tab.dsId) : '';
      var db = tab && tab.db ? tab.db : (REAL_MODE ? null : state.schema);
      var node = db ? findNamespaceNode(dsId, db) : (!REAL_MODE ? findNamespaceNode('', state.schema) : null);
      var kind = (tab && (tab.driverKind || (tab.conn && tab.conn.kind))) || currentDriverKind();
      var desc = driverOf(kind) || {};
      var edOpts = desc.editor || {};
      if (node) ensureChildren(node, function () {});
      if (node && node.children) node.children.forEach(function (n) { if (n.kind === 'table') push(n.label, K.Class, '表'); });
      var kws = Array.isArray(edOpts.keywords) ? edOpts.keywords : [];
      var funs = Array.isArray(edOpts.functions) ? edOpts.functions : [];
      kws.forEach(function (k) { push(k, K.Keyword, '关键字'); });
      funs.forEach(function (f) { push(f, K.Function, '函数'); });
      return { suggestions: items };
    }
  });
}

var BREAK_CLAUSES = ['LEFT OUTER JOIN', 'RIGHT OUTER JOIN', 'UNION ALL', 'LEFT JOIN', 'RIGHT JOIN', 'INNER JOIN', 'GROUP BY', 'ORDER BY', 'UNION', 'FROM', 'WHERE', 'HAVING', 'LIMIT', 'OFFSET', 'JOIN', 'VALUES'];
/* 本地格式化启发式：只保护字符串/descriptor 引用符包裹的标识符，不是方言安全变换，也不用于执行路径 */
function sqlQuoteSplitRe(q) {
  var e = String(q || '').replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  if (e) return new RegExp("('(?:[^']|'')*'|" + e + "(?:(?!" + e + ")[\\s\\S]|" + e + e + ")*" + e + ")", 'g');
  return /('(?:[^']|'')*')/g;
}
function breakClauses(l, q) {
  var parts = l.split(sqlQuoteSplitRe(q));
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
  var desc = driverOf(currentDriverKind()) || {};
  var edOpts = desc.editor || {};
  var kws = Array.isArray(edOpts.keywords) ? edOpts.keywords : [];
  var q = (typeof edOpts.identifierQuote === 'string') ? edOpts.identifierQuote : '';
  var kwReSrc = kws.map(function (k) { return String(k).replace(/[.*+?^${}()|[\]\\]/g, '\\$&'); }).join('|');
  var upperRe = kwReSrc ? new RegExp('\\b(' + kwReSrc + ')\\b', 'gi') : null;
  var quoteRe = sqlQuoteSplitRe(q);
  var outLines = [];
  edValue().split('\n').forEach(function (line) {
    if (line.trimStart().indexOf('--') === 0) { outLines.push(line); return; }
    var l = line.replace(/\s+/g, ' ').trim();
    if (!l) { outLines.push(''); return; }
    if (upperRe) {
      var parts = l.split(quoteRe);
      for (var pi = 0; pi < parts.length; pi++) if (pi % 2 === 0) parts[pi] = parts[pi].replace(upperRe, function (w) { return w.toUpperCase(); });
      l = parts.join('');
    }
    if (l.length > 60) l = breakClauses(l, q);
    outLines.push(l);
  });
  var text = outLines.join('\n');
  if (ed) ed.getModel().pushEditOperations([], [{ range: ed.getModel().getFullModelRange(), text: text }], function () { return null; });
  markDirty();
  WB.toast('SQL 已格式化（保留注释与参数占位符）', 'success');
}
