# Tessera

[中文](README.md) | [English](README.en.md)

> 用 Rust + Electron 构建的开发者数据库工具。

Tessera 是面向开发者的数据库管理工具：连上库、写查询、看结果、改数据，都在一个窗口里完成。连接一次就长期在线，补全知道你在写哪张表，大结果集滚动不卡，改完数据一眼看到影响行数，常用查询存得下来。

后端是独立的 Rust 进程（`tessera-daemon`，stdio 上的 JSON-RPC），前端 React + CodeMirror 6 跑在 Electron 里；壳只负责窗口、菜单、对话框和进程生命周期。驱动、会话、SQL 解析、语言服务、AI 全部在 Rust 侧，Electron 升级不会碰数据通路。崩溃也是隔离的：界面挂了不影响后端，后端挂了壳会自动重启它并重载界面。

交互组织与工程能力的设计，参考了 [DBeaver](https://github.com/dbeaver/dbeaver)（社区开源版）等成熟数据库工具。

![主界面：连接树、SQL 编辑器与结果网格](images/screenshot-main.png)

## 目录

- [支持的数据源](#支持的数据源)
- [功能特性](#功能特性)
- [快速开始](#快速开始)
- [命令行工具](#命令行工具)
- [架构](#架构)
- [开发与测试](#开发与测试)
- [已知限制](#已知限制)
- [License](#license)

## 支持的数据源

| 驱动 | ID | 命名空间 | 事务 | 实现方式 |
|---|---|---|---|---|
| SQLite | `sqlite` | attached database | ✓ | `rusqlite`（bundled，无需系统库） |
| MySQL / MariaDB | `mysql` | database | ✓ | `mysql` crate，rustls 后端 |
| PostgreSQL | `postgres` | schema（支持切库） | ✓ | `postgres` crate，文本协议 |
| ClickHouse | `clickhouse` | database | — | HTTP 接口 |
| Redis | `redis` | DB 0-15 | — | `redis` crate |
| MongoDB | `mongodb` | database / collection | — | `mongodb` crate |

六个驱动默认全部编入。也可以用 Cargo feature 裁剪：`--no-default-features --features sqlite,mysql`。

## 功能特性

### 连接管理

- 持久连接会话：一条连接长期存活，查询、结构浏览、事务都在同一会话上执行，避免反复握手
- 连接管理：新建、编辑、删除、测试连接，支持复制连接
- 密码交给系统密钥存储（Windows DPAPI / macOS Keychain / Linux Secret Service），配置里只保存引用，目录位于 `%APPDATA%\tessera`
- 「保存口令」可选：不勾选时密码不落盘，连接时弹窗询问
- 向导式连接对话框：常规 / 高级 / 数据库 / SSL / SSH / HTTP 页签，底部「测试连接」，错误以红色横幅显示
- 连接类型与颜色：每条连接可标为开发 / 测试 / 生产，也可以自定义颜色；侧边栏的色条、查询标签上的圆点和连接信息栏都用这个颜色，一个窗口里开着多个库时一眼能分清
- 初始化 SQL：连接成功后自动执行的一组语句（例如设置字符集、时区、`search_path`），自动重连后也会重新执行；任何一条失败，这次连接就按失败处理并指出是哪条语句
- 生产连接保护：类型为「生产」的连接，执行危险语句时始终需要确认，不受设置里的开关影响
- SSH 隧道：支持密码、公钥、密码+公钥三种认证；建立本地端口转发后驱动只连 `127.0.0.1`，四种网络型驱动通用
- SSL / TLS：支持 CA、客户端证书、私钥，以及 `disable` / `require` / `verify-ca` / `verify-full` 模式
- HTTP 隧道：通过 HTTP 代理访问数据库
- 连接迁移：从 `.ncx` 格式的连接导出文件批量导入现有连接，密码自动解密后改存到本机系统密钥存储，SSH / SSL 设置一并迁移；不支持的连接类型会单独列出原因
- 分组与对象隐藏：连接可按 `公司/生产` 分组建树、拖进分组；对象可隐藏并在连接菜单里恢复
- 连接级执行选项：连接类型可配置自动提交 / 非查询语句确认 / 保存前确认，也可新增自定义类型；确认框支持「不再提示」并在设置里恢复；连接可覆盖行数上限 / 提交策略 / 出错处理 / 语句超时；可设置保活间隔、重连次数、初始化 SQL 忽略错误与事务隔离级别

### 对象浏览

- 左侧连接树：连接 → 数据库 → 表 / 视图 分类
- 多库 / 多 schema 浏览：MySQL database、PostgreSQL schema、SQLite attached database
- PostgreSQL 切库：连接树里的数据库下拉框列出 `pg_database`，切库时重连客户端并刷新 schema
- 双击数据库在主区打开对象列表（名称 / 类型、搜索、双击行打开数据）
- 双击表直接打开 `SELECT * ... LIMIT 200` 预览标签页
- 右键表可以生成 SQL（SELECT / INSERT / UPDATE / DELETE / CREATE TABLE；INSERT 排除自增列、优先用真实默认值，UPDATE / DELETE 用主键定位；可带全限定名 / 注释，直接打开到编辑器）
- 删除与重命名前先看脚本：删除对话框列出 `DROP` 语句和引用它的外键，重命名先显示 `RENAME TABLE` / `ALTER TABLE ... RENAME TO`，确认后才执行
- 新建表：对象列表工具栏与数据库右键都能打开空表设计器；表名可编辑、重名预检，保存时生成 `CREATE TABLE`（主键 / 默认值 / 注释 / 索引）
- 表设计器：字段行支持「唯一」勾选；外键页的引用表可搜索、引用键从主键里选、按列名自动对应，支持多列外键；另有约束（唯一 + 检查）、触发器、表属性（注释 / 引擎 / 字符集 / 排序规则）页
- DDL 查看器：语法高亮 + 行号，支持复制、保存为文件、在编辑器中打开
- 全局搜索（工具菜单）：匹配方式可选「包含 / 开头是」，按表 / 视图 / 列筛选，默认最多 100 条并提示截断
- 结构对比：可以选同一连接下的两个库 / 模式；逐表展开列（旧类型 → 新类型与变化项）、主键、索引、外键、唯一约束、注释的差异，迁移脚本包含完整的建表语句
- 导入：CSV / TSV / JSON 可粘贴或选文件，按 100 行预览、按批写入，可新建表并按样本推断列类型（完整选项见「导入导出」）
- 表维护：MySQL 的 ANALYZE / CHECK / OPTIMIZE / REPAIR，PostgreSQL 的 VACUUM（FULL / VERBOSE）/ ANALYZE；生产连接执行前始终确认
- 会话管理：面板每 5 秒自动刷新，可只取消某个会话正在执行的查询；选中会话显示完整 SQL
- 服务器变量：MySQL / PostgreSQL 连接的信息栏有「服务器变量」页，按名称搜索
- 欢迎页：没有任何连接时提供新建连接 / 打开示例库 / 打开 SQL 文件；示例库一键生成并自动连接
- 帮助 → 快捷键：列出编辑器、网格与全局快捷键；设置的行为页可打开日志文件夹
- 右侧连接信息栏：配置文件位置、服务器版本（实时查询）、会话数、主机 / 端口 / 初始库 / 用户名
- ER 图：右键数据库节点选「ER 图」（或点 Ribbon 的「模型」），把整个库的表、主键和外键关系画成一张图，详见下文「ER 图」一节
- 函数：右键数据库节点选「函数」（PostgreSQL），列出函数与存储过程的名称、语言、参数与返回类型；双击打开源码，只读的函数体带行号和断点栏，可以直接调试

### SQL 编辑器

基于 CodeMirror 6，按方言高亮。

- 执行：`Ctrl+Enter` 或 `F5` 只跑选区或光标所在的一条语句，`Ctrl+Shift+Enter` 跑整个标签页的脚本，`Alt+P` 从光标所在语句跑到末尾；取消：`Esc`
- 语句超时：设置里的「语句超时」按条计时，到点后中断正在执行的语句（PostgreSQL / MySQL / SQLite 支持原生取消）
- 注释切换：`Ctrl+/` 行注释、`Ctrl+Shift+/` 块注释
- 危险语句确认：`DROP` / `TRUNCATE`，以及不带 `WHERE` 的 `UPDATE` / `DELETE`，执行前二次确认（可在设置里关闭；生产连接始终确认）
- 多标签页（`Ctrl+Q` 新建 / `Ctrl+W` 关闭），每个标签页自带目标库，多窗口查不同库互不干扰
- 智能补全：表 / 视图、列、别名、函数、连接条件、关键字、片段七类
  - 列项带类型、PK / NOT NULL / 默认值，悬停展开显示所属表与列注释
  - 表项带表 / 视图类型、列数与表注释
  - 按语句作用域裁剪候选：解析光标所在语句的 `FROM` / `JOIN`，列只来自这些表；没有 `FROM` 就不给列
  - `u.` / `users.` 按别名或表名解析到具体表
  - 表名自动带别名：`FROM ` 后选中表得到 `users u`；设置里可选不加别名 / 追加别名 / 追加 `AS` 别名，别名与语句里已有的名字冲突时自动加序号
  - JOIN 只提示能关联的表：按外键关系过滤；选中后追加 ` ON`，`ON` 之后第一条候选是现成的连接条件（如 `o.user_id = u.id`）
  - 关键字按子句给出：`SELECT` 后是 `FROM`，表后是 `WHERE`，`UPDATE` 表后是 `SET`，不再任何位置都列全量关键字
  - 函数补全：内置函数按方言给出，用户函数来自连接的函数目录；插入 `UPPER()` 后光标在括号里
  - 语句开头给出方言关键字（MySQL 的 `USE` / `FLUSH`、PG 的 `COPY` 等）
  - `Ctrl+点击` 跳到定义：表 / 视图打开表页，函数 / 存储过程打开源码页
  - `Ctrl+Space` 手动触发
  - 表 / 列候选、悬停、诊断与大纲由内置的 SQL 语言服务（Rust，`tessera-languageserver`）按语法树给出：支持嵌套子查询与 CTE 的作用域，`SELECT` 列表里也能看到 `FROM` 的表；输入写到一半（`SELECT u. FROM users`）时用词法扫描补上作用域。前端保留一套轻量解析作为候选为空时的兜底
- 代码片段：内置通用片段（`sel` / `ins` / `upd` / `del` / `cte` / `case` / `createtable`）与方言片段（MySQL `upsert`、PG `onconflict` / `returning`、SQLite `rowid` 等），支持自定义；`${1:占位}` 插入后可用 `Tab` / `Shift+Tab` 跳转
- SQL 格式化（`Ctrl+Shift+F`）：关键字大写、主子句换行、缩进；字符串与注释原样保留，可重复执行
- 代码大纲：右侧面板列出脚本里的 `CREATE` / `ALTER` / `DROP` 对象与其他语句，点击跳转
- 查找替换（`Ctrl+F`）：区分大小写、全词匹配、正则表达式
- 查询历史：记录每次执行的 SQL、连接、真实执行耗时、结果行数与影响行数，可搜索、可一键填回编辑器
- 脚本变量：`@set 变量 = 值`、`@unset 变量`、`@echo 文本`，语句里用 `${变量}` 引用；变量只在一次执行内有效，字符串与注释里的 `${...}` 不展开
- 出错时询问：多语句脚本里某条语句出错时，可以选择停止、重试、跳过这一条或之后全部忽略（Esc 等于停止）
- 统计面板：结果工具栏的「统计」逐条列出语句的耗时、行数 / 影响行数与状态，点击跳到对应结果
- 固定结果：固定的结果不会被下一次执行替换，新结果排在它后面
- SQL 文件：打开 / 另存为时记住文件路径，`Ctrl+S` 直接写回；标题前的 `•` 表示有未保存修改；「文件」菜单里可以重新打开最近的文件
- 关闭保护：关闭有未保存 SQL、正在执行的查询或有未保存数据修改的标签页时先确认；关窗口同理

### AI 助手

侧边面板，接入任何 OpenAI 兼容的聊天接口（服务地址、模型、API Key 在设置里配置）。

- 四种意图：生成（描述需求 → SQL）、解释（解释编辑器里的语句）、优化（给出改写建议）、修复（带着报错信息修 SQL）；`Ctrl+Enter` 发送
- 多轮对话：可以接着上一轮继续追问；每个连接各有一份对话，收起面板或切换标签页都不会丢，「新对话」清空重来
- 多套配置档：按连接选择配置档；首次发送表结构前确认（拒绝后本次不发送表结构，工具也拒绝查结构）；发送范围开关（列类型 / 注释 / 外键 / 索引）、附加指令、token 用量显示与总开关
- 模型可以自己查结构：每次请求只发送表名 / 类型 / 注释清单，列信息由模型通过「列出表」「查看表结构」两个工具按需获取，提示词更小，也不会一上来就把整个库发给模型
- **执行查询必须经过你同意**：模型要跑查询时弹出确认框，显示完整 SQL；可以选「本对话内不再询问」
  - 只有 `SELECT` / `SHOW` / `EXPLAIN` 这类只读语句才可能被执行，在会话线程里把关，最多返回 200 行
  - 写语句（`INSERT` / `UPDATE` / `DELETE` / `DDL` …）不会出现确认框，直接拒绝并告知模型，模型会改为只给出 SQL
- 回复按 Markdown 显示（标题、列表、表格、代码块）；SQL 代码块带「插入」「替换全文」按钮，把语句放进编辑器，不会自动执行
- 「停止」按钮会中断正在进行的请求，等待中的确认框一并取消
- 发送给模型的内容只有：表名、列名与类型、是否为主键 / 可空、注释（可选），以及你输入的 SQL 和问题；查询结果里每个单元格最多 2,000 个字符、每次最多 60,000 个字符。不发送连接地址、用户名或密码

### 结果集

- 虚拟滚动表格，列宽拖拽，行区间选择，`Ctrl+C` 复制 TSV（含制表符或换行的单元格加引号），NULL 弱化显示，截断提示
- 复制为：右键「复制为」可以复制成 CSV、带表头的制表符文本、Markdown、HTML、JSON、XML、SQL INSERT；也可以只复制列名
- 按值筛选：单元格右键按当前值筛选（操作符按列类型给出），列头右键「按值筛选…」可以勾选取值（带行数）生成 `IN` 条件；表数据页的 WHERE 输入框会记住最近 20 条筛选
- 网格内查找：`Ctrl+F` 在已加载的行里查找，`Ctrl+G` 打开查找条并跳到指定行
- 再取更多行：结果被行数上限截断时，可以「再取 1000 行」或「取全部」（最多 20 万行，执行前确认）
- 数值列右对齐
- 筛选 / 排序下推到 SQL：表数据页顶部 WHERE 筛选条，表头点击循环「升序 → 降序 → 取消」；条件不是前端内存过滤，大表同样可用
- 值查看器：双击只读单元格打开，支持文本 / Hex（hex dump + ASCII 列）/ JSON（自动格式化）/ XML（缩进格式化，标签不匹配时提示）/ 图片
  - BLOB 按需从后端读取完整内容：图片按文件头识别 PNG / JPEG / GIF / BMP / WebP / ICO 并直接显示，Hex 视图显示全部字节
  - 任何值都可以「另存为」文件（BLOB 按原始字节，文本按 UTF-8），不经过界面传输，所以没有大小限制；在查看器里打开的上限是 32 MB
- 表单视图：结果工具栏在「表格」和「表单」之间切换；表单视图把当前行按「列名 / 值」竖排显示，用上一条 / 下一条或方向键切换记录，适合列很多的结果。第一版只读
- 分组统计：工具栏「分组」按某一列统计每个取值的行数，并对数值列求合计（由数据库用 `GROUP BY` 算出，大表同样可用）；点击某个取值，表数据页会把它应用为筛选条件，查询页会把条件插入编辑器。最多显示行数最多的 200 个取值
- 行数上限可选（100 / 1k / 5k / 20k / 100k）
- 导出：CSV / JSON / XML / Markdown / HTML / SQL INSERT / XLSX，导出前可以选范围、列与格式选项（完整选项见「导入导出」）
- 执行计划：工具栏「执行计划」对当前 SQL 跑 `EXPLAIN`；MySQL / PostgreSQL 解析成计划树（节点、表、索引、行数、cost），其他方言退回文本
- 会话管理：列出服务端连接（id / 用户 / 主机 / 库 / 状态 / 耗时 / 当前 SQL），可终止其他会话（二次确认，不能终止自己）

### 数据编辑

- 双击单元格编辑，方向键 / `Tab` 移动，`Enter` 提交，`Esc` 取消
- 添加 / 删除记录，复制当前记录，保存 / 取消更改；按主键生成 `UPDATE` / `DELETE` / `INSERT`
- 保存前预览：保存前显示将要执行的 SQL 与新增 / 修改 / 删除行数（生产连接始终预览，普通连接可在设置里关闭）
- 撤销 / 重做：网格里 `Ctrl+Z` / `Ctrl+Y` 逐步撤销单元格改动；右键「恢复原值」把单元格改回数据库里的值
- 粘贴：从表格软件复制多行多列，在网格里 `Ctrl+V` 从当前单元格开始填入，只读列跳过，末尾自动补新行
- 空字符串与 NULL：留空表示 NULL，输入两个单引号 `''` 表示空字符串
- 无主键表：确认后用全部列定位要修改 / 删除的行；内容完全相同的行会被一起修改
- 没有主键的表默认只读，点编辑栏的「用全部列定位并编辑」并确认后可以编辑
- 编辑控件按列类型切换：`date` 用日期选择器、`datetime` / `timestamp` 用日期时间选择器、`time` 用时间选择器、`bool` / `tinyint(1)` 用 TRUE / FALSE / NULL 下拉、`enum(...)` 用枚举下拉、数值列用 number 输入，其余用文本输入
- 未保存更改在切换标签页、翻页、刷新、关闭时会提示放弃

### 表设计

- 表数据页「设计表」，列级增删改 + 主键 + 注释 + 默认值 + 非空
- 先「预览 SQL」再「保存」，四种 SQL 驱动按各自方言生成语句
- MySQL 加自增列会自动拆成「加列 → 加主键 → MODIFY 补自增」三步，避开 `ERROR 1075`

![表设计器：字段、索引、外键、约束、触发器与表属性页](images/screenshot-designer.png)

### ER 图

- 在标签页里打开，画出整个库的表（列、类型、主键、可空）、视图和外键连线，按「被引用的表在左」分层排版
- 交互：拖动表调整位置，滚轮缩放，拖动空白处平移，「适应窗口」回到全图；点击连线高亮两端的外键列；双击表打开表设计
- 导出 SVG（矢量）或 PNG（2 倍分辨率，最长边不超过 8000 像素），导出结果和界面上的布局一致
- 取结构时 PostgreSQL、MySQL 各用一条查询；其他驱动逐表读取。一次最多 400 张表，超出时只画前 400 张并在状态栏说明；指向自身的外键不画连线

![ER 图：整库的表、主键与外键关系](images/screenshot-er.png)

### 事务与执行

- 开始事务 / 提交 / 回滚，状态栏显示「事务中」
- 自动提交可以按连接关闭（连接属性里的「自动提交」），也可以在设置里改全局提交策略；关闭后执行前自动开启事务，改动要手动提交或回滚
- 后台执行：会话线程执行，UI 不卡
- 会话 Actor 模型：查询、结构、事务都走同一条后台线程

### 存储过程调试

PostgreSQL 的 PL/pgSQL 函数 / 存储过程可以逐行调试（需要服务器安装 `pldbgapi` 扩展，连接账号有相应权限）。

- 在函数源码的行号栏点一下设断点（再点取消）；一个断点都没有时停在函数体的第一条语句上
- 工具栏：调试（填写实参后执行这次调用）、步入 / 步过 / 继续 / 停止
- 面板显示当前帧的变量（名称、类型、值，NULL 弱化显示）与调用栈（函数签名、行号）；当前停在的行在编辑器里高亮
- 调试期间可以直接增删断点，立即生效；服务器不接受的行号（空行、`BEGIN` / `END`）显示成空心圈
- 结束后面板显示调用的返回结果；状态栏显示「调试中」
- 开始前会检查扩展是否安装、函数是不是 PL/pgSQL 写的，不满足时给出明确的提示；调试用独立的三条连接（控制 / 目标 / 管理），不影响当前会话里的其他查询
- 协议没有「步出」，所以工具栏不提供这个按钮（DBeaver 对 PostgreSQL 也没有实现）

### 界面语言

- 支持中文与英文；默认跟随系统（Windows 的 UI 语言，任何中文变体都算中文），系统不是中文时用英文
- 设置 → 外观 → 界面语言：跟随系统 / 中文 / English；切换后窗口自动重载
- 英文词典以中文原文为键（`crates/tessera-desktop/ui/src/i18n-en.json`），代码里写 `t("新建查询")`：中文模式下原样返回，英文模式下查表；缺译时退回中文，不会出现空白
- 界面文案（菜单、功能区、侧边栏、工具栏、面板、对话框、设置、提示、错误说明）都在词典里；SQL 关键字、驱动名、对象名等数据不翻译

### 导入导出

- 导入：CSV / TSV / JSON 可以粘贴，也可以选文件；文件在后端读取并识别 UTF-8 / GBK，按首行列名直接对应目标列，按 100 行预览、按批写入；可新建表并按样本推断列类型；重复键可选报错 / 忽略 / 更新（按驱动能力）
- 导出：CSV / JSON / XML / Markdown / HTML / SQL INSERT / XLSX；导出前可以选范围（全部 / 选中的行）、列、表头、分隔符、NULL 文本、BOM 与防公式注入；导出完成后可以直接打开所在文件夹
- Redis 键浏览：DB 列表按 `CONFIG GET databases`（默认 DB 0-15，ACL 禁止时回退 keyspace）→ 键列表（`SCAN`，显示类型 / TTL / 内存占用）→ 按键类型显示 string / hash / list / set / zset / stream 内容；支持 `rediss://`（SSL 页签）
- MongoDB 集合浏览：集合列表可看文档数、数据/存储大小与索引，索引支持复制 `createIndex` 语句；`find` / `aggregate` 游标自动 `getMore`

### 界面

- 顶部菜单栏 + Ribbon 大图标命令栏（连接 / 新建查询 / 表 / 视图 / 模型 / 用户 / 查询库 / 备份 / 计划任务 / 刷新）
- 可拖拽分栏、可折叠侧边栏
- 关闭时保存窗口尺寸与位置

### 设置

设置对话框分编辑器、结果集、查询、外观、行为、AI 助手六页。除 AI 助手页需要点「保存」外，其余改动即时生效并写入 `settings.json`：

- 编辑器：字号、字体、缩进宽度、补全延迟、表名补全时的别名方式、自动换行、行号、当前行高亮、括号补全、语法诊断、悬停提示
- 结果集：默认行数上限、NULL 显示文本、是否显示行号列
- 查询：危险语句确认、提交策略、出错处理（可选「每次询问」，默认）、语句超时、保存数据修改前预览 SQL
- 外观：界面语言（跟随系统 / 中文 / English）、主题、密度（舒适 / 紧凑）、强调色
- 行为：双击对象列表里的表时打开数据还是表设计
- AI 助手：服务地址（可从常见服务里选）、模型、API Key（保存到系统密钥存储；也可以改用环境变量 `TESSERA_AI_API_KEY`，此时不落盘）、超时、上下文 token 预算、是否把表和列的注释一起发给模型

## 快速开始

### 环境要求

- Rust 1.75+（MSVC toolchain）
- Node.js 20+
- Windows 上需要 MSVC Build Tools

### 构建与运行

```bash
# 1. 安装依赖（渲染层 + Electron 壳）
npm install --prefix crates/tessera-desktop/ui
npm install --prefix crates/tessera-desktop/electron

# 2. 构建渲染层与壳，并编译后端
npm run build --prefix crates/tessera-desktop/ui
npm run build:main --prefix crates/tessera-desktop/electron
cargo build -p tessera-daemon

# 3. 启动（壳会自动找到 target/debug/tessera-daemon.exe）
cd crates/tessera-desktop/electron && npm start
```

需要热更新时：一个终端跑 `npm run dev --prefix crates/tessera-desktop/ui`（Vite，1420 端口），
另一个终端跑 `cd crates/tessera-desktop/electron && npm start -- --dev`。

### 打包发布

```bash
cd crates/tessera-desktop/electron
npm run dist
```

按宿主机自动选择产物（Windows → NSIS 安装包 + 便携 ZIP；macOS → DMG + ZIP；
Linux → AppImage + deb），产物在仓库根的 `dist/electron/`。后端 daemon 打在
`resources/bin/<os>-<arch>/` 下随包分发；`npm run dist -- --arch arm64` 可打同系统的另一个架构。

## 命令行工具

`tessera-cli` 提供无 GUI 的查询能力，适合脚本化与快速验证。

```bash
# 生成示例库（users / orders / v_order_summary）
cargo run -p tessera-cli -- --init-demo --db demo.db

# 查询并输出 CSV
cargo run -p tessera-cli -- --db demo.db --sql "SELECT * FROM users" --format csv

# 从文件执行，输出 JSON，限制 10 行
cargo run -p tessera-cli -- --file query.sql --format json --limit 10

# 连接远程数据库
cargo run -p tessera-cli -- --driver postgres --host 127.0.0.1 \
  --user postgres --password *** --db postgres --sql "SELECT 1"
```

| 参数 | 说明 |
|---|---|
| `-d, --driver` | 驱动 ID（默认 `sqlite`） |
| `-f, --db` | 数据库文件路径或库名 |
| `--host` / `--port` | 主机与端口 |
| `-u, --user` / `-p, --password` | 认证信息 |
| `-q, --sql` | 直接执行 SQL |
| `--file` | 从文件读取 SQL |
| `--format` | 输出格式：`table`（默认）/ `csv` / `json` |
| `--limit` | 结果行数上限 |
| `--ssl-mode` / `--ssl-ca` / `--ssl-cert` / `--ssl-key` | TLS 配置 |
| `--profile` | 按名字复用桌面端保存的连接（密码同样由系统密钥存储解密）；连接名不存在时列出可用连接 |
| `--init-demo` | 初始化示例库 |

## 架构

```
┌──────────────────────────────────────────────┐
│ Electron 壳（crates/tessera-desktop/electron）│
│   ├─ 主进程：窗口 / 菜单 / 对话框 / 单实例     │
│   ├─ preload：invoke / listen / 对话框桥       │
│   └─ ui/：React + TypeScript + CodeMirror 6  │
│              │ invoke / 事件通知                │
└──────────────┼───────────────────────────────┘
               │ stdio JSON-RPC 2.0（NDJSON）
┌──────────────▼───────────────────────────────┐
│ tessera-daemon                                │
│   ├─ 119 个命令的分发表（tessera-service）     │
│   └─ 事件回传：ai://event / debug://event      │
└──────────────┬───────────────────────────────┘
               ▼
┌──────────────────────────────────────────────┐
│ tessera-core::SessionHandle                  │
│   后台线程持有 Box<dyn Connection>            │
│   （查询、结构、事务都走同一会话）              │
└──────────────┬───────────────────────────────┘
               ▼
┌──────────────────────────────────────────────┐
│ tessera-drivers                              │
│   sqlite / mysql / postgres /                │
│   clickhouse / redis / mongodb               │
└──────────────────────────────────────────────┘
```

### crate 划分

| crate | 职责 |
|---|---|
| `tessera-core` | `Value` / `QueryResult`、`Driver` / `Connection` trait、`DriverRegistry`、配置存储、会话 Actor |
| `tessera-sqlparse` | 方言感知的语句拆分（`DELIMITER`、PL/SQL 块、`$$` 引用、可执行注释），以及作用域解析用的语法树（CST） |
| `tessera-languageserver` | 编辑器用的 SQL 语言服务：按语言服务协议分发请求（打开 / 变更文档、补全、悬停、诊断、文档符号、跳转到定义），按版本缓存解析结果 |
| `tessera-ai` | OpenAI 兼容聊天客户端（流式解析、工具调用片段的累积）、提示词构造、「模型请求工具 → 执行 → 回传结果」的对话循环 |
| `tessera-drivers` | 六种驱动实现；命名空间（库 / schema）、按库取表 / 列（含注释与默认值）、整库结构（表、主键、外键）、函数目录与源码、PostgreSQL 调试协议、事务、行数上限；SSH / TLS / HTTP 隧道 |
| `tessera-service` | 119 个命令的实现（连接、执行、结构、对比、传输、AI、调试），不依赖 GUI 框架 |
| `tessera-secret` | 系统密钥存储：Windows DPAPI / macOS Keychain / Linux Secret Service |
| `tessera-daemon` | stdio JSON-RPC 服务端；每个方法一项分发，事件以 notification 回传 |
| `tessera-host-shim` | 命令层的宿主抽象（`State` / `AppHandle` / `#[hostshim::command]`），让 service 不依赖 GUI 框架 |
| `tessera-desktop`（目录） | 不是 crate：`ui/`（React 渲染层）与 `electron/`（Electron 壳、打包脚本、端到端测试） |
| `tessera-cli` | 命令行入口 |

### 前端模块

编辑器侧的逻辑尽量做成无 IPC 的纯函数，便于单测：

| 文件 | 职责 |
|---|---|
| `sqlSchema.ts` | 补全项模型（`WordType` / `Comment` / `ParentInfo` / 类型优先级） |
| `sqlScope.ts` | 按光标定位语句、解析 `FROM` / `JOIN` 表与别名、解析 `u.` 限定符 |
| `sqlKeywords.ts` | 按方言的语句起始关键字 |
| `snippets.ts` | 内置 + 用户片段，`${n:默认}` 占位符展开 |
| `sqlFormat.ts` | 词法级 SQL 格式化 |
| `sqlLint.ts` | 语句拆分与代码大纲 |
| `sqlDanger.ts` | 危险语句识别（DROP 类、不带 WHERE 的 UPDATE / DELETE）与确认文案 |
| `connectionType.ts` | 连接类型（开发 / 测试 / 生产）、颜色解析与提交前的校验 |
| `valueViews.ts` | 值查看器用的十六进制编解码、图片格式识别、XML 格式化 |
| `grouping.ts` | 分组统计语句与筛选条件的生成 |
| `queryLanguage.ts` | 各驱动的查询语言、命令补全与提示 |
| `importParse.ts` | CSV / TSV / JSON 导入解析 |
| `ai.ts` | AI 助手的请求模型、意图文案、发送前的校验 |
| `aiStore.ts` | AI 对话状态：事件归约（增量文本、工具卡片、确认框、结束 / 出错），按连接保存对话 |
| `markdown.ts` | 回复用的 Markdown 解析（代码块、列表、表格、行内样式） |
| `erLayout.ts` | ER 图的分层布局、列宽计算、连线走向 |
| `erSvg.ts` | ER 图导出用的 SVG 字符串生成 |
| `languageClient.ts` | 语言服务的文档同步与请求封装：补全、悬停、诊断、大纲、定义，字节偏移与 UTF-16 偏移的换算 |
| `routines.ts` | 函数参数解析、调用语句生成、断点行的判断 |
| `debugStore.ts` | 调试会话的状态：事件归约（停下、断点、结束、出错），按函数记住断点 |
| `i18n.ts` | 界面语言：启动时读语言、切换后重载、`t("中文原文")` 查表 |
| `i18n-en.json` | 英文词典：以中文原文为键，覆盖界面文案 |

### 设计要点

**会话 Actor**：每个连接一个后台线程，持有真实连接对象。所有操作（查询、列表、事务、取消）以消息形式投递到该线程，结果通过 channel 返回。这样连接不会被多线程并发访问，事务状态也天然绑定在会话上。

**语句拆分**：`tessera-sqlparse` 不是完整的 SQL parser，而是方言感知的词法切分器。它要处理 `DELIMITER` 动态记号、PL/SQL 块边界、PostgreSQL 的 `$$` 引用、MySQL 的 `#` 注释与可执行注释 `/*!...*/`。这些细节决定了一条脚本能否被正确切成独立语句。

**筛选下推**：结果集的 WHERE 与 ORDER BY 会拼接进 SQL 而不是在前端过滤，因此大表上的筛选与排序仍然走数据库索引。

**补全作用域**：补全项不是简单罗列全库对象，而是解析光标所在语句的 `FROM` / `JOIN` 子句，只提供该作用域内可见的表与列。这让候选列表从数百项收敛到十几项。

**AI 的工具循环与只读闸门**：模型不能直接访问数据库。它每轮可以请求调用「列出表」「查看表结构」「执行只读查询」三个工具，由桌面端代为执行并把结果回传，最多 6 轮。查询工具把语句交给会话线程，由语句分类函数把关：只有只读语句才会执行，而且执行前先通过确认框取得同意；写语句在任何执行路径上都到不了连接。模型的回复与工具结果按字符预算裁剪后再作为历史发送。

**ER 图布局**：表按外键关系分层（被引用的表排在左边），同一层内按相邻表的位置排序减少连线交叉。界面上的图和导出的 SVG / PNG 共用同一份行模型，所以导出结果与屏幕一致。

**语言服务**：补全、悬停、诊断与大纲在 Rust 侧按语言服务协议的形状实现（`tessera-languageserver`），文档按 URI 保存、解析结果按版本缓存，打开文档时取一份表结构快照；目录变化后编辑器会重新打开文档，不需要手动刷新。它建立在 `tessera-sqlparse` 的语法树上：光标在 `SELECT` 列表里也能看到语句的 `FROM`（`From` 节点是 `Select` 的兄弟，按祖先链收集时要往下找一层），嵌套子查询与 CTE 按作用域边界分层。输入写到一半、语法树里还没有 `FROM` 时（`SELECT u. FROM users`），补全用词法扫描找 `FROM` / `JOIN` 后面的表引用作为补救。语义诊断只做保守的检查（「别名.列」里的列在表里不存在），避免对 CTE 与子查询别名误报。

**调试协议**：PostgreSQL 的 `pldbgapi` 用三条连接：控制连接创建监听、设断点、单步，目标连接把 `application_name` 设成会话号后执行调用（代理进程靠它认出调试目标），管理连接负责中止与查类型名；单步期间控制连接是阻塞的，不能再往上发语句。单步与等待目标都是阻塞调用，所以整个调试器跑在一条专门的工作线程上；界面的单步命令经通道发给它，中止则从另一条线程用管理连接把目标打断。协议逻辑只依赖「执行一条语句、取回文本行」这一个接口，所以用脚本化的假服务器就能覆盖握手顺序、断点被拒、目标自己跑完、目标报错这些路径。

**界面语言**：语言由 Rust 侧在启动时确定（Windows 下取 `GetUserDefaultUILanguage`，低 10 位为中文即中文，否则英文；设置里的 `language` 可以覆盖）。前端入口先 `await initI18n()`，再动态 `import App`：模块级的文案表（菜单、驱动的类型名）在导入时就会调 `t()`，必须等语言就绪。翻译以中文原文为键，缺译时退回中文；切换语言写入设置后整页重载，组件不订阅语言状态，非 React 渲染的部分（提示、工具提示、原生对话框文案）也不会漏。

## 开发与测试

### 运行测试

```bash
# Rust 单元测试与集成测试（需真实数据库的用例默认忽略）
cargo test --workspace

# 前端纯函数自检（699 项，无需测试框架）
cd crates/tessera-desktop/ui
npm run check
```

`npm run check` 用 esbuild 把 `selfTest.ts` 打包后交给 Node 执行，覆盖语句拆分、补全作用域、片段展开、格式化、代码大纲、导入解析、补全优先级、连接表单逻辑、AI 对话状态、Markdown 解析、ER 图布局等。

### 测试覆盖范围

- 系统密钥存储（DPAPI / Keychain / Secret Service）的存取、账号隔离与旧格式迁移
- SQLite 结构与事务
- 语句拆分（各方言的边界情况）
- 会话 Actor 端到端
- 筛选 / 排序的 SQL 生成
- 四种 SQL 驱动的 ALTER 语句生成、CREATE TABLE、外键 / 唯一 / 触发器、表注释清空
- 搜索：包含 / 前缀、类型筛选、结果上限
- SQLite 触发器定义解析
- ALTER 与筛选的真实 SQLite 回归
- `.ncx` 解析与密码解密
- 连接类型与颜色的默认值、初始化 SQL 的执行时机与失败处理
- 结果存储：分块读取与单个单元格的完整回取
- AI：流式回复与分片工具调用的解析、对话循环（工具结果回传、轮数上限、历史裁剪）、提示词、只读闸门（写语句到不了连接）、确认与取消
- 整库结构：表、主键、外键的汇总与两端不全的外键过滤
- 函数目录与源码：PG 的参数签名、语言、返回类型；正文在定义里的行号偏移
- 调试协议：握手顺序（监听 → 断点 → 等待目标）、断点被拒、目标没碰到断点就结束、目标报错、中止、调试中增删断点；这些路径用脚本化的假服务器覆盖，不需要装了扩展的服务器
- 语言服务：补全（作用域、限定符、表别名、JOIN 过滤、连接条件、按子句的关键字、函数、嵌套子查询、输入写到一半的补救）、悬停、语法与语义诊断、文档符号、跳转到定义、按版本缓存
- 界面语言：系统语言检测与设置覆盖、英文词典的覆盖率与占位符校验
- 前端语句拆分 / 补全作用域 / 片段展开 / 格式化 / 代码大纲 / 导入解析 / 补全优先级 / 危险语句识别 / XML 格式化 / 分组语句 / AI 对话事件 / Markdown / ER 图布局与导出 / 函数参数与调用语句 / 调试事件 / 行号偏移

部分用例需要真实数据库实例。`scripts/` 目录（不入库）里有固定好的
compose 文件，端口与账号同测试代码里的默认值：

```bash
# MySQL 13306 / PostgreSQL 15432 / ClickHouse 18123 与测试实例 18124+18125 /
# Redis 16380 / Redis TLS 16381 / MongoDB 17017，账号见文件头注释
docker compose -f scripts/dev-databases.compose.yml up -d

# 跑真实库用例；连不上时会打印 skipped: ... 并跳过
cargo test -p tessera-drivers --tests

# 要求所有测试库必须可用：缺实例直接失败，避免 CI 假绿
TESSERA_REQUIRE_TEST_DBS=1 cargo test -p tessera-drivers --tests

docker compose -f scripts/dev-databases.compose.yml down -v
```

各驱动仍可用 `TESSERA_TEST_MYSQL=0`、`TESSERA_TEST_CLICKHOUSE=0` 这类变量
单独关闭；端口/主机可用 `TESSERA_TEST_<驱动>_PORT` / `_HOST` 覆盖。

### 代码规模

约 55k 行 Rust（128 个文件）+ 45k 行 TypeScript / TSX 与词典（126 个文件）。

## 已知限制

- 结果集分块拉取；BLOB 的完整内容以十六进制文本传输，体积是原数据的两倍，所以查看器限制在 32 MB 以内，更大的值用「另存为」导出到文件
- 分组统计最多显示 200 个取值，不支持按多个列分组
- 脚本变量只支持 `@set` / `@unset` / `@echo`，不支持 `@include`
- 值查看器只读；网格里的二进制列只显示字节数占位，完整内容要在查看器里打开
- 最近打开的文件与启动时恢复的标签页存在 localStorage 里，同一台机器上的多个实例共用一份
- 强制结束进程（任务管理器结束任务、断电）时关闭保护不生效
- 取消正在执行的语句按驱动区分：PostgreSQL、MySQL、SQLite 可以中断当前正在执行的单条 SQL；ClickHouse、Redis、MongoDB 只能在语句之间取消
- 用户在 SQL 里手写 `BEGIN` / `COMMIT` 时，事务按钮的跟踪状态可能与服务端不同步
- PostgreSQL 使用 `simple_query` 文本协议，所有值按字符串返回
- 输入写到一半时作用域靠词法扫描补救，会把子查询里的表一并收进来，精度低于语法树路径；语义诊断只检查「别名.列」里的列是否存在，不检查表名拼写（CTE 与子查询别名容易误报）
- 格式化是词法级实现，不处理注释对齐与 `CASE` 内部缩进
- SQLite 没有注释元数据，列注释恒为空
- SQLite 的 ALTER 只支持 ADD / DROP COLUMN（修改列与改主键会明确报错）
- 导入文件时不做列映射（按首行列名直接对应目标列），也不支持从文件读取时手工指定编码（自动识别 UTF-8 / GBK）
- 连接迁移只识别 MySQL / MariaDB、PostgreSQL、MongoDB、Redis、SQLite 类型的导出项；Oracle / SQL Server / Snowflake、Redis 哨兵与集群连接会跳过并给出原因
- Redis / MongoDB 的「双击表预览」使用通用 SQL 预览语句，语义有限
- AI 助手只支持 OpenAI 兼容的聊天接口；模型能否正确调用工具取决于所用模型。查询结果发送给模型时会截断过长的单元格
- ER 图一次最多 400 张表；指向自身的外键不画连线；布局是自动的，不能手动新增或删除连线
- 存储过程调试只支持 PostgreSQL + `pldbgapi`，且只能调试 PL/pgSQL 写的函数 / 存储过程；协议没有「步出」；调试会真的执行这次调用，函数里的写操作也会生效；通过 HTTP 隧道的连接不支持调试
- 调试时变量面板显示的是最里层那一帧；调用栈可以看，但还不能切换帧（`pldbg_select_frame` 未接入）
- 英文界面覆盖全部前端文案；数据库 / 驱动返回的错误详情（连接失败原因、SQL 报错原文）仍是服务端原文，尚未翻译
- 密码存储在三个平台都有实现；macOS/Linux 的安装包与钥匙串授权仍需在对应宿主机验证（当前主要支持 Windows）

## 参与贡献

欢迎提 Issue 与 PR。提交前请确保：

```bash
cargo test --workspace
cd crates/tessera-desktop/ui && npm run check
```

两者都通过。

## License

[Apache License 2.0](LICENSE)，允许商用、修改、分发，并附带专利授权。

```
Copyright 2026 leekari

Licensed under the Apache License, Version 2.0 (the "License");
you may not use this file except in compliance with the License.
You may obtain a copy of the License at

    http://www.apache.org/licenses/LICENSE-2.0

Unless required by applicable law or agreed to in writing, software
distributed under the License is distributed on an "AS IS" BASIS,
WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
See the License for the specific language governing permissions and
limitations under the License.
```