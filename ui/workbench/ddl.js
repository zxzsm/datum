"use strict";

/* ============ 新建数据库 / 新建表 DDL 表单（descriptor 驱动；后端 dry-run 实时预览 → create_database/create_table 执行 → 刷新树） ============ */
var ddlMask = document.getElementById('ddlMask'), ddlTitle = document.getElementById('ddlTitle');
var ddlDbForm = document.getElementById('ddlDbForm'), ddlTableForm = document.getElementById('ddlTableForm');
var ddlDbName = document.getElementById('ddlDbName'), ddlDbNameLabel = document.getElementById('ddlDbNameLabel'), ddlDbFields = document.getElementById('ddlDbFields'), ddlDbTarget = document.getElementById('ddlDbTarget');
var ddlDsName = document.getElementById('ddlDsName'), ddlSchemaLabel = document.getElementById('ddlSchemaLabel'), ddlSchema = document.getElementById('ddlSchema'), ddlTableName = document.getElementById('ddlTableName');
var ddlColsBody = document.getElementById('ddlColsBody'), ddlAddCol = document.getElementById('ddlAddCol');
var ddlPreview = document.getElementById('ddlPreview'), ddlStatus = document.getElementById('ddlStatus'), ddlOk = document.getElementById('ddlOk'), ddlCancel = document.getElementById('ddlCancel');
var ddl = { mode: null, ctx: null, kind: '', desc: null, fields: [], fieldCtl: null, cols: [], submitting: false, previewOk: false, previewTimer: 0, previewSeq: 0, seq: 0 };

/* 从树选中节点向上取 dsId / namespace 上下文；无选中则按 activeTab 的 dsId/db，再无上下文才退回 dsList[0] */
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
  var dsNodeSel = null, nsNode = null;
  path.forEach(function (n) { if (n.kind === 'ds') dsNodeSel = n; if (n.kind === 'namespace') nsNode = n; });
  var tab = activeTab();
  var dsId = '';
  if (dsNodeSel) dsId = (dsNodeSel.dsId !== undefined && dsNodeSel.dsId !== null) ? String(dsNodeSel.dsId) : String(dsNodeSel.id).replace(/^rds-/, '');
  if (!dsId && nsNode && nsNode.dsId !== undefined && nsNode.dsId !== null) dsId = String(nsNode.dsId);
  if (!dsId && tab && tab.dsId) dsId = String(tab.dsId);
  var entry = dsId ? dsEntryById(dsId) : null;
  if (!entry && !dsId) entry = dsList[0] || null;
  if (!entry && !REAL_MODE) {
    /* preview only：浏览器预览的演示节点不在 dsList 中，用节点自身的 conn/driverKind 构造临时条目仅供表单渲染 */
    var pn = dsNodeSel || nsNode;
    var pkind = pn ? (pn.driverKind || (pn.conn && pn.conn.kind) || '') : '';
    if (pn && driverOf(pkind)) entry = { id: dsId || String(pn.dsId || pn.id), name: dsNodeSel ? (dsNodeSel.label || dsId) : String(dsId || pn.label || ''), kind: pkind, options: (pn.conn && pn.conn.options) || {} };
  }
  if (!entry) return null;
  var finalDsId = String(entry.id);
  var dsNode = TREE.filter(function (n) {
    if (n.kind !== 'ds') return false;
    var nid = (n.dsId !== undefined && n.dsId !== null) ? String(n.dsId) : String(n.id).replace(/^rds-/, '');
    return nid === finalDsId;
  })[0] || null;
  var schema = nsNode ? (nsNode.namespace || nsNode.label || '') : '';
  if (!schema && tab && tab.db && (!tab.dsId || String(tab.dsId) === finalDsId)) schema = tab.db;
  return { entry: entry, dsNode: dsNode, schema: schema || '' };
}
function ddlSchemaList(ctx) {
  var out = [];
  var ds = ctx.dsNode;
  if (ds && ds.children) ds.children.forEach(function (n) { if (n.kind === 'namespace') { var s = n.namespace || n.label; if (s && out.indexOf(s) < 0) out.push(s); } });
  if (ctx.schema && out.indexOf(ctx.schema) < 0) out.push(ctx.schema);
  return out;
}

