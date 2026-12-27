use serde::{Deserialize, Serialize};

/// 持久化的数据源条目（契约 v2：{id,name,kind,options}；旧 v1 平铺由 config 读取时迁移）
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct Datasource {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) options: serde_json::Value,
}

/// 连接类命令的统一入参信封（Tauri 平铺参数，不是嵌套对象）：kind/options 为契约 v2，旧平铺字段保留兼容
#[derive(Deserialize, Clone, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConnArgs {
    #[serde(default)]
    pub(crate) kind: Option<String>,
    #[serde(default)]
    pub(crate) options: Option<serde_json::Value>,
    #[serde(default)]
    pub(crate) host: Option<String>,
    #[serde(default)]
    pub(crate) port: Option<u16>,
    #[serde(default)]
    pub(crate) user: Option<String>,
    #[serde(default)]
    pub(crate) password: Option<String>,
    #[serde(default)]
    pub(crate) default_db: Option<String>,
}

impl ConnArgs {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        kind: Option<String>,
        options: Option<serde_json::Value>,
        host: Option<String>,
        port: Option<u16>,
        user: Option<String>,
        password: Option<String>,
        default_db: Option<String>,
    ) -> Self {
        Self {
            kind,
            options,
            host,
            port,
            user,
            password,
            default_db,
        }
    }
}

/// 连接规格：驱动注册键 + 该驱动归一化后的 options
#[derive(Clone, Debug)]
pub(crate) struct ConnSpec {
    pub(crate) kind: String,
    pub(crate) options: serde_json::Value,
}

/// 归一化列类型分类（只用于对齐/输入控件/导出字面量判定，不是 JSON 值类型）
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ValueKind {
    Num,
    Date,
    Text,
    Bool,
    Binary,
    Json,
    Other,
}

