# Datum 工作台

Datum 工作台（Datum Design System v1.1）是一个基于 **Tauri 2** 的 MySQL 桌面客户端：Rust 后端（sqlx 0.8 / MySQL）直接连接数据库，原生 HTML/CSS/JS 前端位于 `ui/`，Monaco 编辑器随仓库本地打包。它不再是纯前端静态原型——数据源、对象树、SQL 执行、表数据编辑、事务、表结构修改、导出与会话恢复都走真实 MySQL。

## 快速开始

环境要求：Node.js + npm、Rust 1.77.2+（Windows 需 MSVC 与 WebView2 运行时），以及一个可连接的 MySQL 实例。当前在 Windows + WebView2、MySQL 5.7.39 上开发与验证。

```bash
npm install                                              # 安装 @tauri-apps/cli
npm run dev                                              # 开发模式：tauri dev，加载 ui/ 前端源
npm run dev:cdp                                          # 同上，并开启 WebView2 CDP（默认端口 9222，可用 DATUM_CDP_PORT 覆盖）供自动化/调试
cargo build --release --manifest-path src-tauri/Cargo.toml   # 构建发布 exe（等价于 npm run build 的编译部分）
npm run build                                            # tauri build：发布构建，产物为未打包的 exe（bundle.active=false）
```

- 发布产物：`src-tauri/target/release/datum-design-system.exe`。前端资源在编译时嵌入 exe，**改完 `ui/` 后运行中的 release exe 不会自动更新**，需重新构建；`npm run dev` 才会直接读取 `ui/` 源文件。
- 前端无框架、无构建链；改了 `ui/workbench.js` 可用 `node --check ui/workbench.js` 做语法检查，Rust 侧用 `cargo check --manifest-path src-tauri/Cargo.toml`。
- 直接用普通浏览器打开 `ui/index.html` 会进入无后端的**演示模式**（静态样例数据、模拟执行、不连数据库），仅作界面预览；桌面端才是真实产品。

## 数据库与 datasources.json

- **仅支持 MySQL**，当前只针对 MySQL 5.7.39 验证；表结构修改、全表导出依赖 MySQL 5.7 的元数据与事务行为。
- 本项目开发/验证环境的 MySQL 运行在远端，通过 **chisel 隧道**映射到本机 `127.0.0.1:9085`。应用只按 `datasources.json` 中的 host/port 连接数据库，不创建、不管理、不停止隧道进程；使用前请确认隧道与 MySQL 可达，应用内不要尝试管理隧道。
- 数据源在应用内通过「MySQL 数据源」对话框维护：新建、编辑、复制、删除、测试连接；配置持久化到 `datasources.json`。该文件含**明文密码**，请勿提交版本库或外传。
- 配置文件位置：`<项目根>/datasources.json`（后端从 exe 位置上溯三层定位，如 `src-tauri/target/release/datum-design-system.exe` → 项目根；目录结构不符时退回 exe 同目录）。开发模式与发布 exe 共用项目根这一份配置。

`datasources.json` 为 JSON 数组（可手工编辑后重启应用）：

```json
[
  {
    "id": "ds-local",
    "name": "本地测试库",
    "host": "127.0.0.1",
    "port": 9085,
    "user": "<user>",
    "password": "<password>",
    "default_db": ""
  }
]
```

`id` 为唯一字符串（新建时自动生成），`default_db` 可留空；应用实际连接的目标以数据源配置与页签绑定的库为准。

## 功能说明

### 数据源与对象树

- 支持多个 MySQL 数据源的切换与刷新；对象树按「数据源 → 库 → 表 → 列」懒加载，隐藏 `information_schema` / `mysql` / `performance_schema` / `sys` 系统库。
- 树节点支持展开/折叠、右键刷新与新建控制台、复制对象引用；双击表打开表数据页签。

### SQL 控制台

- Monaco 编辑器本地加载：SQL 高亮、schema 感知补全、格式化、行注释、撤销/重做；`Ctrl/⌘+Enter` 执行选中 SQL，无选区时执行光标所在语句。
- 多条语句按分号切分（识别引号/反引号/注释）并依次执行，多个结果集以页签展示；结果网格只读，可点击列头排序，并导出 CSV / JSON。
- 支持 `EXPLAIN` 解释选中/当前语句；执行中可停止（后端另开连接 `KILL QUERY`）。
- 查询历史保存在本机 localStorage（最多 20 条，去重置顶）；可将当前控制台 SQL 保存为 `.sql` 文件。
- 界面提供命令面板（`Ctrl/⌘+K`）、通知面板、四套主题（浅色 / 深色 / 高对比浅 / 高对比深）与三档密度（紧凑 / 标准 / 舒适）。

### 事务模式

