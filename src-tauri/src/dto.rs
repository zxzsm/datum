use serde::{Deserialize, Serialize};

/// 持久化的数据源条目（Phase 0a 与既有 datasources.json 形状完全一致）
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Datasource {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) user: String,
    #[serde(default)]
    pub(crate) password: String,
    #[serde(default)]
    pub(crate) default_db: String,
}

/// 连接规格：驱动注册键 + 该驱动的 options（当前阶段由旧平铺参数在共享层构造）
#[derive(Clone)]
pub(crate) struct ConnSpec {
    pub(crate) kind: String,
    pub(crate) options: serde_json::Value,
}

#[derive(Serialize)]
pub(crate) struct ColumnInfo {
    pub(crate) name: String,
    pub(crate) ty: String,
    pub(crate) pk: bool,
    pub(crate) uq: bool,
}

#[derive(Serialize)]
pub(crate) struct StmtCol {
    pub(crate) name: String,
    pub(crate) ty: String,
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
}

/// 驱动请求：列筛选值
pub(crate) struct TableValuesReq {
    pub(crate) ns: String,
    pub(crate) table: String,
    pub(crate) column: String,
    pub(crate) where_expr: Option<String>,
    pub(crate) limit: u32,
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wire_shapes_stay_unchanged() {
        let stmt = StmtResult {
            kind: "select",
            columns: vec![StmtCol { name: "c".into(), ty: "BIGINT".into() }],
            rows: vec![vec![json!(1)]],
            affected: None,
            truncated: false,
            ms: 3,
        };
        let v = serde_json::to_value(&stmt).unwrap();
        assert_eq!(
            v,
            json!({"kind":"select","columns":[{"name":"c","ty":"BIGINT"}],"rows":[[1]],"affected":null,"truncated":false,"ms":3})
        );

        let meta = TableMeta {
            columns: vec![TableColumnMeta {
                name: "id".into(),
                ty: "int(11)".into(),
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
            json!({"columns":[{"name":"id","ty":"int(11)","nullable":false,"default":null,"extra":"DEFAULT_GENERATED","pk":true,"auto":true,"generated":false,"binary":false}],"pk":["id"],"editable":true,"reason":""})
        );

        let rows = TableRows {
            columns: vec![StmtCol { name: "a".into(), ty: "BIGINT".into() }],
            rows: vec![vec![json!("9223372036854775807")]],
            total: 1,
            limit: 50,
            offset: 0,
        };
        assert_eq!(
            serde_json::to_value(&rows).unwrap(),
            json!({"columns":[{"name":"a","ty":"BIGINT"}],"rows":[["9223372036854775807"]],"total":1,"limit":50,"offset":0})
        );

        let values = TableValues { values: vec![Some("a".into()), None], truncated: true };
        assert_eq!(serde_json::to_value(&values).unwrap(), json!({"values":["a",null],"truncated":true}));

        let edit = EditResult { updated: 1, deleted: 2, inserted: 3 };
        assert_eq!(serde_json::to_value(&edit).unwrap(), json!({"updated":1,"deleted":2,"inserted":3}));

        let alt = AlterResult { sql: "x".into(), executed: true };
        assert_eq!(serde_json::to_value(&alt).unwrap(), json!({"sql":"x","executed":true}));

        let open = TableExportOpen {
            session_id: "exp-1".into(),
            columns: vec![StmtCol { name: "a".into(), ty: "INT".into() }],
            total: 5,
            page_size: 1000,
        };
        assert_eq!(
            serde_json::to_value(&open).unwrap(),
            json!({"sessionId":"exp-1","columns":[{"name":"a","ty":"INT"}],"total":5,"pageSize":1000})
        );

        let batch = TableExportBatch { rows: vec![vec![json!(1)]], offset: 0, next_offset: 1, done: false };
        assert_eq!(serde_json::to_value(&batch).unwrap(), json!({"rows":[[1]],"offset":0,"nextOffset":1,"done":false}));

        let col = ColumnInfo { name: "id".into(), ty: "int".into(), pk: true, uq: false };
        assert_eq!(serde_json::to_value(&col).unwrap(), json!({"name":"id","ty":"int","pk":true,"uq":false}));
    }

    #[test]
    fn datasource_keeps_legacy_flat_fields() {
        let ds: Datasource = serde_json::from_str(
            r#"{"id":"ds-1","name":"local","host":"h","port":3306,"user":"u"}"#,
        )
        .unwrap();
        assert_eq!(ds.password, "");
        assert_eq!(ds.default_db, "");
        let v = serde_json::to_value(&ds).unwrap();
        assert_eq!(
            v,
            json!({"id":"ds-1","name":"local","host":"h","port":3306,"user":"u","password":"","default_db":""})
        );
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
}
