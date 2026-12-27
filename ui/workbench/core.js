"use strict";
/* workbench.js — Datum 工作台原型主逻辑（自写实现，数据全部静态/占位生成） */

/* ============ 常量与静态数据 ============ */
var KEYWORD_LIST = ('SELECT FROM WHERE AND OR NOT NULL IS IN EXISTS BETWEEN LIKE ILIKE GROUP BY ORDER LIMIT OFFSET AS JOIN LEFT RIGHT INNER OUTER FULL ON USING UNION ALL DISTINCT INSERT INTO VALUES UPDATE SET DELETE CREATE TABLE ALTER DROP INDEX VIEW SCHEMA PRIMARY KEY FOREIGN REFERENCES DEFAULT CONSTRAINT EXPLAIN ANALYZE BUFFERS VERBOSE INTERVAL CASE WHEN THEN ELSE END ASC DESC HAVING WITH RECURSIVE RETURNING TRUNCATE CASCADE IF BEGIN COMMIT ROLLBACK').split(' ');
var KEYWORDS = new Set(KEYWORD_LIST);
var TYPE_WORDS = new Set(('INT INTEGER BIGINT SMALLINT TEXT VARCHAR CHAR NUMERIC DECIMAL BOOLEAN DATE TIMESTAMP TIMESTAMPTZ JSON JSONB UUID SERIAL REAL DOUBLE BYTEA').split(' '));
var FUNC_WORDS = new Set(('COUNT SUM AVG MIN MAX COALESCE DATE_TRUNC NOW LOWER UPPER LENGTH ROUND CAST PG_SIZE_PRETTY PG_TOTAL_RELATION_SIZE PG_RELATION_SIZE SUBSTRING CONCAT').split(' '));

var TABLES = ['crm_calendar', 'crm_ddi', 'crm_ddi_by_window', 'crm_ddi_sync', 'crm_dict_type', 'crm_drugstore_affiliation', 'crm_drugstore_affiliation_by_window', 'crm_drugstore_affiliation_sync', 'crm_estimate_sale', 'crm_f1_f2', 'crm_f1_f2_sync', 'crm_fill_config', 'crm_hospital_property', 'crm_index', 'crm_index_by_window', 'crm_job_agent_ym', 'crm_job_by_window', 'crm_job_hospital_by_window', 'crm_job_hospital_ym', 'crm_job_hospital_ym_sync', 'crm_job_ym', 'crm_job_ym_f1_f2_period'];

var COL_DEF = {
  crm_calendar: [['id', 'bigint', 'pk'], ['title', 'varchar(128)'], ['clinic_id', 'int'], ['doctor_id', 'int'], ['start_time', 'datetime'], ['end_time', 'datetime'], ['status', 'varchar(16)'], ['created_at', 'datetime']],
  crm_index: [['id', 'bigint', 'pk'], ['index_code', 'varchar(32)'], ['index_name', 'varchar(128)'], ['period', 'varchar(8)'], ['value', 'decimal(18,4)']],
  crm_hospital_property: [['id', 'bigint', 'pk'], ['hospital_code', 'varchar(32)'], ['property_key', 'varchar(64)'], ['property_value', 'varchar(255)']],
  crm_dict_type: [['id', 'bigint', 'pk'], ['dict_code', 'varchar(32)', 'uq'], ['dict_name', 'varchar(128)'], ['enabled', 'tinyint(1)']]
};
function colsOf(name) {
  var def = COL_DEF[name] || [['id', 'bigint', 'pk'], ['code', 'varchar(32)'], ['name', 'varchar(128)'], ['status', 'varchar(16)'], ['created_at', 'datetime']];
  return def.map(function (r) { return { name: r[0], type: r[1], pk: r[2] === 'pk', uq: r[2] === 'uq' }; });
}

