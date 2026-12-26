"use strict";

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
