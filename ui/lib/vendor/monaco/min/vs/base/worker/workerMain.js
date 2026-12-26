/* Datum 最小 Monaco worker 兼容桩。
 * vendor 只内嵌了 editor.main.js（无官方 editor.worker / workerMain 包），默认工厂请求
 * vs/base/worker/workerMain.js 会 404。SQL 高亮、补全、输入与快捷键均在主线程，
 * 这里按 SimpleWorker 协议做最小应答：$ping 返回 pong，其余查询返回安全空结果，
 * 不 importScripts、不联网、不再加载其它文件。 */
self.onmessage = function (ev) {
  var m = ev && ev.data;
  if (!m || typeof m !== 'object' || m.req === undefined || m.type !== 0) return; /* 只应答请求；忽略订阅/取消订阅等通知 */
  var res;
  switch (m.method) {
    case '$ping': res = 'pong'; break;
    case '$computeLinks': res = null; break;
    case '$computeMoreMinimalEdits': res = Array.isArray(m.args && m.args[1]) ? m.args[1] : []; break;
    case '$computeUnicodeHighlights': res = { ranges: [], hasMore: false, ambiguousCharacterCount: 0, invisibleCharacterCount: 0, nonBasicAsciiCharacterCount: 0 }; break;
    case '$findSectionHeaders': res = []; break;
    case '$computeWordRanges': res = {}; break;
    case '$textualSuggest': res = { words: [], duration: 0 }; break;
    case '$computeDefaultDocumentColors': res = []; break;
    case '$navigateValueSet': res = null; break;
    case '$computeDiff': res = null; break;
    default: res = undefined;
  }
  /* 应答帧字段是 seq（对应请求的 req），不是 req */
  self.postMessage({ vsWorker: m.vsWorker, seq: m.req, res: res, type: 1 });
};