/* ---- descriptor 类型/字段读取（不持有方言类型常量） ---- */
function ddlTypes() {
  return (ddl.desc && ddl.desc.ddl && Array.isArray(ddl.desc.ddl.types)) ? ddl.desc.ddl.types : [];
}
function ddlTypeDef(name) {
  var ts = ddlTypes();
  for (var i = 0; i < ts.length; i++) if (ts[i] && ts[i].name === name) return ts[i];
  return null;
}
function ddlNewCol() {
  var ts = ddlTypes();
  return { name: '', ty: ts.length ? String(ts[0].name) : '', params: '', nullable: true, pk: false, auto: false, def: '' };
}
/* 结构化 spec：字段名与 §2.5-C 一致；默认值为字面值（输入原文，留空不发送；后端负责校验/编码） */
function ddlDatabaseSpec() {
  var name = String(ddlDbName.value || '').trim();
  if (!name) return { empty: true };
  var vals = readFields(ddl.fields, ddl.fieldCtl);
  var spec = { name: name };
  Object.keys(vals).forEach(function (k) {
    if (k === 'name') return;
    var v = vals[k];
    if (v !== '' && v !== null && v !== undefined) spec[k] = v;
  });
  return { spec: spec };
}
function ddlTableSpec() {
  var ns = String(ddlSchema.value || '').trim();
  var table = String(ddlTableName.value || '').trim();
  if (!table) return { empty: true };
  var columns = [], pk = [];
  ddl.cols.forEach(function (c) {
    var name = String(c.name || '').trim();
    var col = { name: name, ty: String(c.ty || '') };
    var params = String(c.params || '').replace(/\s+/g, '');
    var td = ddlTypeDef(c.ty);
    /* 防御性双保险：params:'none' 的类型即使状态里残留 params 也绝不发送（如 TEXT(100) 非法） */
    if (params && !(td && td.params === 'none')) col.params = params;
    col.autoIncrement = !!c.auto;
    col.notNull = !!(!c.nullable || c.pk || c.auto);
    var def = String(c.def || '').trim();
    if (def) col.default = def;
    columns.push(col);
    if (c.pk) pk.push(name);
  });
  var spec = { ns: ns, table: table, columns: columns };
  if (pk.length) spec.primaryKey = pk;
  return { spec: spec };
}
function ddlCurrentSpec() { return ddl.mode === 'database' ? ddlDatabaseSpec() : ddlTableSpec(); }