var PG_SCHEMAS = [['crm_pub', '0/5'], ['demo', '0/3'], ['postgres', '1/3'], ['prj_spic', '0/6'], ['rxsop_601', '5']];
/* 预览夹具（仅 !REAL_MODE 演示）：与真实树同一节点模型 {id,kind,dsId,driverKind,conn,namespace,...}；真实路径不使用此数据 */
function previewConn(kind) { return { kind: kind, options: {} }; }
function previewNsNode(id, driverKind, ns, extra) {
  var n = { id: id, kind: 'namespace', dsId: id === 'sc-dd' || id === 'sc-hs-crm' || id === 'sc-hs-test' ? 'ds-mysql' : 'ds-pg-prd', driverKind: driverKind, conn: previewConn(driverKind), namespace: ns, label: ns, children: [] };
  if (extra) Object.keys(extra).forEach(function (k) { n[k] = extra[k]; });
  return n;
}
var TREE = [
  { id: 'ds-pg-prd', kind: 'ds', dsId: 'ds-pg-prd', driverKind: 'pg', conn: previewConn('pg'), label: 'sd-pg-prd', badge: '5', children: PG_SCHEMAS.map(function (s) {
    return previewNsNode('pgs-' + s[0], 'pg', s[0], { badge: s[1] });
  }).concat([{ id: 'grp-srv', kind: 'folder', dsId: 'ds-pg-prd', driverKind: 'pg', label: '服务器对象', children: [] }]) },
  { id: 'ds-pg-dev', kind: 'ds', dsId: 'ds-pg-dev', driverKind: 'pg', conn: previewConn('pg'), label: 'sd-pg-dev', badge: '8', children: [] },
  { id: 'ds-mysql', kind: 'ds', dsId: 'ds-mysql', driverKind: 'mysql', conn: previewConn('mysql'), label: 'sd-mysql-dev', badge: '12', children: [
    previewNsNode('sc-dd', 'mysql', 'dd_openauthdb', { dsId: 'ds-mysql' }),
    previewNsNode('sc-hs-crm', 'mysql', 'hs_crm', { dsId: 'ds-mysql' }),
    previewNsNode('sc-hs-test', 'mysql', 'hs_test', { dsId: 'ds-mysql', children: [
      { id: 'grp-tables', kind: 'folder', dsId: 'ds-mysql', driverKind: 'mysql', namespace: 'hs_test', label: '表', badge: '49', children: TABLES.map(function (t) {
        return { id: 't-' + t, kind: 'table', dsId: 'ds-mysql', driverKind: 'mysql', conn: previewConn('mysql'), namespace: 'hs_test', label: t, children: colsOf(t).map(function (c) {
          return { id: 'col-' + t + '-' + c.name, kind: 'column', dsId: 'ds-mysql', driverKind: 'mysql', conn: previewConn('mysql'), namespace: 'hs_test', table: t, label: c.name, type: c.type, pk: c.pk, uq: c.uq, children: null };
        }) };
      }) }
    ] })
  ] }
];
var INIT_EXPANDED = ['ds-pg-prd', 'ds-mysql', 'sc-hs-crm', 'sc-hs-test', 'grp-tables'];

function pad2(n) { return (n < 10 ? '0' : '') + n; }
function timeStr() { var d = new Date(); return pad2(d.getHours()) + ':' + pad2(d.getMinutes()) + ':' + pad2(d.getSeconds()); }

/* §6.2 calendar 数据集（128 行，占位生成公式） */
function buildCalendar() {
  var titles = ['晨间查房', '专家门诊', '复诊随访', '健康宣教', '多学科会诊', '夜间急诊', '术后复查', '慢病管理'];
  var zones = ['一诊区', '二诊区', '三诊区', '特需门诊'];
  var statuses = ['completed', 'confirmed', 'confirmed', 'scheduled', 'completed', 'cancelled', 'confirmed'];
  var rows = [];
  for (var i = 0; i < 128; i++) {
    var day = 1 + (i % 21);
    var hour = 8 + ((i * 5 + 3) % 10);
    var minute = [0, 15, 30, 45][(i * 3) % 4];
    var dur = [30, 45, 60][(i * 7) % 3];
    var endTotal = hour * 60 + minute + dur;
    rows.push({
      id: 880301 + i,
      title: titles[(i * 5 + 1) % 8] + ' · ' + zones[i % 4],
      clinic_id: 101 + ((i * 7) % 28),
      doctor_id: 2001 + ((i * 5) % 22),
      start_time: '2026-12-' + pad2(day) + ' ' + pad2(hour) + ':' + pad2(minute) + ':00',
      end_time: '2026-12-' + pad2(day) + ' ' + pad2(Math.floor(endTotal / 60)) + ':' + pad2(endTotal % 60) + ':00',
      status: statuses[(i * 3 + day) % 7]
    });
  }
  return rows;
}

