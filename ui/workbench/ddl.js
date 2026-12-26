"use strict";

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