function ddlSyncButtons() {
  ddlOk.disabled = !!ddl.submitting || !ddl.previewOk;
  ddlCancel.disabled = false;
  ddlAddCol.disabled = !!ddl.submitting;
  ddlOk.textContent = ddl.submitting ? '执行中…' : '确定';
}
function ddlClearErr() { if (ddlStatus.classList.contains('err')) { ddlStatus.className = 'fm-status'; ddlStatus.textContent = ''; } }
function ddlCancelPreview() {
  if (ddl.previewTimer) { clearTimeout(ddl.previewTimer); ddl.previewTimer = 0; }
  ddl.previewSeq++;
}
/* 防抖：后端 create_database/create_table(dryRun=true) 生成/校验 SQL；只接受最新响应 */
function scheduleDdlPreview() {
  if (!ddl.mode || ddl.submitting) return;
  ddlCancelPreview();
  var seq = ddl.previewSeq;
  ddl.previewOk = false;
  ddlSyncButtons();
  if (!REAL_MODE) {
    /* preview only：浏览器预览不调用后端 DDL 命令 */
    ddlPreview.value = '-- preview only：浏览器预览由桌面端后端校验并生成 DDL 预览';
    ddlStatus.className = 'fm-status'; ddlStatus.textContent = '';
    return;
  }
  var built = ddlCurrentSpec();
  if (built.empty) { ddlPreview.value = ''; ddlStatus.className = 'fm-status'; ddlStatus.textContent = ''; return; }
  if (built.error) { ddlPreview.value = ''; ddlStatus.className = 'fm-status err'; ddlStatus.textContent = built.error; return; }
  ddlPreview.value = '-- 正在请求后端校验并生成 SQL 预览…';
  ddlStatus.className = 'fm-status'; ddlStatus.textContent = '正在校验并生成 SQL 预览…';
  var mode = ddl.mode, ctx = ddl.ctx;
  ddl.previewTimer = setTimeout(function () {
    ddl.previewTimer = 0;
    if (seq !== ddl.previewSeq || ddl.mode !== mode || ddl.ctx !== ctx || ddl.submitting) return;
    var cur = ddlCurrentSpec();
    if (!cur.spec) return;
    var conn = connOfEntry(ctx.entry);
    var p = mode === 'database' ? api.createDatabase(conn, cur.spec, true) : api.createTable(conn, cur.spec, true);
    p.then(function (res) {
      if (seq !== ddl.previewSeq || ddl.mode !== mode || ddl.ctx !== ctx) return;
      var sql = res && typeof res.sql === 'string' ? res.sql : '';
      if (!sql) { ddlPreview.value = ''; ddl.previewOk = false; ddlSyncButtons(); ddlStatus.className = 'fm-status err'; ddlStatus.textContent = '预览失败：后端未返回 SQL'; return; }
      ddlPreview.value = sql;
      ddl.previewOk = true;
      ddlSyncButtons();
      ddlStatus.className = 'fm-status ok'; ddlStatus.textContent = 'SQL 预览已由后端 dry-run 校验生成（尚未执行）';
    }, function (e) {
      if (seq !== ddl.previewSeq || ddl.mode !== mode || ddl.ctx !== ctx) return;
      ddlPreview.value = ''; ddl.previewOk = false; ddlSyncButtons();
      ddlStatus.className = 'fm-status err'; ddlStatus.textContent = '预览失败：' + errText(e);
    });
  }, 250);
}

