"use strict";

/* ============ 修改表结构（改表）：列级 ADD / DROP / MODIFY；后端 dry-run 校验并生成 SQL 预览，确认后执行同一条 ALTER ============ */
var alterMask = document.getElementById('alterMask'), alterTarget = document.getElementById('alterTarget');
var alterColsBody = document.getElementById('alterColsBody'), alterAddCol = document.getElementById('alterAddCol');
var alterPreview = document.getElementById('alterPreview'), alterStatus = document.getElementById('alterStatus');
var alterOk = document.getElementById('alterOk'), alterCancel = document.getElementById('alterCancel');
var ALTER_ORIG = '__orig__';
var alter = { tab: null, rows: [], caps: null, busy: false, previewOk: false, previewSeq: 0, execSeq: 0, timer: 0 };

function alterBase(tab) {
  return tableReqBase(tab);
}
/* 类型选项/占位提示/是否可自增全部来自 descriptor.ddl.types；不解析原类型串，原类型在 UI 以哨兵保留并省略回传 ty */
function alterDdlTypes() {
  var dk = alter.tab ? tableDriverKind(alter.tab) : '';
  var desc = driverOf(dk);
  return (desc && desc.ddl && Array.isArray(desc.ddl.types)) ? desc.ddl.types : [];
}
function alterTypeDef(name) {
  var ts = alterDdlTypes();
  for (var i = 0; i < ts.length; i++) if (ts[i] && ts[i].name === name) return ts[i];
  return null;
}
function alterNewRow() {
  var ts = alterDdlTypes();
  return { isNew: true, name: '', newName: '', ty: ts.length ? String(ts[0].name) : '', params: '', nullable: true, origNullable: true, defOn: false, defVal: '', origDef: null, auto: false, generated: false, drop: false };
}
function alterRowOf(c) {
  var hasDef = c.def !== null && c.def !== undefined;
  return { isNew: false, name: c.name, origTy: c.ty || '', ty: ALTER_ORIG, params: '', newName: c.name,
    nullable: !!c.nullable, origNullable: !!c.nullable, defOn: hasDef, defVal: hasDef ? String(c.def) : '', origDef: hasDef ? String(c.def) : null,
    auto: !!c.auto, generated: !!c.generated, binary: !!c.binary, drop: false };
}
/* 只为『改动过的行』生成结构化 AlterOp；新列未填列名时忽略；modify 保留原类型时省略 ty，params 仅用户输入时发送；SQL 预览只展示不回传 */
function buildAlterOps() {
  var ops = [], caps = alter.caps || {};
  alter.rows.forEach(function (r) {
    if (r.isNew) {
      if (!caps.add) return;
      var name = String(r.name || '').trim();
      if (!name) return;
      var np = String(r.params || '').replace(/\s+/g, '');
      var addTd = alterTypeDef(r.ty);
      /* 新类型声明 params:'none' 时忽略残留参数（TEXT(100) 等非法类型不应被组装） */
      if (addTd && addTd.params === 'none') np = '';
      var addOp = { op: 'add', name: name, ty: String(r.ty || ''), nullable: !!r.nullable, default: r.defOn ? String(r.defVal) : null };
      if (np) addOp.params = np;
      ops.push(addOp);
      return;
    }
    if (r.drop) { if (caps.drop) ops.push({ op: 'drop', name: r.name }); return; }
    var rename = String(r.newName == null ? '' : r.newName).trim() || r.name;
    var tyChanged = r.ty !== ALTER_ORIG;
    var params = String(r.params || '').replace(/\s+/g, '');
    var modTd = tyChanged ? alterTypeDef(r.ty) : null;
    /* __orig__ 保留原类型路径不适用；新类型 params:'none' 时忽略残留参数（防御性双保险） */
    if (modTd && modTd.params === 'none') params = '';
    var locked = r.auto || r.generated; /* 自增/生成列的可空性与默认值由后端保留原值 */
    var targetDef = locked ? r.origDef : (r.defOn ? String(r.defVal) : null);
    var nullable = locked ? r.origNullable : !!r.nullable;
    var changed = rename !== r.name || tyChanged || !!params || nullable !== r.origNullable || targetDef !== r.origDef;
    if (r.generated) changed = rename !== r.name; /* 生成列仅支持重命名 */
    if (!changed) return;
    var op = { op: 'modify', name: r.name, newName: rename, nullable: nullable, default: targetDef };
    if (tyChanged) op.ty = r.ty;
    if (params) op.params = params;
    ops.push(op);
  });
  return ops;
}
function setAlterStatus(cls, text) { alterStatus.className = 'fm-status' + (cls ? ' ' + cls : ''); alterStatus.textContent = text; }
function alterSyncButtons() {
  alterOk.disabled = alter.busy || !alter.previewOk;
  alterCancel.disabled = alter.busy;
  var addOk = !!(alter.caps && alter.caps.add);
  alterAddCol.disabled = alter.busy || !addOk;
  alterAddCol.title = !addOk ? '当前驱动不支持添加列' : '';
}

