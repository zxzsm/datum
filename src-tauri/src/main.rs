#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod alter;
mod db;
mod export;
mod query;
mod table;
mod tx;

use std::collections::HashMap;
use std::sync::Mutex;

fn main() {
    tauri::Builder::default()
        .manage(query::QueryState(Mutex::new(query::QueryCtl::default())))
        .manage(tx::TxState(Mutex::new(HashMap::new())))
        .manage(export::ExportState(Mutex::new(HashMap::new())))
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
            db::load_datasources,
            db::save_datasources,
            db::test_connection,
            db::list_databases,
            db::list_tables,
            db::list_columns,
            query::run_query,
            query::run_readonly_query,
            tx::tx_open,
            tx::tx_query,
            tx::tx_commit,
            tx::tx_rollback,
            tx::tx_reset_all,
            query::cancel_query,
            table::table_meta,
            table::table_rows,
            table::table_values,
            table::table_apply_edits,
            alter::alter_table,
            export::table_export_open,
            export::table_export_fetch,
            export::table_export_close
        ])
        .run(tauri::generate_context!())
        .expect("error while running Datum Design System");
}
