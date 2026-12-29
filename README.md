# Datum 工作台

基于 **Tauri 2** 的多数据库桌面客户端（当前支持 **MySQL 与 PostgreSQL**）：Rust（sqlx 0.8）直接连接数据库，原生 HTML/CSS/JS 前端，Monaco 编辑器本地打包（离线可用）。支持真实的 SQL 执行、事务、表数据编辑、表结构修改、全表导出与会话恢复。

> 开发与验证环境：Windows + WebView2、MySQL 5.7.39、PostgreSQL 16（外部 16.15 与便携 16.8）。当前支持 MySQL 与 PostgreSQL；SQLite、SQL Server 等其它数据库尚未支持。

## 功能

- **数据源与对象树**：多数据源管理（新建/编辑/复制/删除/测试连接，字段、类型与默认值完全由 `list_drivers` 描述符驱动）；对象树按 数据源 → 命名空间 → 表 → 列 懒加载，支持右键刷新、递归刷新与进度显示。MySQL 显示服务器上的用户数据库（隐藏 `information_schema/mysql/performance_schema/sys`）；PostgreSQL 一个数据源绑定一个 database，树中显示该库内非系统 schema（过滤 `pg_*` / `information_schema`）。
- **SQL 控制台**：Monaco 高亮与补全（词表与标识符引用符来自驱动描述符）、格式化、行注释；执行选中 SQL 或光标所在语句，多条语句经驱动词法切分并分页签展示多个结果集；表名/表别名（`a.`）可补全列名并支持 `a.*` 展开为列清单；`EXPLAIN`、停止执行（MySQL `KILL QUERY` / PostgreSQL `pg_cancel_backend`）、查询历史（20 条）、保存 `.sql`。
- **事务**：每个控制台独立选择自动提交 / 手动 / 只读。手动事务使用独占连接，支持提交与回滚，禁用 DDL 与会隐式提交的语句；只读模式仅放行查询并强制回滚。页面刷新或重启时后端会回滚遗留手动事务、释放行锁。
- **表数据**：分页（50/100/200/500 行）、手填 `WHERE` / `ORDER BY`、列头排序、结构化列筛选（`colFilters`）与排序（`sort`）；行内编辑、加行、删行、设为 NULL，提交/回滚整批修改。视图、无主键表、二进制主键表只读；二进制列只读展示（MySQL `0x…` / `0b…` / WKT；PostgreSQL `bytea` 为 `\x…` 十六进制），生成列不可编辑。
- **新建与改表**：表单化新建命名空间 / 表（`ddl.types` 与 `ddl.databaseFields` 来自驱动描述符；MySQL 为 `CREATE DATABASE`，PostgreSQL 为 `CREATE SCHEMA`）；表数据工具条「改表」支持列级操作（新增、删除、修改列名/类型/可空/默认值），预览由后端 dry-run 校验生成、确认后执行；MySQL 保留注释、字符集/排序规则、`ON UPDATE`、`AUTO_INCREMENT`、生成列等原属性，PostgreSQL 多语句 ALTER 由驱动内部单事务执行。
- **导出**：控制台结果 CSV / JSON；表数据单页导出（含未提交修改）与全表导出（CSV / JSON / SQL INSERT）。全表导出使用只读事务快照（MySQL InnoDB / PostgreSQL `REPEATABLE READ READ ONLY`）、分批读取，支持当前结构化筛选与排序；无主键表与视图需显式 `ORDER BY`。
- **会话恢复**：本地保存并恢复打开的页签、SQL 草稿、当前库、表数据查询条件、主题与密度；不保存密码、行数据、未提交修改和事务会话。
- **界面**：四主题、三档密度、命令面板、通知面板。

## 快速开始

环境要求：Node.js + npm、Rust 1.77.2+（Windows 需 MSVC 与 WebView2 运行时）、MySQL 5.7+ 和/或 PostgreSQL 16。

```bash
npm install

npm run dev        # 开发模式（tauri dev）
npm run dev:cdp    # 开发模式 + WebView2 CDP 调试端口（默认 9222，可用 DATUM_CDP_PORT 覆盖）

npm run build      # 发布构建（bundle.active=false，产物为未打包 exe）
# 或只编译：cargo build --release --manifest-path src-tauri/Cargo.toml
```

- 发布产物：`src-tauri/target/release/datum-design-system.exe`。前端资源编译时嵌入 exe，修改 `ui/` 后需重新构建；开发模式直接读取 `ui/` 源文件。
- 前端无框架、无构建链；可直接用浏览器打开 `ui/index.html` 预览界面（静态演示数据，不连数据库）。
- 语法检查：`node --check ui/workbench.js`、`node --check ui/app.js`，并逐个检查 `ui/workbench/*.js`（PowerShell：`Get-ChildItem ui/workbench -Filter *.js | ForEach-Object { node --check $_.FullName }`）；后端：`cargo check --manifest-path src-tauri/Cargo.toml`。