/* ---- 列定义表格（新建表）：类型/参数/自增/占位符来自 descriptor.ddl.types ---- */
function renderDdlCols() {
  if (!ddlColsBody) return;
  var types = ddlTypes();
  ddlColsBody.innerHTML = ddl.cols.map(function (c, i) {
    var td = ddlTypeDef(c.ty);
    var isAutoType = !!(td && td.autoIncrement);
    var nullDisabled = c.pk || c.auto;
    var autoDisabled = !(isAutoType && c.pk);
    var pnone = !!(td && td.params === 'none');
    var ph = pnone ? '—' : ((td && td.placeholder) ? String(td.placeholder) : (td && td.params === 'required' ? '必填' : '可选'));
    var opts = types.map(function (t) { var name = String(t.name); return '<option value="' + esc(name) + '"' + (name === c.ty ? ' selected' : '') + '>' + esc(name) + '</option>'; }).join('');
    return '<tr>' +
      '<td><input class="ddl-in" type="text" data-col-i="' + i + '" data-k="name" value="' + esc(c.name) + '" placeholder="列名" spellcheck="false" autocomplete="off" aria-label="第 ' + (i + 1) + ' 列 列名"></td>' +
      '<td><select class="ddl-sel" data-col-i="' + i + '" data-k="ty" aria-label="第 ' + (i + 1) + ' 列 类型">' + opts + '</select></td>' +
      '<td><input class="ddl-in ddl-in--params" type="text" data-col-i="' + i + '" data-k="params" value="' + esc(c.params) + '" placeholder="' + esc(ph) + '" spellcheck="false" autocomplete="off" aria-label="第 ' + (i + 1) + ' 列 长度或参数"' + (pnone ? ' disabled' : '') + '></td>' +
      '<td class="ddl-c"><input type="checkbox" data-col-i="' + i + '" data-k="nullable"' + (c.nullable && !nullDisabled ? ' checked' : '') + (nullDisabled ? ' disabled' : '') + ' title="允许 NULL（主键/自增列必须 NOT NULL）" aria-label="第 ' + (i + 1) + ' 列 允许 NULL"></td>' +
      '<td class="ddl-c"><input type="checkbox" data-col-i="' + i + '" data-k="pk"' + (c.pk ? ' checked' : '') + ' title="主键（可多列组合）" aria-label="第 ' + (i + 1) + ' 列 主键"></td>' +
      '<td class="ddl-c"><input type="checkbox" data-col-i="' + i + '" data-k="auto"' + (c.auto ? ' checked' : '') + (autoDisabled ? ' disabled' : '') + ' title="仅 descriptor 声明支持自增的整数类型且为主键时可用" aria-label="第 ' + (i + 1) + ' 列 自增"></td>' +
      '<td><input class="ddl-in ddl-in--def" type="text" data-col-i="' + i + '" data-k="def" value="' + esc(c.def) + '" placeholder="如 0、x、CURRENT_TIMESTAMP（字面值）" spellcheck="false" autocomplete="off" aria-label="第 ' + (i + 1) + ' 列 默认值"></td>' +
      '<td class="ddl-c"><button class="wb-tbtn ddl-delcol" type="button" data-del-col="' + i + '" title="删除该列" aria-label="删除第 ' + (i + 1) + ' 列"' + (ddl.cols.length <= 1 ? ' disabled' : '') + '>×</button></td>' +
      '</tr>';
  }).join('');
}

/* ---- 打开 / 关闭 ---- */
function ddlOpen(mode) {
  var ctx = ddlResolveCtx();
  if (!ctx) { WB.toast('尚无数据源，请先新建数据源（左上角 ＋ → 数据源）', 'warning', 3200); return; }
  var kind = entryKind(ctx.entry);
  if (!requireCap(kind, mode === 'database' ? 'alter.createDatabase' : 'alter.createTable', mode === 'database' ? '新建数据库' : '新建表')) return;
  var desc = driverOf(kind) || {};
  var schemas = mode === 'table' ? ddlSchemaList(ctx) : [];
  if (mode === 'table' && !schemas.length) { WB.toast('该数据源尚未加载数据库列表，请先刷新数据源', 'warning', 3200); return; }
  ddlCancelPreview();
  ddl.mode = mode; ddl.ctx = ctx; ddl.kind = kind; ddl.desc = desc; ddl.submitting = false; ddl.previewOk = false; ddl.seq++;
  var nsLabel = (desc && desc.namespaceLabel) ? String(desc.namespaceLabel) : '数据库';
  ddlDbForm.hidden = mode !== 'database'; ddlTableForm.hidden = mode !== 'table';
  var modal = ddlMask.querySelector('.wb-modal');
  if (modal) modal.classList.toggle('wb-modal--db', mode === 'database');
  ddlTitle.textContent = mode === 'database' ? ('新建' + nsLabel) : '新建表';
  if (ddlDbNameLabel) ddlDbNameLabel.textContent = nsLabel + '名';
  if (ddlSchemaLabel) ddlSchemaLabel.textContent = '目标' + nsLabel;
  ddlStatus.className = 'fm-status'; ddlStatus.textContent = '';
  if (mode === 'database') {
    ddlDbName.value = '';
    ddl.fields = (desc.ddl && Array.isArray(desc.ddl.databaseFields)) ? desc.ddl.databaseFields : [];
    ddl.fieldCtl = renderFields(ddlDbFields, ddl.fields, defaultsOf(ddl.fields), 'ddlDbF_');
    ddlDbTarget.textContent = '数据源：' + ctx.entry.name + (desc ? '（' + desc.label + '）' : '');
  } else {
    ddlSchema.innerHTML = schemas.map(function (s) { return '<option value="' + esc(s) + '">' + esc(s) + '</option>'; }).join('');
    ddlSchema.value = schemas.indexOf(ctx.schema) >= 0 ? ctx.schema : schemas[0];
    ddlDsName.textContent = ctx.entry.name + (desc ? '（' + desc.label + '）' : '');
    ddlDsName.title = ddlDsName.textContent;
    ddlTableName.value = '';
    ddl.cols = [ddlNewCol()];
    renderDdlCols();
  }
  ddlSyncButtons();
  scheduleDdlPreview();
  ddlMask.classList.add('is-open');
  var first = mode === 'database' ? ddlDbName : ddlTableName;
  try { first.focus(); } catch (x) { /* ignore */ }
}
function closeDdlDialog() {
  if (!ddlMask || !ddlMask.classList.contains('is-open')) return;
  /* 提交中也允许关闭：seq++ 让在途回调过期（不更新模态状态、不刷新树、不弹过期错误/成功 toast），并复位忙态 */
  ddl.seq++; ddlCancelPreview(); ddl.mode = null; ddl.ctx = null; ddl.desc = null; ddl.fields = []; ddl.fieldCtl = null;
  ddl.submitting = false; ddl.previewOk = false; ddlSyncButtons();
  ddlStatus.className = 'fm-status'; ddlStatus.textContent = '';
  ddlMask.classList.remove('is-open');
}