- 工具栏 `Tx:` 可切换：**自动提交 / 手动 / 只读**（按页签维护）。
- **手动**：后端用独立单连接会话开启事务（`tx_open` / `tx_query` / `tx_commit` / `tx_rollback`），支持未提交数据的提交与回滚；DDL 或会隐式提交/结束事务的语句在手动事务中被拒绝，请使用提交/回滚按钮或切回自动提交。关闭带未提交事务的控制台会提示并回滚。
- **只读**：仅放行查询类语句，并在 `START TRANSACTION READ ONLY` 中执行，结束一律 `ROLLBACK`；写语句/DDL/事务控制会被拒绝。
- 应用启动时调用后端 `tx_reset_all`，回滚上一次页面刷新/异常退出遗留的手动事务会话并关闭连接（释放行锁）；手动事务本身不会跨刷新或重启恢复。

### 表数据页签

- 双击对象树中的表打开（或切换到已打开的）表数据页签；页签绑定打开时的连接快照。
- 分页浏览：每页 50 / 100 / 200 / 500 行（单页最多 500 行），默认按主键 `ASC` 排序；工具栏支持手填 `WHERE` / `ORDER BY` 原始 SQL 片段（Enter 或失焦应用）、列头排序、按列值筛选（DISTINCT 值，最多取 200 个，超出有截断提示；二进制列不支持按值筛选）。
- 行内编辑：双击或 `Enter`/`F2` 编辑单元格，支持添加行、标记删除行、设为 NULL（仅 nullable 可写列）；清空输入框表示空字符串。
- 提交时后端在单个事务中批量应用更新/删除/新增（`table_apply_edits`），成功后重新取数；回滚只丢弃本地未提交修改，不调用后端。有未提交修改时会阻止刷新、翻页、排序、筛选、全表导出与改表等操作，需先提交或回滚。
- 可编辑条件：必须是基表、有主键且主键非二进制类型；视图、无主键表、二进制主键表只读。二进制/BIT/空间列只读展示（`0x…` / `0b…` / WKT 文本），生成列不可编辑，新增行不可填写自增列。
- 工具条「DDL」在新控制台执行 `SHOW CREATE TABLE`；「改表」打开列级表结构修改表单（见下）。

### 新建数据库 / 新建表

- 通过菜单/工具条的「新建数据库」「新建表」打开 DDL 表单：实时生成 `CREATE DATABASE` 或 `CREATE TABLE` SQL 预览，确认后经 `run_query` 执行并刷新对象树。
- 新建表表单覆盖常用类型子集（INT / BIGINT / TINYINT / SMALLINT / MEDIUMINT / VARCHAR / CHAR / TEXT / DATETIME / TIMESTAMP / DATE / DECIMAL / JSON），支持列名、长度/精度、允许 NULL、主键、自增（仅整数且为主键）与默认值（按 SQL 表达式输入）。复杂 DDL 仍请在 SQL 控制台执行。

### 修改表结构（改表）

- 工具条「改表」仅对可编辑基表（带非二进制主键）开放；视图、无主键表只读禁用，有未提交行编辑时提示先提交或回滚。
- 支持列级操作：**新增列、删除列、修改列**（列名/新列名、类型与长度参数、允许 NULL、默认值）。同一列一次只允许一个操作，表单只提交被改动的列。
- 类型下拉提供常用类型及 INT / BIGINT / TINYINT / SMALLINT / MEDIUMINT / DECIMAL / FLOAT / DOUBLE 的 UNSIGNED 变体；「保留原类型」时只能修改数字长度/精度参数，并保留原有 `unsigned` / `zerofill` 等修饰符；`enum` / `set` 等复杂原类型仅保留原样，不支持改类型或参数。
- 默认值按**字面值**填写：`无默认值` 与 `值` 两态，空串可表达；`timestamp` / `datetime` 的 `CURRENT_TIMESTAMP` / `CURRENT_TIMESTAMP(3)` 按表达式处理；`bit` 写成 `b'101'` 或 `0b101`；`binary` / `varbinary` 可用 `0x0102` 或普通文本。
- 约束：生成列（VIRTUAL / STORED）仅支持重命名；自增列可改名/改类型但不能改可空性或默认值；未修改的 `AUTO_INCREMENT`、注释、字符集/排序规则、`ON UPDATE`、生成表达式由后端从元数据重建时保留，索引与数据由 MySQL 保留。
- 二进制类型且带非纯文本默认值的列，在保留旧默认值时会被拒绝修改（MySQL 5.7 元数据无法无损读取）；显式覆盖默认值可避开该限制。
- 流程：编辑表单 → 250ms 节流调用后端 `alter_table(dryRun:true)` 生成并原样展示单条 `ALTER TABLE` 预览（不执行 DDL）→ 点击「执行变更」并确认后以同一组操作执行。预览成功文案为「SQL 预览已生成（权限/索引/类型长度由 MySQL 在执行时校验）」：dry-run 只做静态校验，权限、索引限制等由 MySQL 在执行时判定。
- 执行失败时 MySQL 错误内联显示在弹窗，弹窗保持可编辑且库结构不变；成功则刷新表数据与对象树中已加载的表列节点，涉及删列或改名时复位旧 WHERE/ORDER/列筛选/排序，避免引用失效列。