## 数据源配置

应用内通过数据源对话框维护连接；配置保存在项目根的 `datasources.json`（后端从 exe 位置向上三层定位，异常时回退 exe 同目录）。该文件含**明文密码**，已在 `.gitignore` 中忽略，请勿提交或外传。

```json
[
  {
    "id": "ds-local",
    "name": "本地 MySQL",
    "kind": "mysql",
    "options": {
      "host": "127.0.0.1",
      "port": 3306,
      "user": "root",
      "password": "your-password",
      "defaultDb": ""
    }
  },
  {
    "id": "ds-pg",
    "name": "本地 PostgreSQL",
    "kind": "postgres",
    "options": {
      "host": "127.0.0.1",
      "port": 5432,
      "user": "postgres",
      "password": "your-password",
      "database": "postgres",
      "sslMode": "prefer"
    }
  }
]
```

- 配置 v2 条目形状为 `{id,name,kind,options}`；`options` 的键与 `list_drivers` 返回的 `connectionFields[].key` 一致。MySQL：`host/port/user/password/defaultDb`（端口缺省 3306，`defaultDb` 可留空）；PostgreSQL：`host/port/user/password/database/sslMode`（host 缺省 `localhost`、端口缺省 5432、password 缺省空串、database 必填、`sslMode` 取 `disable/prefer/require/verify-ca/verify-full` 默认 `prefer`）。
- **PostgreSQL 命名空间**：一个数据源绑定一个 `database`（来自 `options.database`），不支持跨 database 浏览/查询；表/改表/导出等命令的 `db` 参数表示该 database 内的 schema，树中列出该库非系统 schema。需要访问其它 database 时请另建数据源。
- **旧 v1 平铺格式兼容**：读取时若条目没有 `kind`/`options`，自动迁移为 `mysql` 条目（`port` 缺省 3306，`password`/`defaultDb` 缺省空串）；PostgreSQL 条目必须带 `kind: "postgres"` 与 `options`。读取本身不写盘，只有用户保存时才写回 v2；保存时逐条严格校验 `kind` 已注册且 `normalize_options` 通过。
- **升级单向**：旧版构建无法读取 v2 格式，升级前请备份 `datasources.json`；如需回滚到旧构建，请同时恢复备份。
- **未知 `kind` 条目**（如更新版本写入的其它数据库类型）读取时原样保留、不尝试连接；保存时严格校验，未知 `kind` 或非法 `options` 会报错且不写盘，需先删除未知条目。
- `id` 为唯一字符串。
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