/* ---- 执行：create_database / create_table（dryRun=false；与预览同一结构化 spec） ---- */
function ddlSubmit() {
  if (ddl.submitting || !ddl.mode) return;
  if (!REAL_MODE) {
    ddlStatus.className = 'fm-status err';
    ddlStatus.textContent = '当前为浏览器预览，DDL 需要桌面端连接数据库执行';
    return;
  }
  var isDb = ddl.mode === 'database';
  var built = ddlCurrentSpec();
  if (built.empty || !built.spec) { if (built.error) { ddlStatus.className = 'fm-status err'; ddlStatus.textContent = built.error; } return; }
  if (!ddl.previewOk) { ddlStatus.className = 'fm-status err'; ddlStatus.textContent = '请等待 SQL 预览校验通过后再确定'; return; }
  if (ddl.previewTimer) { clearTimeout(ddl.previewTimer); ddl.previewTimer = 0; }
  ddlCancelPreview();
  var ctx = ddl.ctx, spec = built.spec, seq = ddl.seq;
  var nsLabel = (ddl.desc && ddl.desc.namespaceLabel) ? String(ddl.desc.namespaceLabel) : '数据库';
  var targetName = isDb ? spec.name : spec.table;
  var schemaVal = isDb ? '' : spec.ns;
  ddl.submitting = true; ddl.previewOk = false; ddlSyncButtons();
  ddlStatus.className = 'fm-status'; ddlStatus.textContent = isDb ? '正在创建…' : '正在创建表…';
  var conn = connOfEntry(ctx.entry);
  var p = isDb ? api.createDatabase(conn, spec, false) : api.createTable(conn, spec, false);
  p.then(function () {
    if (seq !== ddl.seq) return;
    ddl.submitting = false; ddl.seq++; ddl.mode = null; ddl.ctx = null; ddl.desc = null;
    ddlSyncButtons();
    ddlMask.classList.remove('is-open');
    WB.toast(isDb ? ('已创建' + nsLabel + ' ' + targetName) : ('已创建表 ' + schemaVal + '.' + targetName), 'success', 3000);
    if (isDb) ddlRefreshAfterDb(ctx); else ddlRefreshAfterTable(ctx, schemaVal);
  }, function (e) {
    if (seq !== ddl.seq) return;
    ddl.submitting = false; ddl.previewOk = true; ddlSyncButtons();
    ddlStatus.className = 'fm-status err';
    ddlStatus.textContent = (isDb ? '创建失败：' : '创建表失败：') + errText(e);
  });
}

