"use strict";
/* app.js — 共享运行时：Toast、命令总线、命令面板（自写实现） */
var WB = (function () {
  var listeners = Object.create(null);
  var stack = document.getElementById('toastStack');
  var ICONS = { ok: 'i-check', info: 'i-info', warning: 'i-warn', danger: 'i-close' };

  function toast(msg, type, ms) {
    type = type || 'info';
    var t = document.createElement('div');
    t.className = 'wb-toast ' + type;
    t.setAttribute('role', 'status');
    var svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    svg.setAttribute('class', 'ic ic-sm');
    var use = document.createElementNS('http://www.w3.org/2000/svg', 'use');
    use.setAttribute('href', '#' + (ICONS[type] || ICONS.info));
    svg.appendChild(use);
    var span = document.createElement('span');
    span.textContent = msg;
    t.appendChild(svg); t.appendChild(span);
    stack.appendChild(t);
    setTimeout(function () {
      if (!t.parentNode) return;
      t.style.opacity = '0';
      setTimeout(function () { if (t.parentNode) t.parentNode.removeChild(t); }, 160);
    }, ms || 2600);
  }

  function on(name, fn) { listeners[name] = fn; }
  function exec(name, arg) {
    if (listeners[name]) return listeners[name](arg);
    if (WB.__dispatch) return WB.__dispatch(name, arg);
    WB.toast('未知命令：' + name, 'warning');
  }

  /* ---- 命令面板 ---- */
  var mask = document.getElementById('paletteMask');
  var input = document.getElementById('paletteInput');
  var listEl = document.getElementById('paletteList');
  var items = [];        /* 由 workbench.js 注册 {id,cat,icon,label,cmd} */
  var filtered = [];
  var sel = 0;

  function isOpen() { return mask.classList.contains('is-open'); }
  function render() {
    listEl.innerHTML = '';
    if (!filtered.length) {
      var e = document.createElement('div'); e.className = 'pal-empty';
      e.textContent = '没有匹配的命令 · ESC 关闭';
      listEl.appendChild(e); return;
    }
    filtered.forEach(function (it, i) {
      var b = document.createElement('button');
      b.className = 'pal-item' + (i === sel ? ' is-sel' : '');
      b.setAttribute('role', 'option');
      var svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
      svg.setAttribute('class', 'ic ic-sm');
      var use = document.createElementNS('http://www.w3.org/2000/svg', 'use');
      use.setAttribute('href', '#' + it.icon);
      svg.appendChild(use);
      var lab = document.createElement('span'); lab.textContent = it.label;
      var cat = document.createElement('span'); cat.className = 'pal-cat'; cat.textContent = it.cat;
      b.appendChild(svg); b.appendChild(lab); b.appendChild(cat);
      b.addEventListener('click', function () { runAt(i); });
      listEl.appendChild(b);
    });
    var cur = listEl.children[sel];
    if (cur && cur.scrollIntoView) cur.scrollIntoView({ block: 'nearest' });
  }
  function filter() {
    var q = input.value.trim().toLowerCase();
    filtered = items.filter(function (it) {
      if (it.cap && WB.can && !WB.can(it.cap)) return false;
      return (it.label + ' ' + it.cat + ' ' + it.id).toLowerCase().indexOf(q) >= 0;
    });
    sel = 0;
    render();
  }
  function runAt(i) {
    var it = filtered[i];
    if (!it) return;
    close();
    WB.exec(it.cmd);
  }
  function open() {
    mask.classList.add('is-open');
    input.value = '';
    filter();
    setTimeout(function () { input.focus(); }, 0);
  }
  function close() { mask.classList.remove('is-open'); }
  function toggle() { if (isOpen()) close(); else open(); }

  input.addEventListener('input', filter);
  input.addEventListener('keydown', function (e) {
    if (e.key === 'ArrowDown') { e.preventDefault(); if (filtered.length) { sel = Math.min(sel + 1, filtered.length - 1); render(); } }
    else if (e.key === 'ArrowUp') { e.preventDefault(); if (filtered.length) { sel = Math.max(sel - 1, 0); render(); } }
    else if (e.key === 'Enter') { e.preventDefault(); runAt(sel); }
    else if (e.key === 'Escape') { close(); }
  });
  mask.addEventListener('mousedown', function (e) { if (e.target === mask) close(); });

  return {
    toast: toast,
    on: on,
    exec: exec,
    palette: { open: open, close: close, toggle: toggle, setItems: function (v) { items = v; }, isOpen: isOpen }
  };
})();
