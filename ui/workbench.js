"use strict";
/* ============ 初始化 ============ */
(function init() {
  resetStaleTx();
  loadDrivers(); /* 预览：同步安装夹具；真实：启动拉一次 list_drivers（内存缓存） */
  restoreSession();
  if (REAL_MODE) {
    TREE.length = 0; reindexTree();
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
  syncCapabilities();
  sessionReady = true;
  scheduleSaveSession();
  if (sessionSavedDropped > 0) WB.toast('上次会话有 ' + sessionSavedDropped + ' 个页签超出 ' + SESSION_MAX_TABS + ' 个上限未保存；已恢复包含激活页签的 ' + state.tabs.length + ' 个页签', 'warning', 6000);

  /* ============ 数据源菜单（按 DRIVER_LIST 动态生成）============ */
  var dsFlyoutEl = document.getElementById('dsFlyout');
  function renderDsMenu() {
    if (!dsFlyoutEl) return;
    if (!driversLoaded) { dsFlyoutEl.innerHTML = '<div class="wb-grp">正在加载驱动…</div>'; return; }
    if (driversError) { dsFlyoutEl.innerHTML = '<div class="wb-grp">驱动列表不可用</div>'; return; }
    if (!DRIVER_LIST.length) { dsFlyoutEl.innerHTML = '<div class="wb-grp">未安装可用驱动</div>'; return; }
    dsFlyoutEl.innerHTML = DRIVER_LIST.map(function (d) {
      var label = d.label || d.id;
      return '<button class="wb-mi" type="button" data-cmd="openDsDialog" data-driver="' + esc(d.id) + '" role="menuitem" title="' + esc(label) + '">'
        + '<span class="wb-mi-ic">' + driverBadge(d.id) + '</span><span>' + esc(label) + '</span></button>';
    }).join('');
  }
  renderDsMenu();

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

  /* 数据源对话框：字段/标题/徽标/默认名/URL 全部来自 descriptor.connectionFields 等 */
  var dsMask = document.getElementById('dsMask');
  var dsTitle = document.getElementById('dsTitle');
  var dsBadgeHost = document.getElementById('dsBadgeHost');
  var dsName = document.getElementById('dsName');
  var dsUrlRow = document.getElementById('dsUrlRow');
  var dsUrl = document.getElementById('dsUrl');
  var dsFieldsEl = document.getElementById('dsFields');
  var dsStatus = document.getElementById('dsStatus');
  var dsTestBtn = document.getElementById('dsTest');
  var dsOkBtn = document.getElementById('dsOk');
  var dsCopyBtn = document.getElementById('dsCopy');
  var dsSavedList = document.getElementById('dsSavedList');
  var dsSeq = 0;
  var dsEditId = null;   // null=新增模式；非空=正在编辑该 id 的已保存连接
  var dsSelId = null;    // 左侧列表当前选中
  var dsCurrent = { kind: '', desc: null, controls: null };

  function firstNsField(desc) {
    var fs = (desc && desc.connectionFields) || [];
    for (var i = 0; i < fs.length; i++) if (fs[i] && fs[i].type === 'namespaces') return fs[i];
    return null;
  }
  function setDsMode(editable) {
    if (dsName) dsName.disabled = !editable;
    if (dsTestBtn) dsTestBtn.disabled = !editable;
    if (dsOkBtn) dsOkBtn.disabled = !editable;
    if (dsCopyBtn) dsCopyBtn.disabled = !editable;
  }
  function resetNsControls(desc, controls, except) {
    ((desc && desc.connectionFields) || []).forEach(function (f) {
      if (!f || f.type !== 'namespaces') return;
      var el = controls && controls[f.key];
      if (!el || el === except) return;
      el.disabled = true;
      el.innerHTML = '';
      var op = document.createElement('option');
      op.value = '';
      op.textContent = (f.placeholder !== undefined && f.placeholder !== null && f.placeholder !== '') ? String(f.placeholder) : '先「测试连接」加载命名空间';
      el.appendChild(op);
      el.value = '';
    });
  }
  function populateNsControls(desc, controls, dbs) {
    var list = Array.isArray(dbs) ? dbs : [];
    var names = list.map(function (d) { return String(d); });
    ((desc && desc.connectionFields) || []).forEach(function (f) {
      if (!f || f.type !== 'namespaces') return;
      var el = controls && controls[f.key];
      if (!el) return;
      var prev = (el.value === undefined || el.value === null) ? '' : String(el.value);
      el.innerHTML = '';
      var op0 = document.createElement('option');
      op0.value = '';
      op0.textContent = '（不指定默认' + (desc.namespaceLabel || '命名空间') + '）';
      el.appendChild(op0);
      names.forEach(function (d) {
        var op = document.createElement('option');
        op.value = d;
        op.textContent = d;
        el.appendChild(op);
      });
      el.disabled = false;
      el.value = (prev !== '' && names.indexOf(prev) >= 0) ? prev : '';
    });
  }
  function updateDsHeader(desc, kind) {
    if (dsBadgeHost) dsBadgeHost.innerHTML = driverBadge(desc ? desc.id : kind);
    dsTitle.textContent = desc ? ((desc.label || desc.id) + ' 数据源') : ('未知驱动' + (kind ? '（' + kind + '）' : '') + ' · 只读');
  }
  function syncDsUrl() {
    var desc = dsCurrent.desc;
    if (!dsUrlRow || !dsUrl) return;
    if (!desc || !desc.urlPrefix || !dsCurrent.controls) { dsUrlRow.hidden = true; dsUrl.textContent = ''; return; }
    var fs = desc.connectionFields || [];
    var hasHost = false, hasPort = false;
    fs.forEach(function (f) { if (f && f.key === 'host') hasHost = true; if (f && f.key === 'port') hasPort = true; });
    if (!hasHost || !hasPort) { dsUrlRow.hidden = true; dsUrl.textContent = ''; return; }
    var vals = readFields(fs, dsCurrent.controls);
    var host = (vals.host === undefined || vals.host === null) ? '' : String(vals.host);
    var port = (vals.port === undefined || vals.port === null) ? '' : String(vals.port);
    var ns = '';
    var nf = firstNsField(desc);
    if (nf && dsCurrent.controls[nf.key]) ns = String(dsCurrent.controls[nf.key].value || '');
    dsUrl.textContent = String(desc.urlPrefix) + host + ':' + port + (ns ? '/' + ns : '');
    dsUrlRow.hidden = false;
  }
  function bindDsFieldEvents(desc, controls) {
    Object.keys(controls).forEach(function (key) {
      var el = controls[key];
      var isNs = false;
      (desc.connectionFields || []).forEach(function (f) { if (f && f.key === key && f.type === 'namespaces') isNs = true; });
      function edited() {
        if (dsCurrent.desc !== desc) return;
        if (!isNs) resetNsControls(desc, controls, null);
        syncDsUrl();
      }
      el.addEventListener('input', edited);
      el.addEventListener('change', edited);
    });
  }
  function renderDsFields(desc, values) {
    dsCurrent.desc = desc;
    dsCurrent.kind = desc ? desc.id : '';
    dsCurrent.controls = null;
    dsFieldsEl.innerHTML = '';
    if (!desc) return;
    dsCurrent.controls = renderFields(dsFieldsEl, desc.connectionFields || [], values || {}, 'dsF_');
    bindDsFieldEvents(desc, dsCurrent.controls);
  }
  function fillDsForm(en) {
    var kind = entryKind(en);
    var desc = driverOf(kind);
    var opts = (en.options && typeof en.options === 'object') ? en.options : {};
    dsName.value = en.name || '';
    updateDsHeader(desc, kind);
    if (!desc) {
      /* 未知 kind：只读查看，不尝试连接；可删除 */
      dsCurrent.desc = null; dsCurrent.kind = kind; dsCurrent.controls = null;
      dsFieldsEl.innerHTML = '<div class="ds-saved-empty">未知驱动「' + esc(kind) + '」：当前版本无法连接或编辑该条目，仅可查看或删除。</div>';
      setDsMode(false);
      if (dsUrlRow) dsUrlRow.hidden = true;
    } else {
      renderDsFields(desc, opts);
      setDsMode(true);
      syncDsUrl();
    }
    dsStatus.className = 'fm-status';
    dsStatus.textContent = '';
  }
  function resetDsForm(desc) {
    if (!desc) return;
    updateDsHeader(desc);
    dsName.value = desc.defaultName || desc.label || desc.id || '';
    dsName.disabled = false;
    renderDsFields(desc, defaultsOf(desc.connectionFields || []));
    setDsMode(true);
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
          var d = driverOf(entryKind(en));
          var tip = en.name + (d ? ' · ' + d.label : ' · 未知驱动');
          return '<div class="ds-saved-row' + (en.id === dsSelId ? ' is-selected' : '') + '" role="option" data-id="' + esc(en.id) + '" title="' + esc(tip) + '">' + esc(en.name) + '</div>';
        }).join('')
      : '<div class="ds-saved-empty">尚无已保存数据源<br>填写右侧表单后点「确定」</div>';
  }
  function openDsDialog(kind) {
    if (!dsMask) return;
    var desc = driverOf(kind);
    if (!desc || !DRIVER_LIST.some(function (d) { return d.id === desc.id; })) desc = DRIVER_LIST[0] || null;
    if (!desc) { WB.toast(driversError ? '驱动列表不可用，无法新建数据源' : '未安装可用驱动', 'warning', 3200); return; }
    dsEditId = null; dsSelId = null;
    resetDsForm(desc);
    renderDsSaved();
    dsMask.classList.add('is-open');
    dsName.focus(); dsName.select();
  }
  WB.openDsDialog = openDsDialog;
  if (dsMask) {
    dsMask.addEventListener('mousedown', function (e) { if (e.target === dsMask) dsMask.classList.remove('is-open'); });
    document.getElementById('dsCancel').addEventListener('click', function () { dsMask.classList.remove('is-open'); });
    dsTestBtn.addEventListener('click', function () {
      var desc = dsCurrent.desc;
      if (!desc) { WB.toast('未知驱动条目不可连接', 'info', 2600); return; }
      var values = readFields(desc.connectionFields || [], dsCurrent.controls);
      var conn = { kind: desc.id, options: values };
      var where = dsUrl.textContent || desc.label || desc.id;
      dsStatus.className = 'fm-status';
      if (!REAL_MODE) {
        dsStatus.textContent = '正在连接 ' + where + ' …（原型模拟）';
        setTimeout(function () {
          if (dsCurrent.desc !== desc) return;
          dsStatus.className = 'fm-status ok';
          dsStatus.textContent = '已成功 · 47 ms（原型模拟，未发起真实连接）';
          WB.toast('测试连接成功（原型模拟）', 'success');
          populateNsControls(desc, dsCurrent.controls, ['dd_openauthdb', 'hs_crm', 'hs_test']);
          syncDsUrl();
        }, 700);
        return;
      }
      dsStatus.textContent = '正在连接 ' + where + ' …';
      api.testConnection(conn).then(function (msg) {
        if (dsCurrent.desc !== desc) return null;
        dsStatus.className = 'fm-status ok';
        dsStatus.textContent = msg;
        if (!firstNsField(desc)) { WB.toast('测试连接成功', 'success'); return null; }
        return api.listDatabases(conn).then(function (dbs) {
          if (dsCurrent.desc !== desc) return;
          populateNsControls(desc, dsCurrent.controls, dbs);
          syncDsUrl();
          WB.toast('测试连接成功', 'success');
        });
      }).catch(function (e) {
        if (dsCurrent.desc !== desc) return;
        dsStatus.className = 'fm-status err';
        dsStatus.textContent = '连接失败：' + e;
      });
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
      var cur = dsCurrent.desc;
      var desc = (cur && DRIVER_LIST.some(function (d) { return d.id === cur.id; })) ? cur : (DRIVER_LIST[0] || null);
      if (!desc) { WB.toast(driversError ? '驱动列表不可用，无法新建数据源' : '未安装可用驱动', 'warning', 2800); return; }
      dsEditId = null; dsSelId = null;
      resetDsForm(desc);
      renderDsSaved();
      dsName.focus(); dsName.select();
    });
    document.getElementById('dsDel').addEventListener('click', function () {
      if (!REAL_MODE) { WB.toast('浏览器预览无持久化', 'danger'); return; }
      var en = dsList.filter(function (x) { return x.id === dsSelId; })[0];
      if (!en) { WB.toast('先在左侧选择要删除的数据源', 'danger'); return; }
      if (!window.confirm('删除数据源「' + en.name + '」？该操作不可恢复。')) return;
      var next = dsList.filter(function (x) { return x.id !== en.id; });
      api.saveDatasources(next).then(function () {
        dsList = next;
        TREE = TREE.filter(function (n) { return !(n.kind === 'ds' && String(n.dsId) === String(en.id)); });
        reindexTree(); renderTree(); renderSchemaMenu(); syncCapabilities();
        WB.toast('已删除 ' + en.name, 'success');
        dsEditId = null; dsSelId = null;
        var cur = dsCurrent.desc;
        var desc = (cur && DRIVER_LIST.some(function (d) { return d.id === cur.id; })) ? cur : (DRIVER_LIST[0] || null);
        if (desc) resetDsForm(desc);
        renderDsSaved();
      }).catch(function (err) { WB.toast('保存配置失败：' + err, 'danger', 4200); });
    });
    dsCopyBtn.addEventListener('click', function () {
      var en = dsList.filter(function (x) { return x.id === dsSelId; })[0];
      if (!en) { WB.toast('先在左侧选择要复制的数据源', 'danger'); return; }
      var desc = driverOf(entryKind(en));
      if (!desc) { WB.toast('未知驱动条目无法复制', 'info', 2600); return; }
      var opts = {};
      var src = (en.options && typeof en.options === 'object') ? en.options : {};
      Object.keys(src).forEach(function (k) { opts[k] = src[k]; });
      (desc.connectionFields || []).forEach(function (f) { if (f && f.clearOnCopy) opts[f.key] = ''; });
      dsEditId = null; dsSelId = null;
      updateDsHeader(desc);
      dsName.value = en.name + ' 副本';
      dsName.disabled = false;
      renderDsFields(desc, opts);
      setDsMode(true);
      syncDsUrl();
      dsStatus.className = 'fm-status';
      dsStatus.textContent = '';
      renderDsSaved();
      dsName.focus(); dsName.select();
    });
    dsOkBtn.addEventListener('click', function () {
      var desc = dsCurrent.desc;
      if (!desc) { WB.toast('未知驱动条目为只读，不能保存；可删除该条目', 'info', 2800); return; }
      var fields = desc.connectionFields || [];
      var values = readFields(fields, dsCurrent.controls);
      for (var i = 0; i < fields.length; i++) {
        var f = fields[i];
        if (!f || !f.required) continue;
        var v = values[f.key];
        if (v === '' || v === null || v === undefined) {
          dsStatus.className = 'fm-status err';
          dsStatus.textContent = '请填写「' + (f.label || f.key) + '」';
          return;
        }
      }
      var label = dsName.value.trim() || desc.defaultName || desc.label || desc.id;
      var nsField = firstNsField(desc);
      if (!REAL_MODE) {
        var db = (nsField && dsCurrent.controls[nsField.key]) ? String(dsCurrent.controls[nsField.key].value || '') : '';
        var id = 'ds-user-' + (++dsSeq);
        var pconn = { kind: desc.id, options: values };
        var node = { id: id, kind: 'ds', dsId: id, driverKind: desc.id, conn: pconn, label: label, badge: db ? '1' : '0', children: [] };
        if (db) node.children.push({ id: 'rdb-' + id + '-' + db, kind: 'namespace', dsId: id, driverKind: desc.id, conn: pconn, namespace: db, label: db, children: [] });
        TREE.push(node); reindexTree();
        state.expanded.add(id); state.selectedId = id;
        renderTree(); syncCapabilities();
        dsMask.classList.remove('is-open');
        WB.toast('已创建数据源 ' + label + '（原型 · 静态）', 'success');
        return;
      }
      var base = dsEditId ? dsList.filter(function (x) { return x.id === dsEditId; })[0] : null;
      var entry = { id: base ? base.id : 'ds-' + Date.now(), name: label, kind: desc.id, options: values };
      dsStatus.className = 'fm-status';
      dsStatus.textContent = '正在连接并保存…';
      api.listDatabases(connOfEntry(entry)).then(function (dbs) {
        var next = base ? dsList.map(function (x) { return x.id === base.id ? entry : x; }) : dsList.concat([entry]);
        return api.saveDatasources(next).then(function () { return { dbs: dbs || [], next: next }; });
      }).then(function (r) {
        dsList = r.next;
        var node = makeRealDsNode(entry, r.dbs);
        TREE = base ? TREE.map(function (n) { return (n.kind === 'ds' && String(n.dsId) === String(base.id)) ? node : n; }) : TREE.concat([node]);
        reindexTree();
        state.expanded.add(node.id); state.selectedId = node.id;
        renderTree(); renderSchemaMenu(); syncCapabilities();
        dsSelId = entry.id; dsEditId = null;
        renderDsSaved();
        dsMask.classList.remove('is-open');
        WB.toast((base ? '已更新 ' : '已连接 ') + label + ' · ' + r.dbs.length + ' 个' + (desc.namespaceLabel || '命名空间'), 'success');
      }).catch(function (e) {
        dsStatus.className = 'fm-status err';
        dsStatus.textContent = '连接失败：' + e;
      });
    });
    document.addEventListener('keydown', function (e) {
      if (e.key === 'Escape' && dsMask.classList.contains('is-open')) dsMask.classList.remove('is-open');
    });
  }

  /* 真实模式：先 loadDrivers（已发起，失败也 resolve 为空列表）再 bootReal 读配置建树 */
  loadDrivers().then(function () {
    renderDsMenu();
    if (REAL_MODE) bootReal();
  });
})();

/* Monaco 引导：vendor 免构建 AMD；worker 指向同目录最小兼容桩（vendor 未附带官方 worker 包，避免请求缺失的 workerMain.js） */
if (!window.MonacoEnvironment) window.MonacoEnvironment = {};
if (!window.MonacoEnvironment.getWorkerUrl) window.MonacoEnvironment.getWorkerUrl = function () { return 'lib/vendor/monaco/min/vs/base/worker/workerMain.js'; };
require.config({ paths: { vs: 'lib/vendor/monaco/min/vs' } });
require(['vs/editor/editor.main'], initMonaco);