/* ---- 成功后刷新树：新建库刷新数据源节点；新建表刷新对应 schema 节点 ---- */
function ddlRefreshAfterDb(ctx) {
  var node = ctx.dsNode || TREE.filter(function (n) { return n.kind === 'ds' && (String(n.dsId) === String(ctx.entry.id) || String(n.id) === 'rds-' + ctx.entry.id); })[0];
  if (!node || String(node.id).indexOf('rds-') !== 0) {
    if (REAL_MODE) { bootReal(); WB.toast('正在重新加载数据源树…', 'info', 2600); }
    else WB.toast('创建完成，请手动刷新左侧数据库树', 'info', 2800);
    return;
  }
  state.expanded.add(node.id);
  if (REAL_MODE) refreshNode(node); else renderTree();
}
function ddlFindSchemaNode(ctx, schema) {
  var ds = ctx.dsNode || TREE.filter(function (n) { return n.kind === 'ds' && (String(n.dsId) === String(ctx.entry.id) || String(n.id) === 'rds-' + ctx.entry.id); })[0];
  var kids = (ds && ds.children) || [];
  for (var i = 0; i < kids.length; i++) if (kids[i].kind === 'namespace' && (kids[i].namespace || kids[i].label) === schema) return kids[i];
  return null;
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
  [ddlDbName, ddlSchema, ddlTableName].forEach(function (el) {
    if (!el) return;
    el.addEventListener('input', function () { ddlClearErr(); scheduleDdlPreview(); });
    el.addEventListener('change', function () { ddlClearErr(); scheduleDdlPreview(); });
  });
  if (ddlDbFields) {
    ddlDbFields.addEventListener('input', function () { ddlClearErr(); scheduleDdlPreview(); });
    ddlDbFields.addEventListener('change', function () { ddlClearErr(); scheduleDdlPreview(); });
  }
  ddlColsBody.addEventListener('input', function (e) {
    var el = e.target;
    if (!el || el.dataset.colI === undefined || el.tagName === 'SELECT' || el.type === 'checkbox') return;
    var c = ddl.cols[Number(el.dataset.colI)];
    if (!c) return;
    var k = el.dataset.k;
    if (k === 'name') c.name = el.value; else if (k === 'params') c.params = el.value; else if (k === 'def') c.def = el.value;
    ddlClearErr(); scheduleDdlPreview();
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
      if (k === 'ty') {
        var td = ddlTypeDef(c.ty);
        /* 切到不可带参数的类型时同步清空状态；随后 renderDdlCols 重建行，禁用输入框的 value 也随之为空 */
        if (td && td.params === 'none') c.params = '';
        if (c.auto && !(td && td.autoIncrement)) c.auto = false;
      }
    } else if (el.type === 'checkbox') {
      c[k] = el.checked;
      if (k === 'pk') { if (c.pk) c.nullable = false; else c.auto = false; }
      else if (k === 'auto') { if (c.auto) c.nullable = false; }
      else if (k === 'nullable') { if (c.pk || c.auto) c.nullable = false; }
    }
    ddlClearErr(); renderDdlCols(); scheduleDdlPreview();
  });
  ddlColsBody.addEventListener('click', function (e) {
    var b = e.target.closest('[data-del-col]');
    if (!b || b.disabled || ddl.submitting) return;
    if (ddl.cols.length <= 1) return;
    ddl.cols.splice(Number(b.dataset.delCol), 1);
    ddlClearErr(); renderDdlCols(); scheduleDdlPreview();
  });
  ddlAddCol.addEventListener('click', function () {
    if (ddl.submitting) return;
    ddl.cols.push(ddlNewCol());
    ddlClearErr(); renderDdlCols(); scheduleDdlPreview();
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
