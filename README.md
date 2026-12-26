# Datum 工作台

基于 **Tauri 2** 的 MySQL 桌面客户端：Rust（sqlx 0.8）直接连接数据库，原生 HTML/CSS/JS 前端，Monaco 编辑器本地打包（离线可用）。支持真实的 SQL 执行、事务、表数据编辑、表结构修改、全表导出与会话恢复。

> 开发与验证环境：Windows + WebView2、MySQL 5.7.39。当前仅支持 MySQL。

## 功能

- **数据源与对象树**：多数据源管理（新建/编辑/复制/删除/测试连接）；对象树按 数据源 → 库 → 表 → 列 懒加载，支持右键刷新、递归刷新与进度显示，隐藏 MySQL 系统库。
- **SQL 控制台**：Monaco 高亮与补全、格式化、行注释；执行选中 SQL 或光标所在语句，多条语句切分并分页签展示多个结果集；`EXPLAIN`、停止执行（`KILL QUERY`）、查询历史（20 条）、保存 `.sql`。
- **事务**：每个控制台独立选择自动提交 / 手动 / 只读。手动事务使用独占连接，支持提交与回滚，禁用 DDL 与会隐式提交的语句；只读模式仅放行查询并强制回滚。页面刷新或重启时后端会回滚遗留手动事务、释放行锁。
- **表数据**：分页（50/100/200/500 行）、手填 `WHERE` / `ORDER BY`、列头排序、按列值筛选；行内编辑、加行、删行、设为 NULL，提交/回滚整批修改。视图、无主键表、二进制主键表只读；二进制列按 `0x…` / `0b…` / WKT 只读展示，生成列不可编辑。
- **新建与改表**：表单化 `CREATE DATABASE` / `CREATE TABLE`；表数据工具条「改表」支持列级操作（新增、删除、修改列名/类型/可空/默认值），实时 SQL 预览、确认后执行，保留注释、字符集/排序规则、`ON UPDATE`、`AUTO_INCREMENT`、生成列等原属性。
- **导出**：控制台结果 CSV / JSON；表数据单页导出（含未提交修改）与全表导出（CSV / JSON / SQL INSERT）。全表导出使用只读事务快照、分批读取，支持当前筛选与排序；无主键表与视图需显式 `ORDER BY`。
- **会话恢复**：本地保存并恢复打开的页签、SQL 草稿、当前库、表数据查询条件、主题与密度；不保存密码、行数据、未提交修改和事务会话。
- **界面**：四主题、三档密度、命令面板、通知面板。

## 快速开始

环境要求：Node.js + npm、Rust 1.77.2+（Windows 需 MSVC 与 WebView2 运行时）、MySQL。

```bash
npm install

npm run dev        # 开发模式（tauri dev）
npm run dev:cdp    # 开发模式 + WebView2 CDP 调试端口（默认 9222，可用 DATUM_CDP_PORT 覆盖）

npm run build      # 发布构建（bundle.active=false，产物为未打包 exe）
# 或只编译：cargo build --release --manifest-path src-tauri/Cargo.toml
```

- 发布产物：`src-tauri/target/release/datum-design-system.exe`。前端资源编译时嵌入 exe，修改 `ui/` 后需重新构建；开发模式直接读取 `ui/` 源文件。
- 前端无框架、无构建链；可直接用浏览器打开 `ui/index.html` 预览界面（静态演示数据，不连数据库）。
- 语法检查：`node --check ui/workbench.js`、`cargo check --manifest-path src-tauri/Cargo.toml`。

## 数据源配置

应用内通过数据源对话框维护连接；配置保存在项目根的 `datasources.json`（后端从 exe 位置向上三层定位，异常时回退 exe 同目录）。该文件含**明文密码**，已在 `.gitignore` 中忽略，请勿提交或外传。

```json
[
  {
    "id": "ds-local",
    "name": "本地 MySQL",
    "host": "127.0.0.1",
    "port": 3306,
    "user": "root",
    "password": "your-password",
    "default_db": ""
  }
]
```

- `id` 为唯一字符串；`default_db` 可留空。
- 应用只按配置连接 host/port，不创建或管理 SSH/chisel 等隧道；远端数据库请先确保本地端口可达。

## 快捷键

| 快捷键 | 作用 |
|---|---|
| `Ctrl/⌘+Enter` | 执行选中 SQL，无选区时执行光标所在语句 |
| `Ctrl/⌘+K` | 命令面板 |
| `Ctrl/⌘+/` | 切换行注释 |
| `Alt+1` / `Alt+2` | 显示/隐藏对象树、通知面板 |
| `Enter` / `F2` | 表数据网格进入编辑；`Enter` 确认、`Escape` 取消 |
| `Escape` | 关闭浮层/弹窗 |

## 已知限制

- **仅 MySQL**：不支持其它数据库；本项目在 MySQL 5.7.39 上验证。
- **行数上限**：控制台每条语句最多返回 500 行（超出截断）；表数据单页最多 500 行；列筛选值最多 200 个。
- **全表导出**：后端按 `LIMIT/OFFSET` 分批（前端每批 1000 行），前端在内存中聚合整表文本后一次下载，无中途取消；建议用于常规规模表，百万行级大表谨慎使用。视图与无主键表必须显式 `ORDER BY`，后端不校验其唯一性；依赖 InnoDB 事务快照。导出为空表时 CSV 仅表头、JSON 为 `[]`、SQL 为空文件。
- **TIMESTAMP 口径**：导出按 MySQL 会话时区墙钟文本；若将 SQL 导入不同时区会话，请先 `SET time_zone` 对齐。
- **改表范围**：仅支持列级 ADD / DROP / MODIFY，不支持索引、外键、主键、唯一约束、分区等；类型受白名单限制；生成列仅可改名；自增列不可改可空/默认值。SQL 预览只做静态校验，权限、索引限制等由 MySQL 在执行时判定。
- **表数据编辑**：仅带非二进制主键的基表可编辑；未提交修改只保存在前端内存，不随会话恢复；有未提交修改时阻止刷新/翻页/排序/筛选/导出/改表。
- **会话恢复**：最多保存包含激活页签的 24 个页签；不保存密码、行数据、未提交修改、查询结果与手动事务；表结构变化后旧查询条件可能失效。
- **控制台结果显示**：查询结果的 BIGINT 以 JSON 数字返回，超过 `2^53-1` 可能丢精度；VARBINARY 等二进制以有损文本显示。需要精确值/二进制时请使用表数据页签或全表导出。
- **平台**：仅在 Windows + WebView2 验证，其它平台未测试。

## 目录结构

```text
src-tauri/
  src/main.rs          Rust 后端：全部 Tauri 命令（查询/事务/元数据/编辑/改表/导出/配置）
  Cargo.toml           Tauri 2、sqlx（mysql/chrono/rust_decimal/json）、serde
  tauri.conf.json      frontendDist=../ui，bundle 关闭
ui/
  index.html           工作台页面与弹窗
  workbench.css        四主题 × 三密度样式
  workbench.js         前端主逻辑
  app.js               Toast、命令总线、命令面板
  lib/vendor/monaco/   本地 Monaco 编辑器
scripts/dev.mjs        dev:cdp 启动器
datasources.json       本机数据源配置（已忽略，不入库）
```

后端命令集中在 `src-tauri/src/main.rs`，前端逻辑集中在 `ui/workbench.js`。
