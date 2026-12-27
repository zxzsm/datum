use crate::dto::{
    ApplyEditsReq, ConnSpec, EditResult, TableMeta, TableRows, TableRowsReq, TableValues,
    TableValuesReq,
};
use crate::error::AppError;
use crate::service::query::ROW_CAP;
use crate::service::{db_binding, with_session};

const VALUES_MAX: u32 = 200;

pub(crate) async fn table_meta(
    spec: &ConnSpec,
    db: &str,
    table: &str,
) -> Result<TableMeta, AppError> {
    with_session(spec, db_binding(db), |s| async move { s.table_meta(db, table).await }).await
}

pub(crate) async fn table_rows(
    spec: &ConnSpec,
    db: &str,
    table: &str,
    where_expr: Option<String>,
    order_expr: Option<String>,
    limit: u32,
    offset: u32,
) -> Result<TableRows, AppError> {
    let req = TableRowsReq {
        ns: db.to_string(),
        table: table.to_string(),
        where_expr,
        order_expr,
        limit: limit.clamp(1, ROW_CAP as u32),
        offset,
    };
    with_session(spec, db_binding(db), |s| async move { s.table_rows(&req).await }).await
}

pub(crate) async fn table_values(
    spec: &ConnSpec,
    db: &str,
    table: &str,
    column: &str,
    where_expr: Option<String>,
    limit: u32,
) -> Result<TableValues, AppError> {
    let req = TableValuesReq {
        ns: db.to_string(),
        table: table.to_string(),
        column: column.to_string(),
        where_expr,
        limit: limit.clamp(1, VALUES_MAX),
    };
    with_session(spec, db_binding(db), |s| async move { s.table_values(&req).await }).await
}

pub(crate) async fn table_apply_edits(
    spec: &ConnSpec,
    db: &str,
    table: &str,
    edits: crate::dto::TableEdits,
) -> Result<EditResult, AppError> {
    let req = ApplyEditsReq {
        ns: db.to_string(),
        table: table.to_string(),
        edits,
    };
    with_session(spec, db_binding(db), |s| async move { s.apply_edits(&req).await }).await
}