### 导出

**控制台结果集**：导出当前结果集为 CSV（含表头，NULL 为空）或 JSON（对象数组，保留值类型与 NULL）。

**表数据单页导出**（`导出 → CSV / JSON / SQL INSERT`）：导出当前页**已加载的行**，包含本地未提交的修改，排除待删除行与待插入新行；SQL INSERT 跳过二进制类与生成列。

**全表导出**（`导出 → 全表 CSV / JSON / SQL INSERT`）：导出当前有效 `WHERE`（含列筛选）与 `ORDER BY` 下的整表**已提交数据**。

- 后端在只读 `REPEATABLE READ` 事务快照中读取，固定单连接；`COUNT(*)` 与各批 `SELECT` 同快照；不受单页 500 行上限限制。
- 前端以每批 1000 行串行拉取并校验批次偏移与总行数；失败时提示并中止，不下载半截文件；有未提交行修改时阻止全表导出。
- 排序：有主键的表未指定 ORDER BY 时默认按主键 `ASC`；显式 ORDER BY 会追加主键作为稳定次序。**视图与无主键表必须填写 ORDER BY**，否则后端拒绝并提示；手填的 ORDER BY 需能唯一确定行序，否则仍可能跨批重复/漏行。
- 格式口径：CSV 为 UTF-8（带 BOM）+ CRLF，含表头，NULL 输出为空；JSON 为对象数组（缩进 2 空格），列顺序与表一致，所有非 NULL 值转为字符串、NULL 保留为 `null`；SQL 为每行一条 `INSERT INTO ... VALUES (...)`（含尾分号），仅包含非二进制、非生成列（二进制/BIT/空间列只导出展示值，生成列由数据库重算，故 SQL 中跳过），数值类型在能完整匹配数字字面量时裸输出，其余按 MySQL 默认转义规则加引号。
- 时间口径：TIMESTAMP 按 MySQL 服务器**会话时区**的墙钟文本读取/导出（与常规 MySQL 客户端默认会话一致）；若把导出的 SQL 导入到不同时区的会话，请先 `SET time_zone` 对齐。
- 空表：CSV 仅表头行，JSON 为 `[]`，SQL 为空文件。

### 会话恢复（localStorage）

- 使用键 `datum_workbench_session`（v1）保存工作台会话：250ms 节流写入，`pagehide` / `beforeunload` / 页面隐藏时立即落盘。
- 保存内容：主题、密度、当前 schema、页签序号、激活页签；控制台页签的名称、SQL 草稿、db、dsId；表页签的 db/table、dsId、连接身份（host/port/user）及 WHERE、ORDER BY、列筛选、表头排序、每页大小与偏移。
- **不保存**：数据源密码、行数据、未提交编辑、newRows、查询结果、`txSession` / 事务模式。恢复后的控制台一律为「自动提交 / 事务空闲」；表页签只恢复查询条件，不恢复任何行。
- 恢复流程：启动并读取数据源配置后，表页签按 `dsId`（id 失效时按 host/port/user 匹配）重新绑定当前密码并调用 `table_meta` + `table_rows` 重新取数；找不到对应数据源的表页签会被移除，不伪造数据。
- 页签上限 24 个：超过时只保存**包含当前激活页签的连续 24 个页签**（窗口内草稿完整保留，active 存窗口内相对下标），保存后与恢复时各提示一次被丢弃的页签数量。
- 损坏/缺失/旧版本/字段类型错误的快照会逐项校验并回退默认；localStorage 读写异常被吞掉，不阻塞启动。

## 已知限制与实现口径