function alterTypeSelect(r, i) {
  var opts = '';
  if (!r.isNew) opts += '<option value="' + ALTER_ORIG + '"' + (r.ty === ALTER_ORIG ? ' selected' : '') + '>保留原类型（' + esc(r.origTy) + '）</option>';
  alterDdlTypes().forEach(function (t) {
    var name = String(t.name);
    opts += '<option value="' + esc(name) + '"' + (r.ty === name ? ' selected' : '') + '>' + esc(name) + '</option>';
  });
  var caps = alter.caps || {};
  var lock = alter.busy || r.drop || r.generated || !caps.changeType;
  var tip = !caps.changeType ? '当前驱动不支持修改类型' : (r.generated ? '生成列仅支持重命名，不能修改类型' : '');
  return '<select class="ddl-sel" data-alt-i="' + i + '" data-alt-k="ty" aria-label="第 ' + (i + 1) + ' 行类型"' + (lock ? ' disabled' : '') + (tip ? ' title="' + esc(tip) + '"' : '') + '>' + opts + '</select>';
}
function renderAlterRows() {
  if (!alterColsBody) return;
  var caps = alter.caps || {};
  alterColsBody.innerHTML = alter.rows.map(function (r, i) {
    var bz = alter.busy;
    var off = bz || r.drop || (r.isNew && !caps.add);
    var origCell;
    if (r.isNew) origCell = '<span class="alter-tag alter-tag--new">新列</span>';
    else origCell = '<span class="alter-orig" title="' + esc(r.name) + '">' + esc(r.name) + '</span>' +
      (r.auto ? '<span class="alter-tag" title="自增列可改名/改类型，不可改可空性或默认值">自增</span>' : '') +
      (r.generated ? '<span class="alter-tag" title="生成列仅支持重命名">生成列</span>' : '');
    var tySel = alterTypeSelect(r, i);
    var origSelected = !r.isNew && r.ty === ALTER_ORIG;
    var typeDef = origSelected ? null : alterTypeDef(r.ty);
    var typeNone = !!(typeDef && typeDef.params === 'none');
    var paramsDis = bz || r.drop || r.generated || !caps.changeType || typeNone || (r.isNew && !caps.add);
    var paramsPh = origSelected ? '留空保留原类型；可改参数的类型才可填' : (typeNone ? '—' : ((typeDef && typeDef.placeholder) ? String(typeDef.placeholder) : '可选'));
    var paramsTip = !caps.changeType ? '当前驱动不支持修改类型/参数' : (origSelected ? '只改长度参数：后端仅对可带数字参数的原类型放行' : '');
    var params = '<input class="ddl-in ddl-in--params" type="text" data-alt-i="' + i + '" data-alt-k="params" value="' + esc(r.params || '') + '" placeholder="' + esc(paramsPh) + '"' + (paramsTip ? ' title="' + esc(paramsTip) + '"' : '') + ' spellcheck="false" autocomplete="off" aria-label="第 ' + (i + 1) + ' 行长度或参数"' + (paramsDis ? ' disabled' : '') + '>';
    var nullDis = bz || r.drop || r.generated || r.auto || !caps.changeNullable || (r.isNew && !caps.add);
    var nullTip = !caps.changeNullable ? '当前驱动不支持修改可空性' : (r.generated || r.auto ? '生成列/自增列不可修改可空性' : '');
    var nullCb = '<input type="checkbox" data-alt-i="' + i + '" data-alt-k="nullable"' + (r.nullable ? ' checked' : '') + (nullDis ? ' disabled' : '') + (nullTip ? ' title="' + esc(nullTip) + '"' : '') + ' aria-label="第 ' + (i + 1) + ' 行允许 NULL">';
    var defDis = bz || r.drop || r.generated || r.auto || !caps.changeDefault || (r.isNew && !caps.add);
    var defTip = !caps.changeDefault ? '当前驱动不支持修改默认值' : '';
    var modeSel = '<select class="ddl-sel" data-alt-i="' + i + '" data-alt-k="defOn" aria-label="第 ' + (i + 1) + ' 行默认值模式"' + (defDis ? ' disabled' : '') + (defTip ? ' title="' + esc(defTip) + '"' : '') + '>' +
      '<option value="0"' + (!r.defOn ? ' selected' : '') + '>无默认值</option><option value="1"' + (r.defOn ? ' selected' : '') + '>值</option></select>';
    var valDis = defDis || !r.defOn;
    var defInput = '<input class="ddl-in ddl-in--def" type="text" data-alt-i="' + i + '" data-alt-k="defVal" value="' + esc(r.defVal || '') + '" placeholder="' + (r.defOn ? '留空=空串；如 0、x、CURRENT_TIMESTAMP（字面值）' : '无默认值') + '" spellcheck="false" autocomplete="off" aria-label="第 ' + (i + 1) + ' 行默认值内容"' + (valDis ? ' disabled' : '') + '>';
    var actText = r.isNew ? '移除' : (r.drop ? '撤销删除' : '删除');
    var actDis = r.isNew ? bz : (bz || !caps.drop);
    var actTip = (!r.isNew && !caps.drop) ? '当前驱动不支持删除列' : '';
    var act = '<button type="button" class="wb-btn alter-act" data-alt-act="' + (r.isNew ? 'remove' : 'drop') + '" data-alt-i="' + i + '"' + (actDis ? ' disabled' : '') + (actTip ? ' title="' + esc(actTip) + '"' : '') + '>' + actText + '</button>';
    var nameKey = r.isNew ? 'name' : 'newName';
    var nameVal = r.isNew ? (r.name || '') : (r.newName == null ? '' : r.newName);
    var namePh = r.isNew ? '新列名' : (r.name || '');
    var nameDis = off || (!r.isNew && !caps.rename);
    var nameTip = (!r.isNew && !caps.rename) ? '当前驱动不支持重命名列' : '';
    return '<tr class="alter-row' + (r.drop ? ' is-dropped' : '') + (r.isNew ? ' is-new' : '') + '" data-alt-i="' + i + '">' +
      '<td>' + origCell + '</td>' +
      '<td><input class="ddl-in" type="text" data-alt-i="' + i + '" data-alt-k="' + nameKey + '" value="' + esc(nameVal) + '" placeholder="' + esc(namePh) + '" spellcheck="false" autocomplete="off" aria-label="第 ' + (i + 1) + ' 行新列名"' + (nameDis ? ' disabled' : '') + (nameTip ? ' title="' + esc(nameTip) + '"' : '') + '></td>' +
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
    api.alterTable(Object.assign({ dryRun: true, ops: curOps }, base)).then(function (res) {
      if (seq !== alter.previewSeq || alter.tab !== tab) return;
      var sql = res && typeof res.sql === 'string' ? res.sql : '';
      if (!sql) { alterPreview.value = ''; setAlterStatus('err', '预览失败：后端未返回 SQL'); return; }
      alterPreview.value = sql;
      alter.previewOk = true;
      setAlterStatus('ok', 'SQL 预览已生成（权限/索引/类型长度由数据库在执行时校验）');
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
  if (!requireCap(tableDriverKind(tab), 'alter.table', '修改表结构')) return;
  if (!TAURI) { WB.toast('当前为浏览器预览，改表需要桌面端连接数据库', 'info', 3200); return; }
  var tv = tab && tab.tbl;
  if (!tv || !tv.meta || tv.loading || tv.saving) { WB.toast('表数据正在加载或提交中，请稍候', 'info', 2400); return; }
  if (blockIfPending(tab)) return;
  if (!tv.editable) { WB.toast('只读表或视图不支持改表' + (tv.reason ? '：' + tv.reason : ''), 'info', 3000); return; }
  if (!alterMask) return;
  if (alter.timer) { clearTimeout(alter.timer); alter.timer = 0; }
  alter.previewSeq++; alter.execSeq++;
  var dk = tableDriverKind(tab), desc = driverOf(dk);
  alter.caps = { add: can(dk, 'alter.add'), drop: can(dk, 'alter.drop'), rename: can(dk, 'alter.rename'), changeType: can(dk, 'alter.changeType'), changeNullable: can(dk, 'alter.changeNullable'), changeDefault: can(dk, 'alter.changeDefault') };
  alter.tab = tab; alter.rows = tv.columns.map(alterRowOf);
  alter.busy = false; alter.previewOk = false;
  alterTarget.textContent = tab.db + '.' + tab.table + (desc ? '（' + desc.label + '）' : '');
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
  alter.tab = null; alter.rows = []; alter.caps = null; alter.previewOk = false; alter.busy = false;
  alterMask.classList.remove('is-open');
  if (alterColsBody) alterColsBody.innerHTML = '';
  alterPreview.value = '';
  setAlterStatus('', '');
}
/* 成功后的树刷新：只刷新已在树中加载出来的目标表节点（列列表），未展开的 schema 下次展开自然取最新元数据 */
function alterFindNode(tab) {
  var hit = null;
  (function walk(nodes) {
    for (var i = 0; i < nodes.length && !hit; i++) {
      var n = nodes[i];
      if (n.kind === 'table' && n.label === tab.table && n.namespace === tab.db && String(n.dsId === undefined || n.dsId === null ? '' : n.dsId) === String(tab.dsId || '')) { hit = n; break; }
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
  setAlterStatus('', '正在执行表结构变更…');
  api.alterTable(Object.assign({ dryRun: false, ops: ops }, base)).then(function (res) {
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
      var caps = alter.caps || {};
      var td = origSel ? null : alterTypeDef(r.ty);
      var pNone = !!(td && td.params === 'none');
      if (!origSel && pNone) { r.params = ''; if (p) p.value = ''; }
      if (p) {
        p.disabled = r.drop || r.generated || !caps.changeType || (r.isNew && !caps.add) || (!origSel && pNone);
        p.placeholder = origSel ? '留空保留原类型；可改参数的类型才可填' : (pNone ? '—' : ((td && td.placeholder) ? String(td.placeholder) : '可选'));
      }
    } else if (k === 'nullable') {
      r.nullable = el.checked;
    } else if (k === 'defOn') {
      r.defOn = el.value === '1';
      var dv = tr.querySelector('[data-alt-k="defVal"]');
      if (dv) { dv.disabled = !r.defOn || r.auto || r.generated || r.drop || !(alter.caps && alter.caps.changeDefault); dv.placeholder = r.defOn ? '留空=空串；如 0、x、CURRENT_TIMESTAMP（字面值）' : '无默认值'; if (r.defOn) { try { dv.focus(); } catch (x) { /* ignore */ } } }
    } else return;
    scheduleAlterPreview();
  });
  alterColsBody.addEventListener('click', function (e) {
    var b = e.target.closest ? e.target.closest('[data-alt-act]') : null;
    if (!b || !alter.tab || alter.busy) return;
    var i = Number(b.dataset.altI), r = alter.rows[i];
    if (!r) return;
    if (b.dataset.altAct === 'remove') { alter.rows.splice(i, 1); renderAlterRows(); scheduleAlterPreview(); }
    else if (b.dataset.altAct === 'drop') { if (!(alter.caps && alter.caps.drop)) return; r.drop = !r.drop; renderAlterRows(); scheduleAlterPreview(); }
  });
  alterAddCol.addEventListener('click', function () {
    if (!alter.tab || alter.busy || !(alter.caps && alter.caps.add)) return;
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