/// 驱动描述符（list_drivers 返回；字段形状见 architecture-plan §2.2）
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DriverDescriptor {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) badge: Badge,
    pub(crate) default_name: String,
    pub(crate) url_prefix: Option<String>,
    pub(crate) namespace_label: String,
    pub(crate) connection_fields: Vec<OptionField>,
    pub(crate) capabilities: Capabilities,
    pub(crate) ddl: DdlDescriptor,
    pub(crate) editor: EditorDescriptor,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct Badge {
    pub(crate) text: String,
    pub(crate) color: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OptionField {
    pub(crate) key: String,
    pub(crate) label: String,
    #[serde(rename = "type")]
    pub(crate) field_type: String,
    pub(crate) required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) default: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) placeholder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) options: Option<Vec<SelectOption>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) clear_on_copy: Option<bool>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct SelectOption {
    pub(crate) value: String,
    pub(crate) label: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Capabilities {
    pub(crate) query: QueryCaps,
    pub(crate) transaction: TransactionCaps,
    pub(crate) table: TableCaps,
    pub(crate) alter: AlterCaps,
    pub(crate) export: ExportCaps,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QueryCaps {
    pub(crate) cancel: String,
    pub(crate) readonly: String,
    pub(crate) explain: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct TransactionCaps {
    pub(crate) manual: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TableCaps {
    pub(crate) edit: bool,
    pub(crate) values_filter: bool,
    pub(crate) show_create: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AlterCaps {
    pub(crate) table: bool,
    pub(crate) create_database: bool,
    pub(crate) create_table: bool,
    pub(crate) add: bool,
    pub(crate) drop: bool,
    pub(crate) rename: bool,
    pub(crate) change_type: bool,
    pub(crate) change_nullable: bool,
    pub(crate) change_default: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExportCaps {
    pub(crate) full_table: bool,
    pub(crate) sql_insert: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct DdlDescriptor {
    pub(crate) types: Vec<TypeSpec>,
    #[serde(rename = "databaseFields")]
    pub(crate) database_fields: Vec<OptionField>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TypeSpec {
    pub(crate) name: String,
    pub(crate) params: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) placeholder: Option<String>,
    pub(crate) auto_increment: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EditorDescriptor {
    pub(crate) keywords: Vec<String>,
    pub(crate) functions: Vec<String>,
    pub(crate) identifier_quote: String,
}

#[derive(Serialize)]
pub(crate) struct ColumnInfo {
    pub(crate) name: String,
    pub(crate) ty: String,
    pub(crate) pk: bool,
    pub(crate) uq: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct StmtCol {
    pub(crate) name: String,
    pub(crate) ty: String,
    pub(crate) kind: ValueKind,
}

#[derive(Serialize)]
pub(crate) struct StmtResult {
    pub(crate) kind: &'static str, // "select" | "dml"
    pub(crate) columns: Vec<StmtCol>,
    pub(crate) rows: Vec<Vec<serde_json::Value>>,
    pub(crate) affected: Option<u64>,
    pub(crate) truncated: bool,
    pub(crate) ms: u64,
}

#[derive(Serialize)]
pub(crate) struct TableColumnMeta {
    pub(crate) name: String,
    pub(crate) ty: String,
    pub(crate) kind: ValueKind,
    pub(crate) nullable: bool,
    #[serde(rename = "default")]
    pub(crate) default_value: Option<String>,
    pub(crate) extra: String,
    pub(crate) pk: bool,
    pub(crate) auto: bool,
    pub(crate) generated: bool,
    pub(crate) binary: bool,
}

#[derive(Serialize)]
pub(crate) struct TableMeta {
    pub(crate) columns: Vec<TableColumnMeta>,
    pub(crate) pk: Vec<String>,
    pub(crate) editable: bool,
    pub(crate) reason: String,
}

#[derive(Serialize)]
pub(crate) struct TableRows {
    pub(crate) columns: Vec<StmtCol>,
    pub(crate) rows: Vec<Vec<serde_json::Value>>,
    pub(crate) total: u64,
    pub(crate) limit: u32,
    pub(crate) offset: u32,
}

#[derive(Serialize)]
pub(crate) struct TableValues {
    pub(crate) values: Vec<Option<String>>,
    pub(crate) truncated: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CellVal {
    pub(crate) col: String,
    pub(crate) val: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RowUpdate {
    #[serde(default)]
    pub(crate) pk: Vec<CellVal>,
    #[serde(default)]
    pub(crate) set: Vec<CellVal>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RowDelete {
    #[serde(default)]
    pub(crate) pk: Vec<CellVal>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RowInsert {
    #[serde(default)]
    pub(crate) values: Vec<CellVal>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TableEdits {
    #[serde(default)]
    pub(crate) updates: Vec<RowUpdate>,
    #[serde(default)]
    pub(crate) deletes: Vec<RowDelete>,
    #[serde(default)]
    pub(crate) inserts: Vec<RowInsert>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EditResult {
    pub(crate) updated: u64,
    pub(crate) deleted: u64,
    pub(crate) inserted: u64,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AlterOp {
    pub(crate) op: String,
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) new_name: Option<String>,
    #[serde(default)]
    pub(crate) ty: Option<String>,
    /// 结构化长度/参数（纯数字逗号列表，如 "100" / "10,2"）；省略或 "" 视为未给
    #[serde(default)]
    pub(crate) params: Option<String>,
    #[serde(default)]
    pub(crate) nullable: Option<bool>,
    /// None（缺省或 null）= 无默认值；Some("") = 空字符串默认值
    #[serde(default, rename = "default")]
    pub(crate) default_value: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct AlterResult {
    pub(crate) sql: String,
    pub(crate) executed: bool,
}

/// 列筛选条件：values 非空；非 null 按显示文本等值（绑定参数），null 只匹配 SQL NULL
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ColFilter {
    #[serde(default)]
    pub(crate) column: String,
    #[serde(default)]
    pub(crate) values: Vec<Option<String>>,
}

/// 结构化排序：与手写 orderExpr 互斥；dir 仅 "asc" | "desc"
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SortSpec {
    #[serde(default)]
    pub(crate) column: String,
    #[serde(default)]
    pub(crate) dir: String,
}

/// split_sql 返回项：start/end 为原文 UTF-16 code unit 半开区间 [start,end)，text === sql.slice(start,end)
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct SplitStmt {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) text: String,
    pub(crate) keyword: String,
}

/// quote_identifier 返回项（仅展示/复制）
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct QuoteResult {
    pub(crate) text: String,
}

/// get_table_ddl 返回项：原生 DDL 文本，只出不进
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct TableDdlResult {
    pub(crate) sql: String,
}

/// encode_sql_insert 的脚本列：只传 name + ValueKind（不传方言 ty）
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InsertColumn {
    #[serde(default)]
    pub(crate) name: String,
    pub(crate) kind: ValueKind,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InsertTarget {
    #[serde(default)]
    pub(crate) db: String,
    #[serde(default)]
    pub(crate) table: String,
}

/// 驱动请求：生成插入脚本文本（纯函数，无连接）
#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InsertScriptReq {
    pub(crate) target: InsertTarget,
    #[serde(default)]
    pub(crate) columns: Vec<InsertColumn>,
    #[serde(default)]
    pub(crate) rows: Vec<Vec<serde_json::Value>>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct InsertScriptResult {
    pub(crate) text: String,
}

/// 新建数据库 spec（契约 v2：name + 可选 charset/collation；空串/缺省=不指定）
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateDatabaseSpec {
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) charset: Option<String>,
    #[serde(default)]
    pub(crate) collation: Option<String>,
}

/// 新建表列 spec：ty 为 ddl.types[].name；params 拼在基名与修饰符之间；default 为字面值语义
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateColumn {
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) ty: String,
    #[serde(default)]
    pub(crate) params: Option<String>,
    #[serde(default)]
    pub(crate) auto_increment: bool,
    #[serde(default)]
    pub(crate) not_null: bool,
    #[serde(default, rename = "default")]
    pub(crate) default_value: Option<String>,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateTableSpec {
    #[serde(default)]
    pub(crate) ns: String,
    #[serde(default)]
    pub(crate) table: String,
    #[serde(default)]
    pub(crate) columns: Vec<CreateColumn>,
    #[serde(default)]
    pub(crate) primary_key: Option<Vec<String>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TableExportOpen {
    pub(crate) session_id: String,
    pub(crate) columns: Vec<StmtCol>,
    pub(crate) total: u64,
    pub(crate) page_size: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TableExportBatch {
    pub(crate) rows: Vec<Vec<serde_json::Value>>,
    pub(crate) offset: u64,
    pub(crate) next_offset: u64,
    pub(crate) done: bool,
}

/// 方言切分后的语句区间：原文字节偏移 [start, end)，已去除首尾空白
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StmtSpan {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StmtMode {
    Auto,
    ReadOnly,
    Tx,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DenyReason {
    ReadOnly,
    TxBlocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StmtVerdict {
    Allow,
    Skip,
    Deny(DenyReason),
}

/// 驱动请求：表数据分页
pub(crate) struct TableRowsReq {
    pub(crate) ns: String,
    pub(crate) table: String,
    pub(crate) where_expr: Option<String>,
    pub(crate) order_expr: Option<String>,
    pub(crate) limit: u32,
    pub(crate) offset: u32,
    pub(crate) col_filters: Vec<ColFilter>,
    pub(crate) sort: Option<SortSpec>,
}

/// 驱动请求：列筛选值
pub(crate) struct TableValuesReq {
    pub(crate) ns: String,
    pub(crate) table: String,
    pub(crate) column: String,
    pub(crate) where_expr: Option<String>,
    pub(crate) limit: u32,
    pub(crate) col_filters: Vec<ColFilter>,
}

/// 驱动请求：整批编辑
pub(crate) struct ApplyEditsReq {
    pub(crate) ns: String,
    pub(crate) table: String,
    pub(crate) edits: TableEdits,
}

/// 驱动请求：列级改表
pub(crate) struct AlterReq {
    pub(crate) ns: String,
    pub(crate) table: String,
    pub(crate) ops: Vec<AlterOp>,
    pub(crate) dry_run: bool,
}

/// 驱动请求：打开全表导出游标
pub(crate) struct ExportReq {
    pub(crate) ns: String,
    pub(crate) table: String,
    pub(crate) where_expr: Option<String>,
    pub(crate) order_expr: Option<String>,
    pub(crate) page_size: u32,
    pub(crate) col_filters: Vec<ColFilter>,
    pub(crate) sort: Option<SortSpec>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wire_shapes_include_value_kind() {
        let stmt = StmtResult {
            kind: "select",
            columns: vec![StmtCol { name: "c".into(), ty: "BIGINT".into(), kind: ValueKind::Num }],
            rows: vec![vec![json!(1)]],
            affected: None,
            truncated: false,
            ms: 3,
        };
        let v = serde_json::to_value(&stmt).unwrap();
        assert_eq!(
            v,
            json!({"kind":"select","columns":[{"name":"c","ty":"BIGINT","kind":"num"}],"rows":[[1]],"affected":null,"truncated":false,"ms":3})
        );

        let meta = TableMeta {
            columns: vec![TableColumnMeta {
                name: "id".into(),
                ty: "int(11)".into(),
                kind: ValueKind::Num,
                nullable: false,
                default_value: None,
                extra: "DEFAULT_GENERATED".into(),
                pk: true,
                auto: true,
                generated: false,
                binary: false,
            }],
            pk: vec!["id".into()],
            editable: true,
            reason: String::new(),
        };
        let v = serde_json::to_value(&meta).unwrap();
        assert_eq!(
            v,
            json!({"columns":[{"name":"id","ty":"int(11)","kind":"num","nullable":false,"default":null,"extra":"DEFAULT_GENERATED","pk":true,"auto":true,"generated":false,"binary":false}],"pk":["id"],"editable":true,"reason":""})
        );

        let rows = TableRows {
            columns: vec![StmtCol { name: "a".into(), ty: "BIGINT".into(), kind: ValueKind::Num }],
            rows: vec![vec![json!("9223372036854775807")]],
            total: 1,
            limit: 50,
            offset: 0,
        };
        assert_eq!(
            serde_json::to_value(&rows).unwrap(),
            json!({"columns":[{"name":"a","ty":"BIGINT","kind":"num"}],"rows":[["9223372036854775807"]],"total":1,"limit":50,"offset":0})
        );

        let values = TableValues { values: vec![Some("a".into()), None], truncated: true };
        assert_eq!(serde_json::to_value(&values).unwrap(), json!({"values":["a",null],"truncated":true}));

        let edit = EditResult { updated: 1, deleted: 2, inserted: 3 };
        assert_eq!(serde_json::to_value(&edit).unwrap(), json!({"updated":1,"deleted":2,"inserted":3}));

        let alt = AlterResult { sql: "x".into(), executed: true };
        assert_eq!(serde_json::to_value(&alt).unwrap(), json!({"sql":"x","executed":true}));

        let open = TableExportOpen {
            session_id: "exp-1".into(),
            columns: vec![StmtCol { name: "a".into(), ty: "INT".into(), kind: ValueKind::Json }],
            total: 5,
            page_size: 1000,
        };
        assert_eq!(
            serde_json::to_value(&open).unwrap(),
            json!({"sessionId":"exp-1","columns":[{"name":"a","ty":"INT","kind":"json"}],"total":5,"pageSize":1000})
        );

        let batch = TableExportBatch { rows: vec![vec![json!(1)]], offset: 0, next_offset: 1, done: false };
        assert_eq!(serde_json::to_value(&batch).unwrap(), json!({"rows":[[1]],"offset":0,"nextOffset":1,"done":false}));

        let col = ColumnInfo { name: "id".into(), ty: "int".into(), pk: true, uq: false };
        assert_eq!(serde_json::to_value(&col).unwrap(), json!({"name":"id","ty":"int","pk":true,"uq":false}));
    }

    #[test]
    fn value_kind_serializes_as_seven_lowercase_values() {
        let vals = [
            (ValueKind::Num, "num"),
            (ValueKind::Date, "date"),
            (ValueKind::Text, "text"),
            (ValueKind::Bool, "bool"),
            (ValueKind::Binary, "binary"),
            (ValueKind::Json, "json"),
            (ValueKind::Other, "other"),
        ];
        for (k, s) in vals {
            assert_eq!(serde_json::to_string(&k).unwrap(), format!("\"{s}\""));
            assert_eq!(serde_json::from_str::<ValueKind>(&format!("\"{s}\"")).unwrap(), k);
        }
    }

    #[test]
    fn datasource_v2_wire_shape() {
        let ds = Datasource {
            id: "ds-1".into(),
            name: "local".into(),
            kind: "mysql".into(),
            options: json!({"host":"h","port":3306,"user":"u","password":"p","defaultDb":""}),
        };
        let v = serde_json::to_value(&ds).unwrap();
        assert_eq!(
            v,
            json!({"id":"ds-1","name":"local","kind":"mysql","options":{"host":"h","port":3306,"user":"u","password":"p","defaultDb":""}})
        );
        assert_eq!(serde_json::from_value::<Datasource>(v).unwrap(), ds);
    }

    #[test]
    fn conn_args_accept_v2_envelope_and_legacy_flat_payload() {
        let flat: ConnArgs = serde_json::from_value(json!({
            "host":"h", "port":3307, "user":"u", "password":"p", "defaultDb":"d"
        }))
        .unwrap();
        assert!(flat.kind.is_none() && flat.options.is_none());
        assert_eq!(flat.host.as_deref(), Some("h"));
        assert_eq!(flat.port, Some(3307));
        assert_eq!(flat.default_db.as_deref(), Some("d"));

        let v2: ConnArgs = serde_json::from_value(json!({
            "kind":"mysql",
            "options":{"host":"h","port":3306,"user":"u","password":"p","defaultDb":"d"},
            "defaultDb":"binding"
        }))
        .unwrap();
        assert_eq!(v2.kind.as_deref(), Some("mysql"));
        assert_eq!(v2.options.as_ref().unwrap()["host"], json!("h"));
        assert_eq!(v2.default_db.as_deref(), Some("binding"));
        assert!(v2.host.is_none() && v2.port.is_none() && v2.user.is_none() && v2.password.is_none());

        let empty: ConnArgs = serde_json::from_value(json!({})).unwrap();
        assert!(empty.kind.is_none() && empty.options.is_none() && empty.default_db.is_none());
    }

    #[test]
    fn alter_op_and_edits_deserialize_camel_case() {
        let op: AlterOp = serde_json::from_str(
            r#"{"op":"modify","name":"a","newName":"b","ty":"int","nullable":false,"default":""}"#,
        )
        .unwrap();
        assert_eq!(op.op, "modify");
        assert_eq!(op.new_name.as_deref(), Some("b"));
        assert_eq!(op.default_value.as_deref(), Some(""));
        let op: AlterOp = serde_json::from_str(r#"{"op":"drop","name":"a"}"#).unwrap();
        assert!(op.new_name.is_none() && op.ty.is_none() && op.nullable.is_none() && op.default_value.is_none());

        let edits: TableEdits = serde_json::from_str(
            r#"{"updates":[{"pk":[{"col":"id","val":"1"}],"set":[{"col":"a","val":null}]}],"deletes":[{"pk":[]}],"inserts":[{"values":[{"col":"a","val":"x"}]}]}"#,
        )
        .unwrap();
        assert_eq!(edits.updates.len(), 1);
        assert_eq!(edits.updates[0].set[0].val, None);
        assert_eq!(edits.updates[0].pk[0].val.as_deref(), Some("1"));
        assert_eq!(edits.deletes.len(), 1);
        assert_eq!(edits.inserts[0].values[0].val.as_deref(), Some("x"));
        let empty: TableEdits = serde_json::from_str(r#"{}"#).unwrap();
        assert!(empty.updates.is_empty() && empty.deletes.is_empty() && empty.inserts.is_empty());
    }

    #[test]
    fn phase1_dtos_deserialize_and_serialize_contract_shapes() {
        let op: AlterOp = serde_json::from_str(
            r#"{"op":"add","name":"c","ty":"INT UNSIGNED","params":"10","nullable":false}"#,
        )
        .unwrap();
        assert_eq!(op.params.as_deref(), Some("10"));
        let op: AlterOp = serde_json::from_str(r#"{"op":"modify","name":"c","nullable":true}"#).unwrap();
        assert!(op.ty.is_none() && op.params.is_none());

        let cf: ColFilter = serde_json::from_str(r#"{"column":"c","values":["a",null,"b"]}"#).unwrap();
        assert_eq!(cf.column, "c");
        assert_eq!(cf.values, vec![Some("a".into()), None, Some("b".into())]);
        let sort: SortSpec = serde_json::from_str(r#"{"column":"c","dir":"desc"}"#).unwrap();
        assert_eq!(sort.dir, "desc");

        let db: CreateDatabaseSpec = serde_json::from_str(r#"{"name":"shop","charset":"utf8mb4","collation":"utf8mb4_bin"}"#).unwrap();
        assert_eq!(db.charset.as_deref(), Some("utf8mb4"));
        assert_eq!(db.collation.as_deref(), Some("utf8mb4_bin"));
        let db: CreateDatabaseSpec = serde_json::from_str(r#"{"name":"shop"}"#).unwrap();
        assert!(db.charset.is_none() && db.collation.is_none());

        let spec: CreateTableSpec = serde_json::from_str(
            r#"{"ns":"shop","table":"users","columns":[
                {"name":"id","ty":"INT UNSIGNED","params":"10","autoIncrement":true,"notNull":true},
                {"name":"s","ty":"VARCHAR","params":"10","notNull":false,"default":""},
                {"name":"n","ty":"INT","default":null}
            ],"primaryKey":["id"]}"#,
        )
        .unwrap();
        assert_eq!(spec.ns, "shop");
        assert_eq!(spec.table, "users");
        assert_eq!(spec.primary_key.as_deref(), Some(&["id".to_string()][..]));
        assert_eq!(spec.columns.len(), 3);
        assert!(spec.columns[0].auto_increment && spec.columns[0].not_null);
        assert!(spec.columns[0].default_value.is_none());
        assert_eq!(spec.columns[1].default_value.as_deref(), Some(""));
        assert!(spec.columns[2].default_value.is_none() && spec.columns[2].params.is_none());
        let empty_spec: CreateTableSpec = serde_json::from_str(r#"{"ns":"d","table":"t"}"#).unwrap();
        assert!(empty_spec.columns.is_empty() && empty_spec.primary_key.is_none());

        let ins: InsertScriptReq = serde_json::from_str(
            r#"{"target":{"db":"d","table":"t"},"columns":[{"name":"a","kind":"num"},{"name":"b","kind":"text"}],"rows":[[1,"x",null]]}"#,
        )
        .unwrap();
        assert_eq!(ins.target.db, "d");
        assert_eq!(ins.columns[0].kind, ValueKind::Num);
        assert_eq!(ins.columns[1].kind, ValueKind::Text);
        assert_eq!(ins.rows[0][2], serde_json::Value::Null);

        let split = SplitStmt { start: 0, end: 8, text: "SELECT 1".into(), keyword: "SELECT".into() };
        assert_eq!(serde_json::to_value(&split).unwrap(), json!({"start":0,"end":8,"text":"SELECT 1","keyword":"SELECT"}));
        let quote = QuoteResult { text: "\x60a\x60".into() };
        assert_eq!(serde_json::to_value(&quote).unwrap(), json!({"text":"\x60a\x60"}));
        let ddl = TableDdlResult { sql: "CREATE TABLE t (id INT)".into() };
        assert_eq!(serde_json::to_value(&ddl).unwrap(), json!({"sql":"CREATE TABLE t (id INT)"}));
        let ins_out = InsertScriptResult { text: "x".into() };
        assert_eq!(serde_json::to_value(&ins_out).unwrap(), json!({"text":"x"}));
        // AlterOp params 字段序列化名保持 camelCase 的 params（同名单词），不出现 params_value 之类
        let add = AlterResult { sql: "x".into(), executed: false };
        assert_eq!(serde_json::to_value(&add).unwrap(), json!({"sql":"x","executed":false}));
    }
}
