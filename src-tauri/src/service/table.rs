use crate::dto::{
    ApplyEditsReq, ColFilter, ConnSpec, EditResult, SortSpec, TableMeta, TableRows, TableRowsReq,
    TableValues, TableValuesReq,
};
use crate::error::AppError;
use crate::registry;
use crate::service::query::ROW_CAP;
use crate::service::{
    db_binding, require_capability, validate_col_filters, validate_sort_order, with_session,
};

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
    col_filters: Vec<ColFilter>,
    sort: Option<SortSpec>,
) -> Result<TableRows, AppError> {
    validate_sort_order(sort.as_ref(), order_expr.as_deref())?;
    validate_col_filters(&col_filters)?;
    let req = TableRowsReq {
        ns: db.to_string(),
        table: table.to_string(),
        where_expr,
        order_expr,
        limit: limit.clamp(1, ROW_CAP as u32),
        offset,
        col_filters,
        sort,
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
    col_filters: Vec<ColFilter>,
) -> Result<TableValues, AppError> {
    let driver = registry::driver(&spec.kind)?;
    require_capability(
        &driver,
        "列值筛选",
        driver.descriptor().capabilities.table.values_filter,
    )?;
    validate_col_filters(&col_filters)?;
    let req = TableValuesReq {
        ns: db.to_string(),
        table: table.to_string(),
        column: column.to_string(),
        where_expr,
        limit: limit.clamp(1, VALUES_MAX),
        col_filters,
    };
    with_session(spec, db_binding(db), |s| async move { s.table_values(&req).await }).await
}

pub(crate) async fn table_apply_edits(
    spec: &ConnSpec,
    db: &str,
    table: &str,
    edits: crate::dto::TableEdits,
) -> Result<EditResult, AppError> {
    let driver = registry::driver(&spec.kind)?;
    require_capability(
        &driver,
        "表数据编辑",
        driver.descriptor().capabilities.table.edit,
    )?;
    let req = ApplyEditsReq {
        ns: db.to_string(),
        table: table.to_string(),
        edits,
    };
    with_session(spec, db_binding(db), |s| async move { s.apply_edits(&req).await }).await
}