- **支持的数据库**：MySQL 5.7（本项目在 5.7.39 上验证）与 PostgreSQL 16（16.15 / 16.8 验证）；其它数据库（SQLite、SQL Server 等）未支持。各驱动能力以 `list_drivers` 描述符为准：前端按能力隐藏/禁用入口，后端对未声明能力返回统一 `Unsupported`，不会产生副作用。
- **Phase 2 验证范围**：PostgreSQL 完整写路径（新建数据源、建/删 `datum_it_*` schema、建表、插入/编辑、事务回滚、取消、ALTER、全表导出、筛选排序）在隔离便携 PostgreSQL 16.8（`localhost:55432`，独立 schema 测试后已清理）实测通过；外部 PostgreSQL 16.15（`localhost:9095`）完成只读冒烟（连接/测试连接、`list_drivers` 描述符、schema 列表、SELECT/类型解码、只读模式、EXPLAIN/ANALYZE 拒绝、引用/切分与 SQL INSERT 编码等）。外部 9095 的写入型操作被测试工具自动审查拒绝、未执行，本轮未验证外部实例的写入路径。
- **行数上限**：控制台每条语句最多返回 500 行（超出截断）；表数据单页最多 500 行；列筛选值最多 200 个。
- **全表导出**：后端按 `LIMIT/OFFSET` 分批（前端每批 1000 行），前端在内存中聚合整表文本后一次下载，无中途取消；建议用于常规规模表，百万行级大表谨慎使用。视图与无主键表必须显式 `ORDER BY`，后端不校验其唯一性；依赖数据库只读事务快照（MySQL InnoDB / PostgreSQL `REPEATABLE READ READ ONLY`）。导出为空表时 CSV 仅表头、JSON 为 `[]`、SQL 为空文件。
- **SQL INSERT 导出转义**：由后端 `encode_sql_insert` 按列的 `ValueKind` 生成完整脚本（不依赖活动连接）。MySQL：字符串字面量固定按默认反斜杠规则转义（`\\`、`\0`、`\n`、`\r`、`\Z`、单引号双写），导入启用 `NO_BACKSLASH_ESCAPES` 的会话前请关闭该 sql_mode 或改用 CSV / JSON；PostgreSQL：按 `standard_conforming_strings=on`（默认）约定，单引号双写、反斜杠原样保留，含 NUL 的文本拒绝生成，导入前请保持 `standard_conforming_strings=on`。
- **TIMESTAMP 口径**：MySQL 导出按会话时区墙钟文本，导入不同时区会话前先 `SET time_zone` 对齐；PostgreSQL `timestamptz` 按下述恢复后的会话时区输出。
- **PostgreSQL 时区口径**：sqlx-postgres 启动参数会设置 `TimeZone=UTC`；驱动在每条新物理连接的 `after_connect` 中执行 `set_config('TimeZone', current_setting('log_timezone'), false)` 恢复会话时区，`timestamptz` 文本按恢复后的会话时区输出（测试环境 `Asia/Shanghai`，`+08`）。已知上限：若服务器 `timezone` 与 `log_timezone` 配置为不同值，需要改用 `pg_file_settings`（仅超级用户可读）探测；代码中已以 shortcut 注释标明。
- **PostgreSQL 首版能力**：`table.showCreate=false` —— 不提供查看/复制建表 DDL 的入口（表页 DDL 按钮与资源管理器 DDL 入口隐藏，直接调用 `get_table_ddl` 返回 Unsupported）；ALTER 为列级子集（新增/删除/改名/改类型/改可空/改默认，能力位由 descriptor 声明；索引/外键/约束/分区等不在表单范围）；DDL 类型受 `ddl.types` 白名单（18 项）限制；新建“数据库”映射为 `CREATE SCHEMA`，无字符集/排序规则字段。列筛选/表头排序、只读、手动事务、取消、全表导出与 SQL INSERT 导出均可用；int8/numeric 等按驱动约定返回字符串或数字，详情见 `columns[].kind`。
- **改表范围**：仅支持列级 ADD / DROP / MODIFY，不支持索引、外键、主键、唯一约束、分区等；类型受白名单限制；生成列仅可改名；自增列不可改可空/默认值。MySQL SQL 预览只做静态校验，权限、索引限制等由 MySQL 在执行时判定；PostgreSQL 多语句 ALTER 由驱动内部单事务执行，失败回滚并保留数据库原文。
- **表数据编辑**：仅带非二进制主键的基表可编辑；未提交修改只保存在前端内存，不随会话恢复；有未提交修改时阻止刷新/翻页/排序/筛选/导出/改表。
- **会话恢复**：最多保存包含激活页签的 24 个页签；不保存密码、行数据、未提交修改、查询结果与手动事务；表结构变化后旧查询条件可能失效。
- **控制台结果显示**：查询结果的 BIGINT / BIGINT UNSIGNED 以精确十进制字符串返回（与表页/导出相同，不再受 JS `2^53-1` 精度限制），NULL 保持 `null`；VARBINARY 等二进制仍以有损文本显示。需要精确二进制值时请使用表数据页签或全表导出。
- **平台**：仅在 Windows + WebView2 验证，其它平台未测试。

## 目录结构

