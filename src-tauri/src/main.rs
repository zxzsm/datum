#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod config;
mod driver;
mod dto;
mod error;
mod registry;
mod service;

fn main() {
    tauri::Builder::default()
        .manage(service::query::QueryState::new())
        .manage(service::tx::TxState::new())
        .manage(service::export::ExportState::new())
        .setup(|app| {
            /* 右键菜单修复：WebView2 默认英文菜单盖住自绘菜单（tauri 不透传 wry 的
            with_default_context_menus），经官方平台钩子 with_webview 直接关掉。 */
            #[cfg(windows)]
            {
                use tauri::Manager;
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.with_webview(|webview| unsafe {
                        let controller = webview.controller();
                        if let Ok(cw) = controller.CoreWebView2() {
                            if let Ok(settings) = cw.Settings() {
                                let _ = settings.SetAreDefaultContextMenusEnabled(false);
                            }
                        }
                    });
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::datasource::list_drivers,
            commands::datasource::load_datasources,
            commands::datasource::save_datasources,
            commands::datasource::test_connection,
            commands::datasource::list_databases,
            commands::datasource::list_tables,
            commands::datasource::list_columns,
            commands::datasource::split_sql,
            commands::datasource::quote_identifier,
            commands::query::run_query,
            commands::query::run_readonly_query,
            commands::query::explain_query,
            commands::tx::tx_open,
            commands::tx::tx_query,
            commands::tx::tx_commit,
            commands::tx::tx_rollback,
            commands::tx::tx_reset_all,
            commands::query::cancel_query,
            commands::table::table_meta,
            commands::table::table_rows,
            commands::table::table_values,
            commands::table::table_apply_edits,
            commands::table::get_table_ddl,
            commands::alter::alter_table,
            commands::alter::create_database,
            commands::alter::create_table,
            commands::export::table_export_open,
            commands::export::table_export_fetch,
            commands::export::table_export_close,
            commands::export::encode_sql_insert
        ])
        .run(tauri::generate_context!())
        .expect("error while running Datum Design System");
}