- **仅 MySQL**：不支持 PostgreSQL 等其它数据库；开发与验证只覆盖 MySQL 5.7.39；系统库在对象树中隐藏。当前只在 Windows + WebView2 上验证，其它平台未验证。
- **手动事务不跨刷新/重启恢复**：事务会话保存在后端进程内存中；页面刷新或应用重启后由 `tx_reset_all` 回滚并释放锁，UI 恢复为自动提交。手动事务中禁止 DDL 与隐式提交语句；只读模式只允许查询类语句。
- **行数上限**：控制台/自动提交/只读执行每条语句最多返回 500 行（超出截断并标记）；表数据单页最多 500 行；列筛选值列表最多 200 个。全表导出不受 500 行限制，但仅按当前 WHERE/ORDER 导出。
- **行编辑范围**：仅带非二进制主键的基表可编辑；视图/无主键/二进制主键只读；二进制、BIT、空间列只读展示；生成列不可编辑。未提交编辑仅存于前端内存，不会随会话恢复保存。
- **导出内存/分批口径**：全表导出后端按 `LIMIT/OFFSET` 分批（前端每批 1000 行），深分页代价随 offset 增长；前端仍会在内存中聚合整表行并构建整表文本后一次下载，导出期间入口禁用且不提供中途取消。**百万行级大表不建议直接全表导出**，后续应改为边取边流式写文件（代码中已用 `ponytail:` 注释标明上限与升级路径）。
- **全表导出排序**：视图与无主键表必须显式提供 ORDER BY；后端只检查是否提供，不校验其唯一性；依赖 InnoDB 事务快照保证同快照读取，非事务引擎不保证一致性。
- **全表导出会话**：空闲超过 600 秒的导出会话会在下一次打开全表导出时回滚并关闭；异常中断后不能续传，需要重新导出。
- **改表范围**：仅列级 ADD / DROP / MODIFY，不支持通过表单修改索引、外键、主键、唯一约束、分区等（请在 SQL 控制台处理）；类型受白名单限制；生成列仅可改名；自增列不可改可空/默认值；dry-run 不校验权限与 MySQL 执行期语义（如索引列改 TEXT 等由执行时报错，内联显示且不修改库）；MySQL 5.7 对被生成列引用的基列改名等限制会直接报错。
- **表数据导出格式**：表 CSV/JSON 导出把非 NULL 值统一为字符串（JSON 只保留 `null`）；控制台结果集 JSON 导出保留原始值类型。SQL 导出跳过二进制类与生成列，SQL 字面量按 MySQL 默认（反斜杠转义）规则书写。
- **会话恢复**：只持久化到当前 WebView 的 localStorage；最多保存 24 个页签的窗口；不保存密码、行数据、未提交修改、结果集与事务；表结构在应用关闭期间发生变化时，旧的 WHERE/ORDER/列筛选可能使恢复加载失败，清除对应条件即可恢复。
- **旧原型资产**：仓库中的 `datum-design-system/`、`docs/`、`.superpowers/`、`.worktrees/` 等为历史设计稿、计划或工作目录，不属于运行时；真实产品代码以 `ui/` 与 `src-tauri/src/main.rs` 为准。

## 目录结构

| 路径 | 说明 |
|---|---|
| `src-tauri/src/main.rs` | Rust 后端全部 Tauri 命令与状态：数据源配置、查询/只读/手动事务、取消查询、表元数据/分页/列值/批量编辑、改表 ALTER、全表导出会话 |
| `src-tauri/Cargo.toml` | Rust 依赖：tauri 2、sqlx 0.8（mysql/chrono/rust_decimal/json）、serde/serde_json；Windows 下 webview2-com |
| `src-tauri/tauri.conf.json` | Tauri 2 配置：`frontendDist = ../ui`、`withGlobalTauri = true`、窗口 1440×900（最小 1180×700）、bundle 关闭 |
| `ui/index.html` | 工作台页面 DOM：菜单/工具条/对象树/编辑器/表数据/结果区/通知/状态栏及各类弹窗（数据源、DDL、改表）与内联 SVG 图标 |
| `ui/workbench.css` | 全部样式：四主题 × 三密度、布局与组件 |
| `ui/app.js` | 共享运行时：Toast、命令总线、命令面板 |
| `ui/workbench.js` | 前端主逻辑：对象树、页签、Monaco 编辑与执行、事务、表数据网格与编辑、改表、导出、会话恢复等 |
| `ui/lib/vendor/monaco/` | 本地打包的 Monaco 编辑器（离线可用，无 CDN） |
| `scripts/dev.mjs` | `npm run dev:cdp` 启动器：调用 tauri dev 并为 WebView2 注入 `--remote-debugging-port` |
| `datasources.json` | 本机数据源配置（运行时生成/更新，含明文密码，勿外传） |
| `package.json` / `package-lock.json` | npm 脚本与唯一开发依赖 `@tauri-apps/cli` |
| `datum-design-system/`、`docs/` | 原设计系统与历史规格/计划（只读参考，不参与运行） |

## 快捷键

- `Ctrl/⌘+Enter` 执行选中/当前 SQL；`Ctrl/⌘+/` 切换行注释；`Ctrl/⌘+K` 命令面板；`Alt+1` / `Alt+2` 显示/隐藏对象树、通知面板；`Escape` 关闭浮层/弹窗。
- 表数据/结果网格：`Enter` 或 `F2` 进入单元格编辑，`Enter` 确认、`Escape` 取消；`Ctrl/⌘+C`（非输入态）复制选中树节点名称。