```text
src-tauri/
  src/main.rs          Tauri 应用入口：注册进程状态与全部命令，关闭 WebView2 默认右键菜单
  src/error.rs         统一错误类型 AppError（线上仍序列化为字符串）与文案包装
  src/dto.rs           跨层与线协议 DTO（ConnArgs 连接信封、驱动描述符、ValueKind、数据源 v2、结果集、表元数据、编辑、改表、导出、驱动请求）
  src/config.rs        datasources.json 路径定位、v1→v2 宽容读取迁移与保存前严格校验
  src/registry.rs      驱动注册表：按注册键返回驱动句柄与描述符（list_drivers：mysql / postgres）
  src/commands/        薄命令层：只收参、构造连接规格并转交 service（Tauri 命令属性只在这里）
    datasource.rs      load_datasources / save_datasources / list_drivers / test_connection / list_databases / list_tables / list_columns / split_sql / quote_identifier
    query.rs           run_query / run_readonly_query / explain_query / cancel_query
    tx.rs              tx_open / tx_query / tx_commit / tx_rollback / tx_reset_all
    table.rs           table_meta / table_rows / table_values / table_apply_edits / get_table_ddl
    alter.rs           alter_table / create_database / create_table
    export.rs          table_export_open / table_export_fetch / table_export_close / encode_sql_insert
  src/service/         与数据库方言无关的编排、会话关闭保障与产品策略
    mod.rs             ConnArgs 归一化（旧平铺兼容、binding 仅作单次覆盖）、能力预检（Unsupported）、colFilters/sort 预检、split_sql/quote_identifier 纯函数编排、打开会话与关闭保障；测试连接、get_table_ddl 与库/表/列元数据编排
    query.rs           QueryState（取消标志 + 活动 CancelHandle）、逐句执行循环、自动/只读/explain 查询流程与失败文案包装
    tx.rs              手动事务注册表、连接存活校验、提交/回滚/整体清理
    table.rs           表数据分页（colFilters/sort）/筛选值（colFilters）/批量编辑的入参钳制、能力预检与编排
    alter.rs           列级改表（能力预检）与 create_database/create_table 编排
    export.rs          导出会话注册表（colFilters/sort、绑定参数随游标保存）、600s 空闲回收、分批读取、关闭保障与 encode_sql_insert 编排
  src/driver/
    mod.rs             驱动/会话/取消/导出 trait（RPITIT，含 descriptor/normalize_options、split_script/keyword/quote_identifier/encode_sql_insert 与 table_ddl/explain/create_*）及 MySQL/PostgreSQL 枚举句柄转发
    mysql/             MySQL 驱动：连接与会话（mod/conn）、词法切分与守卫（lexer）、
                       类型解码与 BIGINT 字符串化（codec）、元数据（meta）、SQL 校验/生成纯函数（sql）、
                       查询执行（query）、表数据读写与编辑（table）、改表与新建库/表（alter）、全表导出与 SQL INSERT 生成（export）
    postgres/          PostgreSQL 16 驱动：连接/选项/会话时区恢复（mod/conn）、词法切分与守卫（lexer）、
                       类型解码（codec）、元数据（meta）、SQL 校验/生成（sql）、查询执行（query）、
                       表数据读写与编辑（table）、改表与新建 Schema/表（alter）、全表导出与 SQL INSERT 生成（export）
  Cargo.toml           Tauri 2、sqlx（mysql/postgres/chrono/rust_decimal/json）、serde
  tauri.conf.json      frontendDist=../ui，bundle 关闭
ui/
  index.html           工作台页面与弹窗；按固定顺序加载经典脚本
  workbench.css        四主题 × 三密度样式
  workbench.js         前端入口：初始化 IIFE、数据源对话框、Monaco 引导
  workbench/           前端业务模块（经典脚本，按下列顺序加载，无构建链）
    core.js            常量、静态演示数据、全局状态与 DOM 引用
    driver.js          驱动描述符缓存、能力门控、连接信封与全部 api.* 命令薄封装（真实描述符/词表来自 list_drivers，预览仅夹具）
    tree.js            对象树渲染、懒加载、真实数据源与刷新
    tabs.js            控制台标签页（新建/切换/关闭/脏标记）
    table.js           表数据页签：分页网格、单元格编辑、加行/删行/NULL、提交回滚
    export.js          结果集与表数据导出（CSV / JSON / SQL INSERT，含全表导出）
    editor.js          SQL 保存与历史、Monaco 编辑器/主题/补全（词表来自 descriptor）、真实执行经后端 split_sql 切分、本地格式化与预览切分
    table-controls.js  表数据排序、WHERE / 列筛选与工具条操作
    results.js         结果集页签与网格、输出/执行计划、语义带、事务提交/回滚
    query.js           前端模拟执行与真实 Tauri 查询执行（含 EXPLAIN、停止）
    ui.js              通知、布局面板、主题与密度、命令分发、浮层菜单、快捷键、命令面板
    session.js         工作台会话恢复（localStorage）与遗留手动事务清理
    ddl.js             新建数据库 / 新建表 DDL 表单（字段/类型来自 descriptor；后端 dry-run 预览 → create_database/create_table）
    alter.js           改表（列级结构化 ALTER）表单与后端 dry-run SQL 预览
  app.js               Toast、命令总线、命令面板
  lib/vendor/monaco/   本地 Monaco 编辑器
scripts/dev.mjs        dev:cdp 启动器
datasources.json       本机数据源配置（已忽略，不入库）
```

后端按职责分层为 `src-tauri/src/` 下的 `commands/`（薄命令）、`service/`（方言无关编排与关闭保障）、`driver/`（`driver/mod.rs` 定义驱动/会话/取消/导出 trait 与枚举句柄，当前包含 `driver/mysql/` 与 `driver/postgres/` 两个驱动实现）以及 `error.rs`、`dto.rs`、`config.rs`、`registry.rs`；`main.rs` 只负责应用入口、状态注册与命令注册。前端为无构建链的经典脚本，由 `ui/index.html` 按固定顺序加载：`app.js` → Monaco `loader.js` → `ui/workbench/` 下 14 个业务模块（core、driver、tree、tabs、table、export、editor、table-controls、results、query、ui、session、ddl、alter）→ 入口 `ui/workbench.js`（初始化、数据源对话框、Monaco 引导）。