var CAL_COLS = [
  { name: 'id', type: 'bigint', kind: 'num' },
  { name: 'title', type: 'varchar(128)', kind: 'text' },
  { name: 'clinic_id', type: 'int', kind: 'num' },
  { name: 'doctor_id', type: 'int', kind: 'num' },
  { name: 'start_time', type: 'datetime', kind: 'date' },
  { name: 'end_time', type: 'datetime', kind: 'date' },
  { name: 'status', type: 'varchar(16)', kind: 'text' }
];
var CAL_ROWS = buildCalendar().map(function (r) { return [r.id, r.title, r.clinic_id, r.doctor_id, r.start_time, r.end_time, r.status]; });
var DS_CALENDAR = { name: 'crm_calendar', cols: CAL_COLS, rows: CAL_ROWS };

var DS_PREVIEW = {
  name: 'crm_calendar',
  cols: [CAL_COLS[0], CAL_COLS[1], CAL_COLS[2], CAL_COLS[4], CAL_COLS[6]],
  rows: CAL_ROWS.slice(0, 6).map(function (r) { return [r[0], r[1], r[2], r[4], r[6]]; })
};

var DS_TABLE_STATUS = {
  name: 'table_status',
  cols: [
    { name: 'table_name', type: 'varchar(64)', kind: 'text' },
    { name: 'engine', type: 'varchar(16)', kind: 'text' },
    { name: 'rows_est', type: 'bigint', kind: 'num' },
    { name: 'data_size', type: 'varchar(16)', kind: 'text' },
    { name: 'index_size', type: 'varchar(16)', kind: 'text' },
    { name: 'comment', type: 'varchar(255)', kind: 'text' }
  ],
  rows: [
    ['crm_calendar', 'InnoDB', 1284220, '312 MB', '96 MB', '医生排班与日程'],
    ['crm_ddi', 'InnoDB', 482110, '128 MB', '40 MB', '药物相互作用字典'],
    ['crm_estimate_sale', 'InnoDB', 2044118, '640 MB', '210 MB', '预估销售额'],
    ['crm_job_ym', 'InnoDB', 98211, '44 MB', '12 MB', '年度任务'],
    ['crm_index', 'InnoDB', 1284, '1 MB', '0.2 MB', '指标字典'],
    ['crm_hospital_property', 'InnoDB', 3104, '2 MB', '0.5 MB', '院区属性']
  ]
};

/* ============ 状态 ============ */
var state = {
  theme: 'light', density: 'standard',
  tx: 'auto', schema: 'hs_test',
  hideCounts: false, hideEmpty: false,
  expanded: new Set(INIT_EXPANDED),
  selectedId: 't-crm_calendar',
  tabs: [],
  active: 0, seq: 0,
  dataset: DS_CALENDAR, sort: null, selRow: null, focusCell: null, countCls: '',
  results: [], activeResult: 0,
  pendingEdits: 0, undoStack: [], txStatus: 'idle',
  notes: [], running: false, cancelling: false, txBusy: false, runConn: null,
  treeVis: []
};

/* ============ DOM ============ */
function $(id) { return document.getElementById(id); }
var appEl = $('wbApp'), treeEl = $('tree'), tabList = $('tabList'), bcConsole = $('bcConsole');
var checkIcon = $('checkIcon');
var band = $('band'), resTabs = $('resTabs');
var paneGrid = $('paneGrid'), paneOut = $('paneOut'), panePlan = $('panePlan');
var btnRun = $('btnRun'), btnStop = $('btnStop'), btnTree = $('btnTree');
var txLabelEl = $('txLabel'), schemaLabelEl = $('schemaLabel');
var sbSchema = $('sbSchema'), sbTx = $('sbTx'), sbDensity = $('sbDensity'), sbCursor = $('sbCursor'), sbRefresh = $('sbRefresh'), sbRefreshLabel = $('sbRefreshLabel'), sbRefreshTime = $('sbRefreshTime'), sbRefreshFill = $('sbRefreshFill');
var notifyEmpty = $('notifyEmpty'), notifyList = $('notifyList');

function esc(s) { return String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;'); }
function activeTab() { return state.tabs[state.active]; }
function tabText(t) { return t.name + (t.db ? ' · ' + t.db : ''); }
