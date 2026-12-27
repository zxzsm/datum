"use strict";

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

/* 表数据导出格式（单页导出与全表导出共用）：CSV/JSON 本地序列化，保留全部列；SQL INSERT 由后端 encode_sql_insert 生成，不在此拼接 */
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
  var lines = [cols.map(function (c) { return csvField(c.name); }).join(',')];
  rows.forEach(function (cur) { lines.push(cols.map(function (_, i) { return csvField(cur[i]); }).join(',')); });
  return { fmtLabel: 'CSV', text: '\ufeff' + lines.join('\r\n') + '\r\n', fname: baseName + '.csv', mime: 'text/csv;charset=utf-8' };
}
/* SQL INSERT 列：跳过二进制/bit/空间（显示值不是原始字面量）与生成列；columns 只发 {name, kind} */
function sqlInsertColumns(cols) {
  var picks = [], columns = [];
  (cols || []).forEach(function (c, i) {
    if (isBinaryCol(c) || c.generated) return;
    picks.push(i);
    columns.push({ name: String(c.name), kind: c.kind || 'text' });
  });
  return { picks: picks, columns: columns };
}
/* 单页/全表共享：目标累计 rows 只调用一次 encode_sql_insert；空 rows 由后端返回空文本；完成后回调 done（全表释放 job） */
function exportSqlInsert(dk, base, cols, rows, done) {
  var picked = sqlInsertColumns(cols);
  if (!picked.columns.length) {
    WB.toast('没有可生成 INSERT 的非二进制、非生成列', 'info', 2600);
    if (done) done();
    return;
  }
  var payloadRows = (rows || []).map(function (cur) {
    return picked.picks.map(function (i) { var v = cur ? cur[i] : null; return (v === undefined) ? null : v; });
  });
  var target = { db: base.db, table: base.table };
  api.encodeSqlInsert(dk, target, picked.columns, payloadRows).then(function (res) {
    var text = res && typeof res.text === 'string' ? res.text : '';
    var fname = base.db + '.' + base.table + '.sql';
    downloadText(fname, text, 'application/sql;charset=utf-8');
    WB.toast('已导出 SQL（' + (rows ? rows.length : 0) + ' 行）到 ' + fname, 'success', 3000);
    if (done) done();
  }, function (e) {
    WB.toast('生成 SQL INSERT 失败：' + shortErr(errText(e)), 'danger', 4200);
    if (done) done();
  });
}
/* 表数据单页导出：当前已加载行（row.cur，含未提交编辑），排除待删除，不含待插入新行；列顺序按 meta.columns */
function exportTableData(tab, fmt) {
  var tv = tab.tbl;
  if (tv.loading || tv.saving) return;
  if (!tv.meta || !tv.columns.length) { WB.toast('表数据尚未加载', 'info', 2200); return; }
  var dk = tableDriverKind(tab);
  var cols = tv.columns;
  var rows = [];
  tv.rows.forEach(function (row) { if (!row.deleted) rows.push(row.cur); });
  if (fmt === 'sql') {
    if (!requireCap(dk, 'export.sqlInsert', '生成 SQL INSERT')) return;
    if (!REAL_MODE) { WB.toast('浏览器预览不生成真实 SQL INSERT（需桌面端连接）', 'info', 3000); return; }
    var base;
    try { base = tableReqBase(tab); } catch (e) { WB.toast('导出失败：' + shortErr(errText(e)), 'danger', 4200); return; }
    exportSqlInsert(dk, base, cols, rows, null);
    return;
  }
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
  var dk = tableDriverKind(tab);
  if (!requireCap(dk, 'export.fullTable', '导出全表')) return;
  if (fmt === 'sql' && !requireCap(dk, 'export.sqlInsert', '生成 SQL INSERT')) return;
  if (!TAURI) { WB.toast('当前为浏览器预览，全表导出需要桌面端连接数据库', 'info', 3200); return; }
  var tv = tab && tab.tbl;
  if (!tv || tv.loading || tv.saving) { WB.toast('表数据正在加载或提交中，请稍候', 'info', 2400); return; }
  if (!tv.meta) { WB.toast('表数据尚未加载', 'info', 2200); return; }
  if (fullExportJob) { WB.toast('正在导出全表，请稍候…', 'info', 2400); return; }
  if (pendingCounts(tv).total > 0) { WB.toast('有未提交修改，请先提交或回滚；全表导出只读取数据库已提交快照', 'warning', 3200); return; }
  var base;
  try { base = tableReqBase(tab); } catch (e) { WB.toast('导出全表失败：' + shortErr(errText(e)), 'danger', 4200); return; }
  /* 发起导出时立即快照列元数据（name/ty/kind/binary/generated）：导出期间刷新/ALTER 重命名列也不影响 SQL 跳过 binary/generated 的判定 */
  var colSnap = (tv.columns || []).map(function (c) { return { name: c.name, ty: c.ty, kind: c.kind || 'text', binary: !!c.binary, generated: !!c.generated }; });
  var job = { tab: tab, fmt: fmt, total: 0, fetched: 0, sessionId: null, cols: colSnap };
  fullExportJob = job;
  fullExportBusyUI();
  paintFullExportProgress();
  WB.toast('正在导出全表 ' + (fmt === 'sql' ? 'SQL INSERT' : String(fmt).toUpperCase()) + '…', 'info', 2200);
  /* 捕获发起时的 WHERE/ORDER/结构化筛选排序；后端 open 时固定只读快照，只含已提交数据 */
  var openArgs = Object.assign({}, base, tableFilterArgs(tv), { orderExpr: tv.orderExpr || '', pageSize: FULL_EXPORT_PAGE });
  var rows = [];
  api.tableExportOpen(openArgs).then(function (open) {
    open = open || {};
    job.sessionId = open.sessionId || null;
    job.total = Number(open.total) || 0;
    if (!job.sessionId) throw new Error('后端未返回导出会话');
    paintFullExportProgress();
    function nextBatch() {
      return api.tableExportFetch(job.sessionId).then(function (batch) {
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
      /* 导出列头取自 open.columns；二进制/生成列标记与 kind 与发起时列快照按列名对齐 */
      var cols = (open.columns || []).map(function (c) {
        var mc = null;
        for (var k = 0; k < job.cols.length; k++) if (job.cols[k].name === c.name) { mc = job.cols[k]; break; }
        return mc || { name: c.name, ty: c.ty, kind: c.kind || 'text', binary: false, generated: false };
      });
      if (fmt === 'sql') { exportSqlInsert(dk, base, cols, rows, function () { fullExportEnd(job); }); return; }
      var out = tableExportFile(cols, rows, base.db, base.table, fmt);
      if (out.error) { fullExportEnd(job); WB.toast(out.error, 'info', 2600); return; }
      downloadText(out.fname, out.text, out.mime);
      fullExportEnd(job);
      WB.toast('已导出全表 ' + out.fmtLabel + '（' + rows.length + ' 行）到 ' + out.fname, 'success', 3600);
    });
  }).catch(function (e) {
    var msg = errText(e), sid = job.sessionId;
    job.sessionId = null;
    if (sid) { try { api.tableExportClose(sid).catch(function () {}); } catch (x) { /* ignore */ } }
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
