"use strict";
/* ============ 初始化 ============ */
(function init() {
  resetStaleTx();
  restoreSession();
  if (REAL_MODE) {
    TREE.length = 0; reindexTree(); bootReal();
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
  sessionReady = true;
  scheduleSaveSession();
  if (sessionSavedDropped > 0) WB.toast('上次会话有 ' + sessionSavedDropped + ' 个页签超出 ' + SESSION_MAX_TABS + ' 个上限未保存；已恢复包含激活页签的 ' + state.tabs.length + ' 个页签', 'warning', 6000);

  /* ============ 数据源菜单（当前仅支持 MySQL 单一真实项）+ MySQL 数据源对话框 ============ */
  var dsFlyoutEl = document.getElementById('dsFlyout');
  if (dsFlyoutEl) dsFlyoutEl.innerHTML = '<div class="wb-grp">当前仅支持 MySQL</div>'
    + '<button class="wb-mi" data-cmd="openDsDialog" data-variant="MySQL" role="menuitem" title="当前仅支持 MySQL">'
    + '<span class="wb-mi-ic"><span class="drv-ic" style="background:#0e739a">My</span></span>'
    + '<span>MySQL</span></button>';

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

  /* MySQL 数据源对话框（静态原型：不发起真实连接） */
  var dsMask = document.getElementById('dsMask');
  var dsTitle = document.getElementById('dsTitle');
  var dsName = document.getElementById('dsName');
  var dsHost = document.getElementById('dsHost');
  var dsPort = document.getElementById('dsPort');
  var dsUser = document.getElementById('dsUser');
  var dsPass = document.getElementById('dsPass');
  var dsDb = document.getElementById('dsDb');
  var dsUrl = document.getElementById('dsUrl');
  var dsStatus = document.getElementById('dsStatus');
  var dsSeq = 0;
  var dsSavedList = document.getElementById('dsSavedList');
  var dsEditId = null;   // null=新增模式；非空=正在编辑该 id 的已保存连接
  var dsSelId = null;    // 左侧列表当前选中
  function fillDsForm(en) {
    dsName.value = en.name;
    dsHost.value = en.host;
    dsPort.value = String(en.port);
    dsUser.value = en.user;
    dsPass.value = en.password || '';
    dsDb.disabled = true;
    dsDb.innerHTML = '<option value="' + esc(en.default_db || '') + '">' + esc(en.default_db || '先「测试连接」加载服务器数据库') + '</option>';
    syncDsUrl();
    dsStatus.className = 'fm-status';
    dsStatus.textContent = '';
  }
  function resetDsForm() {
    dsName.value = 'MySQL@localhost';
    dsHost.value = 'localhost';
    dsPort.value = '3306';
    dsUser.value = 'root';
    dsPass.value = '';
    dsDb.disabled = true;
    dsDb.innerHTML = '<option value="">先「测试连接」加载服务器数据库</option>';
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
          return '<div class="ds-saved-row' + (en.id === dsSelId ? ' is-selected' : '') + '" role="option" data-id="' + esc(en.id) + '" title="' + esc(en.name) + '">' + esc(en.name) + '</div>';
        }).join('')
      : '<div class="ds-saved-empty">尚无已保存数据源<br>填写右侧表单后点「确定」</div>';
  }
  function syncDsUrl() {
    if (!dsUrl) return;
    var host = dsHost.value.trim() || 'localhost';
    var port = dsPort.value.trim() || '3306';
    var db = dsDb.value.trim();
    dsUrl.textContent = 'jdbc:mysql://' + host + ':' + port + (db ? '/' + db : '');
  }
  function openDsDialog() {
    if (!dsMask) return;
    dsTitle.textContent = 'MySQL 数据源';
    dsEditId = null; dsSelId = null;
    resetDsForm();
    renderDsSaved();
    dsMask.classList.add('is-open');
    dsName.focus(); dsName.select();
  }
  WB.openDsDialog = openDsDialog;
  if (dsMask) {
    [dsHost, dsPort].forEach(function (inp) { inp.addEventListener('input', syncDsUrl); });
    dsDb.addEventListener('change', syncDsUrl);
    dsMask.addEventListener('mousedown', function (e) { if (e.target === dsMask) dsMask.classList.remove('is-open'); });
    document.getElementById('dsCancel').addEventListener('click', function () { dsMask.classList.remove('is-open'); });
    document.getElementById('dsTest').addEventListener('click', function () {
      dsStatus.className = 'fm-status';
      if (REAL_MODE) {
        var conn = { host: dsHost.value.trim(), port: parseInt(dsPort.value, 10) || 3306, user: dsUser.value.trim(), password: dsPass.value };
        dsStatus.textContent = '正在连接 ' + dsUrl.textContent + ' …';
        TAURI.invoke('test_connection', conn).then(function (msg) {
          dsStatus.className = 'fm-status ok';
          dsStatus.textContent = msg;
          return TAURI.invoke('list_databases', conn);
        }).then(function (dbs) {
          dsDb.disabled = false;
          dsDb.innerHTML = '<option value="">（不指定默认库）</option>'
            + dbs.map(function (d) { return '<option>' + esc(d) + '</option>'; }).join('');
          WB.toast('测试连接成功', 'success');
        }).catch(function (e) {
          dsStatus.className = 'fm-status err';
          dsStatus.textContent = '连接失败：' + e;
        });
        return;
      }
      dsStatus.textContent = '正在连接 ' + dsUrl.textContent + ' …（原型模拟）';
      setTimeout(function () {
        dsStatus.className = 'fm-status ok';
        dsStatus.textContent = '已成功 · 47 ms（原型模拟，未发起真实连接）';
        WB.toast('测试连接成功（原型模拟）', 'success');
        dsDb.disabled = false;
        dsDb.innerHTML = '<option value="">（不指定默认库）</option>'
          + ['dd_openauthdb', 'hs_crm', 'hs_test'].map(function (d) { return '<option>' + d + '</option>'; }).join('');
      }, 700);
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
      dsEditId = null; dsSelId = null;
      resetDsForm();
      renderDsSaved();
      dsName.focus(); dsName.select();
    });
    document.getElementById('dsDel').addEventListener('click', function () {
      if (!REAL_MODE) { WB.toast('浏览器预览无持久化', 'danger'); return; }
      var en = dsList.filter(function (x) { return x.id === dsSelId; })[0];
      if (!en) { WB.toast('先在左侧选择要删除的数据源', 'danger'); return; }
      if (!window.confirm('删除数据源「' + en.name + '」？该操作不可恢复。')) return;
      dsList = dsList.filter(function (x) { return x.id !== en.id; });
      TREE = TREE.filter(function (n) { return n.id !== 'rds-' + en.id; });
      reindexTree(); renderTree();
      TAURI.invoke('save_datasources', { list: dsList }).then(function () {
        WB.toast('已删除 ' + en.name, 'success');
      }).catch(function (err) { WB.toast('保存配置失败：' + err, 'danger', 4200); });
      dsEditId = null; dsSelId = null;
      resetDsForm(); renderDsSaved();
    });
    document.getElementById('dsCopy').addEventListener('click', function () {
      var en = dsList.filter(function (x) { return x.id === dsSelId; })[0];
      if (!en) { WB.toast('先在左侧选择要复制的数据源', 'danger'); return; }
      dsEditId = null; dsSelId = null;
      fillDsForm({ name: en.name + ' 副本', host: en.host, port: en.port, user: en.user, password: en.password, default_db: '' });
      dsName.value = en.name + ' 副本';
      renderDsSaved();
      dsName.focus(); dsName.select();
    });
    document.getElementById('dsOk').addEventListener('click', function () {
      var label = dsName.value.trim() || 'MySQL';
      if (!REAL_MODE) {
        var db = dsDb.value;
        var id = 'ds-user-' + (++dsSeq);
        var node = { id: id, kind: 'ds', ds: 'mysql', label: label, badge: db ? '1' : '0', children: db
          ? [{ id: 'sc-' + id, kind: 'schema', ds: 'mysql', schema: db, label: db, children: [] }]
          : [] };
        TREE.push(node); nodeById[id] = node;
        if (db) nodeById['sc-' + id] = node.children[0];
        state.expanded.add(id); state.selectedId = id;
        renderTree();
        dsMask.classList.remove('is-open');
        WB.toast('已创建数据源 ' + label + '（原型 · 静态）', 'success');
        return;
      }
      var base = dsEditId ? dsList.filter(function (x) { return x.id === dsEditId; })[0] : null;
      var entry = {
        id: base ? base.id : 'ds-' + Date.now(),
        name: label,
        host: dsHost.value.trim(),
        port: parseInt(dsPort.value, 10) || 3306,
        user: dsUser.value.trim(),
        password: dsPass.value,
        default_db: dsDb.value || ''
      };
      var conn = { host: entry.host, port: entry.port, user: entry.user, password: entry.password };
      TAURI.invoke('list_databases', conn).then(function (dbs) {
        if (base) {
          dsList = dsList.map(function (x) { return x.id === base.id ? entry : x; });
        } else {
          dsList.push(entry);
        }
        return TAURI.invoke('save_datasources', { list: dsList }).then(function () { return dbs; });
      }).then(function (dbs) {
        var node = makeRealDsNode(entry, dbs);
        if (base) {
          TREE = TREE.map(function (n) { return n.id === 'rds-' + base.id ? node : n; });
        } else {
          TREE.push(node);
        }
        reindexTree();
        state.expanded.add(node.id); state.selectedId = node.id;
        renderTree();
        dsSelId = entry.id; dsEditId = null;
        renderDsSaved();
        dsMask.classList.remove('is-open');
        WB.toast((base ? '已更新 ' : '已连接 ') + label + ' · ' + dbs.length + ' 个数据库', 'success');
      }).catch(function (e) {
        dsStatus.className = 'fm-status err';
        dsStatus.textContent = '连接失败：' + e;
      });
    });
    document.addEventListener('keydown', function (e) {
      if (e.key === 'Escape' && dsMask.classList.contains('is-open')) dsMask.classList.remove('is-open');
    });
  }
})();

/* Monaco 引导：vendor 免构建 AMD；worker 指向同目录最小兼容桩（vendor 未附带官方 worker 包，避免请求缺失的 workerMain.js） */
if (!window.MonacoEnvironment) window.MonacoEnvironment = {};
if (!window.MonacoEnvironment.getWorkerUrl) window.MonacoEnvironment.getWorkerUrl = function () { return 'lib/vendor/monaco/min/vs/base/worker/workerMain.js'; };
require.config({ paths: { vs: 'lib/vendor/monaco/min/vs' } });
require(['vs/editor/editor.main'], initMonaco);
