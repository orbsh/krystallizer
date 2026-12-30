# SEAM — 消费者操作与 k10r 接口的对应

> **语言：** [English](SEAM.md)（主文档）· [中文](SEAM.zh-CN.md)

这页是什么：**清单**。哪个门被敲、那个门在 k10r 内部对应什么、门是否已
经存在。每个门背后的设计在各 ADR（`docs/adr/`）；schema 在
`docs/MODELING.md`；本页只陈述对应关系，好让任何一侧的改动都有一个地方
可看。

今天只有一个消费者：**gravity**（turn executor）。它的操作列在下面；第
二个消费者（记忆主导的程序、没有 turn 循环的 agent）的加入方式是加一
节，不是加一套机制。

## 1. k10r 的门（已实现的形态）

路由声明在 `crates/mem-server/src/lib.rs`（router 块）；原语在
`crates/mem-core/src/`。

**门是怎么被打开的。** `crates/mem-server` 是一个库，所以有人托管 router 门就存在；
托管形态是二进制 **`krystallizer`**（`crates/mem-server/src/main.rs`，该 crate 清单里的
`[[bin]]`，按项目命名，于是进程管理器显示的是项目名而不是 crate 名）：

```
krystallizer [--config <path>] [--addr <ip:port>]     # 默认 127.0.0.1:7760
```

服务的参数是**一个**文件 `krystallizer.kdl`：默认读「二进制所在目录」里的那一份，
`--config` 可以另指。部署时二进制和配置文件一起交付，于是监管者的命令行不承载任何策略。
文件里装的是：`storage.data-dir`（库目录，允许 `$HOME`）、`embedding` 引擎
（进程内内置模型 `mode "local"`，或 OpenAI 形状的嵌入服务 `mode "remote"`；都以
启动时挂上并**被证明**，缺工件或连不上服务即启动失败，而不是写入空向量）、
`compression` 的数值、以及 `logs` 的上限。只留两个参数，因为它们都不是策略：读哪份
配置、门在哪听。配置缺失是启动失败并且会指名它在找的文件——绝不回退：一个在「启动时
所在目录」里自己建库的服务，下次换个目录启动就丢数据。打印的是**实际绑定**的地址，所以
`--addr 127.0.0.1:0`（让 OS 挑端口）仍然能告诉监管者去哪找。

**门分两类，不可互换。**

- **核心 API**——消费方的操作真正跑在它上面：循环的上下文读与追加、记忆答案、
  身份精确入口、调用方上报的计数、code 存储。这一类的**形状就是契约**：改动是
  ADR 级别的决定；消费方的一轮只能走这一类。
- **分析 API**——只读的检视面，给审计、可视化、调试用：原始图、单独一步落点、
  一跳、无路由的核心读原语。它**次一等**：形状可以随分析需要改，永远不进模型的
  工具清单，消费方的一轮里任何东西都不许依赖它。

这条线存在的理由：内部结构可以**出现在核心结果里**当句柄（node id、edge id、
community id），但**维护**那个结构从来不是消费方的活儿。所以「请消费方去列出、
拉取、修补、回写 k10r 自己的索引」的门既不属于核心也不属于分析——它是设计错误；
曾经待在这里的那四扇固化门就是它（2026-10-20 撤除）。

### 1a. 核心 API——`/channels`、`/members`、`/memories`、`/tasks`、`/code`、`/runs`

| 门（HTTP） | mem-core 原语 | 表（ns） | 状态 |
|---|---|---|---|
| `POST /channels/{c}/messages` | `ChannelStore::append` | messages (33) | 已落 |
| `GET /channels/{c}/messages` | `ChannelStore::history`——**人的视图**（ADR-0009 §4）：按日志序给每一条，带归属名，没有 checkpoint、没有摘要、没有合并 | messages (33) + members (42) | 已落（2026-10-20） |
| `GET /channels/{c}/members/{m}/session?format=&ts_ms=&scope=&q=` | `channel::fetch_full` + `view::assemble`（头部 → 压缩点 → 增量）+ `render::render_head`；读取时跑 `compress::evaluate`，判词随 `tails: [{name, prompt, from_*, to_*}]` 出行（ADR-0017 的操作表）——引擎先在那个切分点上开出「正在压」的节点（空摘要 = 标记，DTO 的 `compressing` 据此为真；标记带着存储侧的时钟，超过一个 prompt cache 生命周期就不再占住这一段，DTO 也据此报 false）；该节点的 `suggested_*`（那一趟本会选择的切点）也随同一个 DTO 出行；`note_read` 盖的是**这个成员**的游标（缓存钟量它；单人+agent 没有行时就是日志最后一条）；`scope` 指定**头部与 `owed`** 从哪份记忆读——而且它是**行上的**（`ChannelRow::scope`），不是调用方的：指名另一个语料的查询被拒（400），而不是被服务，因为一个频道从两份语料作答正是这一列要消掉的错。这一列出现之前写的行（scope 0）仍沿用查询里的数字，由 `POST /channels/backfill?scope=` 补写。`q` 是用户的**发言**（ADR-0031 §6）：给了它，`view::background` 拿这句话在图里召回一次，结果就是 DTO 的 `background` 块——着陆 → 着陆的社区，形状与召回门相同（文本格式给 `text`，`struct` 给 `facts`；读取没带发言或没有着陆时为 `null`），受 `RECALL_BUDGET` 限；读取带了 `ts_ms` 时，展示出来的事实计作读 | messages (33) + checkpoints (34) + cursors (39，多方) + 头部的那些事实 (36/37) | 已落（视图形状 2026-10-20；压缩判词 2026-10-20；发言触发的背景 2026-12-30） |
| `POST /channels/{c}/members/{m}/checkpoint` | `ChannelStore::complete_checkpoint`——正文是摘要，外加可选的那一趟本会选择的切点（`suggested_ts` + `suggested_sub`）；填进 k10r 开出的那一行，切点对这一段的校验在门里（没有开着的行 = 400；切点落在段外 = 400） | checkpoints (34) | 已落（2026-10-20；两份产物 2026-10-26） |
| `POST /channels/{c}` / `GET /channels/{c}` | `ChannelStore::put_channel`（正文 `{app_id, scene, created_ms, solo?, scope?, subject_kind?, subject_id?, closed_ms?}`；按 id 幂等，调用方没说的字段保留行上的原值——`created_ms` 例外，它永不移动）/ `ChannelStore::channel`（那一行，不存在 = 404） | channels (45) | 已落（2026-11-04；语料+主体 2026-12-01） |
| `POST /channels/{c}/close` | `ChannelStore::close_channel`（正文 `{ts_ms?}`；只写一次——第二次关闭返回已存的时刻；没人开过的频道 = 404） | channels (45) | 已落（2026-12-01） |
| `POST /channels/backfill?scope=` | `ChannelStore::backfill_channel_scopes`（把语料补写进这一列出现之前写的行；答 `{stamped}`） | channels (45) | 已落（2026-12-01） |
| `GET /channels?app=&solo=&subject=` | `ChannelStore::channels_of_app`（按行上的 `app_id` 等值）、`channels()`（扫描）、或 `channels_of_subject`（`by_subject` 面：「哪个频道是关于这个任务/人/团队的」）——同一个列表形状，`solo` 在其上过滤 | channels (45) | 已落（2026-11-04；主体探针 2026-12-01） |
| `POST /channels/{c}/members` / `GET /channels/{c}/members` | `ChannelStore::join`（身份行 + 关系行，一个批）/ `ChannelStore::members`（`memberships` 上的前缀扫描） | members (42) + memberships (46) | 已落（2026-11-04） |
| `GET /members/{m}/channels?app=&solo=` | `ChannelStore::channels_of(member)`——`by_member` 前导面，再按频道行自己的过滤 | memberships (46) + channels (45) | 已落（2026-11-04） |
| `GET /members?name=` / `GET /members/{m}` | `ChannelStore::members_named`（精确匹配；不带 name = `all_members`）/ `ChannelStore::member`（未知 id = 404） | members (42) | 已落（2026-11-04） |
| `POST /teams` / `GET /teams` / `GET /teams/{id}` | `ChannelStore::put_team`（正文 `{display_name?, team_id?, created_ms?}`；再登记一次即改名，首个时钟不动）/ `teams`（目录）/ `team`（不存在 = 404） | teams (48) | 已落（2026-12-01）——只有身份：谁在团队里是普通事实，不是门 |
| `GET /runs/{scope}` / `GET /runs/{scope}/{id}` / `PUT /runs/{scope}/{id}` | `GraphStore::runs_of`（该 scope 的 run 摘要）/ `run`（快照 + 它的 revision）/ `put_run_if`（不透明字节，按调用方上次读到的 revision 条件写） | runs (47) | 已落（2026-11） |
| `POST /memories/{scope}?by=&vis=` | 对数组的**每个元素**调 `GraphStore::ingest_as`（元素就是 8 元组；`scope` 走路径）。`by` 是说话人（nil = 部署自己），`vis` 是 `open`（默认）或 `private`，整批只声明一次——说话人是**请求**的属性，像 checkpoint 的 `ts_ms`，所以元组保持 8 槽。不是 uuid 的值、或两个词之外的可见性 = 400 并点名该值。2026-10-22 改多条：畸形元素答 `refused` 并带核心自己的原因，同批其他条目照常落地；只有 body 不是数组才是 400。2026-12-01：这一门分三段——`missing_embeddings`（持锁）、不持锁跑模型、`ingest_prepared_as`（持锁）——所以一个新名字很多的批次不会把存储锁在整段前向上 | 实体（36）+ 事实（37） | 已落（2026-10-17），多条（2026-10-22），三段（2026-12-01），说话人（2026-12-01） |
| `POST /memories/{scope}/recall`（body：`{q, k, ts_ms, format}` 的数组） | 逐查询调 `GraphStore::recall`（落点 → 着陆到的**社区**的桶 → 一种表示：渲染好的带 id 文本，或 `format=struct` 时只给数据；按权重排序、受 `budget` 封顶；无 engine = 空答案） | 实体（36）+ 事实（37） | 已落（2026-10-20） |
| `POST /memories/{scope}/merge`（body：`{loser, survivor}`） | `GraphStore::merge`——整个折叠是**一个批**：okm 的 `replace_fragment_into` 把边编码进去（连同 payload 重指；两端都在折叠内的边变成自环并消亡；落到同一头的两条边塌成既有那条的 payload），然后 loser 的实体行与向量行进同一个批，一次 `commit_batch` 落地（2026-12-01——两次提交曾留下「行比边活得久」的窗口）。答案报 `repointed` / `collapsed` / `absorbed`，因为吞掉四条重复断言的 merge 不是调用方要的那个 merge | entities (36) + facts (37) + node_vectors (43) | 已落 2026-11-18；一个批 2026-12-01 |
| `POST /memories/{scope}/split`（body：`{node, name, kind, moving: [key_hex]}`） | `GraphStore::split`——okm 的 `repoint`：由调用方**点名**哪些边换手（那是判断，留在提出拆分的人手里）；新实体的行（连同它的 sheet 与向量）和图改动**一个批**落地，所以循环中途拒掉什么都不留。命名不到事实的 hex = 400；不触碰该节点的边、或会重复既有头的边，由核心拒绝 | 实体（36）+ 事实（37） | 已落 2026-11-18；一个批 2026-12-01 |
| `GET /memories/{scope}/entities/{name}` | `GraphStore::entity_by_name`（名/别名精确入口；未知名字 404） | 实体（36） | 已落（2026-10-17） |
| `POST /memories/{scope}/edges/{id}/touch`（正文 `{ts_ms, gesture?}`） | `GraphStore::touch`——手势词在 `Touch` 旁映射（`mem_core::Gesture`）：`stay` = 一次读，`cite` = 一次 consult（与调用方上报的工具 consult 同一个计数器；不带手势时保持这种 consult 形式）；计数加一、权重重折；不认识的词 400（修正是一次图写，不是手势）；未知边或别的 scope 404 | facts (37) | 已落（2026-10-19）；手势 2026-12-30 |
| `POST /code/{scope}` | `GraphStore::put_code`（顶点 + 边表）；带 `code_id` 时走 `put_code_revision` | code (35) + entity (36) | 已落（ADR-0023；改版 2026-10-31） |
| `GET /code` | ——2026-10-20 撤除（从来没有客户端读它；gravity 读的是 `GET /code/{id}`） | code (35) | 已不存在 |
| `GET /export` | **一个** `tar.zst`（ADR-0013 §2）：每张表 `<table>/data/<table>.parquet` 旁带 Delta 日志，根上 `catalog.parquet`。在同一趟锁里建在临时目录，**完整**才发；`Content-Disposition: krystallizer-backup-<ts>.tar.zst`。元数据里的路径是表相对的，文件搬走之后仍可读 | 全部表 | 2026-10-22 已落 |
| `POST /import` | 同一个包裹原路回来，按 catalog 顺序走活写契约恢复（按 key 并、不删），事后再从库里重算所有签发者；答每表行数 | 全部表 | 2026-10-22 已落 |
| `GET /export/{table}` | 按**表名**把一张表导成 Parquet（okm 的桥按行声明生成列；声明字段 + 承载动态段的 `variant` 列；`Content-Disposition: <table>.parquet`）。边按 okm `Graph` 的边表导出：`(src_table, src_pkey, dst_table, dst_pkey, predicate)` + 声明字段 + props variant。`log__reduces` / `code__reduces` 是派生 reduce 表。404 = 没有这个表名（指向 catalog），空表 200 加空文件 | 全部表 | 2026-10-21 已落 |
| `GET /code/{scope}/{id}` | `GraphStore::code`——**当前版本** `(rev, row)`，含 source | code (35) | 已落 |
| `GET /code/{scope}/{id}/{rev}` | `GraphStore::code_at`——指定版本（审核读） | code (35) | 已落 |
| `POST /code/{scope}/{id}/touch` | `GraphStore::touch_code`——一条调用记录（`attempt` / `success`），记在顶点的计数上 | entity (36) | 2026-10-31 落地 |

已从这一类撤除（2026-10-19，随 flat 记忆）：`POST /memory`、
`GET /memory/{user_id}/search?q=`、以及 `MemoryStore::forget` / `list` /
`stats`——载体是事实图（ADR-0001）。

已声明、尚无门（核心侧，后续阶段）：初始化记忆装配（随会话投影的头部到达，
ADR-0001/0008）、任务顶点 + `task_links` 边与任务实例态（第三个接口面，
ADR-0001；gravity ADR-0003 §3/§4）。

**内部诊断没有门。** 结构化日志（ns 41，ADR-0011）由 k10r 自己写，只能通过将来
analysis 类的门读；它永不在消费者的回合路径上，也永不作为工具出现。

### 1b. 分析 API——`/graph`

**下面每一个以事实作答的门都接受 `?viewer=<成员 uuid>`**（2026-12-01）。缺省是**部署**——scope 的运营者，看得到它持有的一切，所以既有调用方的行为一字不变。给了就是某一个成员，只适用那一条规则：开放的事实在 scope 内可见，`vis = 0` 的私人事实只有作者与部署可见。看不见的事实答**缺席**（具名事实 404，列表里不出现），绝不答拒绝——「这里有你不能读的东西」本身就是泄露。落点上的 `?viewer=` 还决定**什么可以落点**：读者看不见其任何一条事实的节点，根本不作为落点。这一层过滤里没有组织、没有层级：scope 就是组织，所以外部对端靠「没有这个 scope」隔离。

| 门（HTTP） | mem-core 原语 | 表（ns） | 状态 |
|---|---|---|---|
| `GET /graph/{scope}?viewer=` | `GraphStore::scope_entities` + `scope_facts`（一个 scope 作为节点 + 连边——渲染方的批量读；节点带 `community_id`） | 实体（36）+ 事实（37） | 已落（2026-10-17） |
| `POST /graph/{scope}/search?viewer=`（body：`{q, k}` 的数组） | `GraphStore::retrieve`（**只有落点**：节点向量、内积、0.35 地板；无 engine = 200 + `[]`）——`recall` 回答之前做的那一步；读者看不见其任何事实的节点不落点 | 实体（36） | 已落（2026-10-19）；读者（2026-12-01） |
| `GET /graph/{scope}/entities/{node_id}/edges?viewer=` | `GraphStore::out_facts`（一跳，两端都已解析）——检视用；调用方要自己组更深的走法也从这里起步 | 事实（37）+ 实体（36） | 已落（2026-10-17）；读者（2026-12-01） |
| `GET /graph/{scope}/entities/{node_id}/anchored` | `GraphStore::anchored`——实体锚定入口（PLAN 4b）：先给碰这个节点的边，再接它的 `community_id` 切片，权重降序；未知节点 404 | 实体（36）+ 事实（37） | 已落（2026-10-20） |
| `GET /graph/{scope}/timeline?k=&viewer=` | `GraphStore::timeline`——时间入口：该 scope 的事实按 `since` 排，最新在前，走 `by_since` 面（该面不带 scope：别的 scope 的键跳过） | 事实（37） | 已落（2026-10-20） |
| `GET /graph/{scope}/trail?since=&until=&k=&viewer=` | `mem_core::trail::trail`——一个 scope 的操作沿时间排开（ADR-0031 §5）：行上 scope 指向本 scope 的频道的 channel log `record`、每条事实在其 `since` 上的 `assert`（计数器按现态带上）与环上的 `access`（秒级，不记 kind）；时间升序，同一毫秒内 record → assert → access；`since` 含、`until` 不含；`k` 留窗口内最新 N 条（默认 200）；viewer 过滤事实 | messages（33）+ channels（45）+ facts（37） | 已落 2026-12-30 |
| `GET /graph/{scope}/chain?from=&kind=&hops=` | `GraphStore::chain`——因果入口：沿一个具名谓词逐跳，防环、有界；每行的 `depth` 就是行走的顺序 | 事实（37）+ 实体（36） | 已落（2026-10-20） |
| `GET /graph/{scope}/facts/{edge_id}` | `GraphStore::fact_in_scope`——**确定性**读：写返回的那个 `edge_id` 直接读回来，没有查询、没有向量；scope 与边自身的端点核对，所以别的 scope 的 id 是 404（这正是参考链接的地址）。答案带断言的 `by`（`null` = 部署自己）与 `vis`（`1` 开放 / `0` 私人）——规则若读不到它的输入，就还不算规则 | 事实（37） | 已落（2026-10-20）；说话人（2026-12-01） |
| `DELETE /graph/{scope}/facts/{edge_id}` | `GraphStore::withdraw`（okm 的 `unlink`：行与全部派生面条目在**一个**批里删净；204，或 id 在本 scope 不存在时 404） | 事实（37） | 已落（2026-10-20） |
| — 无路由 | `entity` / `entity_props` / `fact` / `fact_props` / `typed_out`（核心其余**读**原语） | 事实图（36/37） | core 已落、无路由——审计读 |
| `GET /graph/{scope}/top?k=` | `GraphStore::top_by_weight`（该 scope 最重的事实，权重降序、同权重按 edge id；排序来自声明过的 `by_weight` 面——ADR-0005 的 `W:{weight}:{edge_id}`，每次写都维护——**结果**由 `k` 截断） | 事实（37） | 已落（2026-10-20；走 `by_scope_weight` 面：O(k 行) + O(scope 键)；惰性键扫描仍欠在 okm-core） |

in-process 不是第二道门：`InProcessSurface` 在调用方进程内链接同一批原
语（同机部署细节）；HTTP 是唯一的跨进程形态（ADR-0007 as revised）。

**事实类载荷里的端点是"一对"，不是一个 id（ADR-0014）。** `node_id` 是实体的 id，
当那一端是**用户节点**时为 `null`；此时 `user: [channel, member]` 点名那个人，`name`
是身份行上的显示名。按 `node_id` 取值的消费方（可视化门的 `links[].source` /
`target`）必须接受这个 null：身份不带 scope，所以没有实体 id 可报。

## 2. gravity 的操作 → 各自走的门

这张表里的每个操作都走**核心**门（§1a）；分析类（§1b）在消费方的一轮里
一个都不出现。

| gravity 操作 | gravity 侧名称 | 门 | mem-core 原语 | 状态 |
|---|---|---|---|---|
| 轮首取投影（头部是 k10r 渲染的文本，格式由 gravity 配置给出；`struct` 被拒），外加以发言为查询的背景（ADR-0031 §6） | `MemorySurface::fetch_session` | `GET /channels/{c}/members/{m}/session?format=&q=` | `ChannelStore::fetch_full` + `render::render_head` + `view::background`（`q` 给了用户发言时） | 已落；签名不随指针裁决变动——读取是**那个成员**发出的动作（盖它的游标，答案也是它的投影）。gravity 用 `q` 传发言，把 `background` 块放在用户发言之前，并把它写成轮次的第一行（role system、kind BACKGROUND）、收尾保留清单里带上它；`recall_memory` 仍留给轮次中的后续追问（2026-12-30） |
| 轮次开启 / 追加 / 收尾——轮次号由存储在**第一次写入**时发（写的就是开启这一轮的那一行，即用户那句话），后续每一行都在这个号下写，轮次以一条 `kind = FINAL` 记录收尾、点明保留的**记录**，其余由存储收敛（ADR-0024） | `ChannelStore::append_opening` / `append` / `close_turn` | `POST /channels/{c}/messages`（不带 `turn_id` = 开启，带 = 追加）、`POST /channels/{c}/turns/{t}/close` | `MessageKey`、`kind::FINAL`、`Collection::purge` | 已落 |
| 压缩落地（摘要 + 它本会选择的切点） | gravity 的尾分支（`compress`） | `POST /channels/{c}/members/{m}/checkpoint` | `ChannelStore::complete_checkpoint` | 2026-10-26 两侧都落（ADR-0017） |
| 任务进度（一步一 task 行；读随轮首投影，完成在执行点写） | ADR-0003 §3/§4 | 读侧随 `GET /channels/{c}/members/{m}/session`；任务门是 `POST /tasks/{scope}`（正文可给 `task_id`，uuid7；答案带回它）、`POST /tasks/{scope}/{id}/move`、`GET /tasks/{scope}?state=`——每个 task 行都带自己的 `task_id`，那是它在 node id 之外的身份 | 任务顶点 + `task_links` 边，与事实同图；状态单在 ns 44 | 2026-10-27 落地（ADR-0021）；身份 2026-12-01 |
| `recall_memory`——长期事实 | 工具面（2026-10-26 落地，gravity ADR-0004） | `POST /memories/{scope}/recall`（落点 + 着陆到的社区，已渲染）与 `GET /memories/{scope}/entities/{name}`（精确入口） | `GraphStore::recall` / `entity_by_name` | 图的门已落（2026-10-20）；工具面 2026-10-26 落地（gravity ADR-0004） |
| `commit_memory`——写事实 | 工具面 | `POST /memories/{scope}` | `GraphStore::ingest(fact)` | 门已落（2026-10-17）；工具本身 2026-10-26 落地（gravity ADR-0004） |
| `resolve_skills`——可选 skills 列表 | 工具面（2026-10-26 落地，gravity ADR-0004） | `POST /skills/{scope}/resolve`（ADR-0015） | `GraphStore::resolve_skills`——检索后只留 `skill` 这个 kind，退回 `by_kind` 面扫描 | 2026-10-26 落地；它列出的节点是 ADR-0015 的，怎么走是 gravity 的 |
| `invoke_skill`——它要走的那一行 skill | 工具面 | `GET /skills/{scope}/{node_id}` | `GraphStore::skill` | 2026-10-26 落地 |
| `write_code`——交付脚本或改版 | 工具面 | `POST /code/{scope}`（`{language, source, description?, parameters?, code_id?}`） | `GraphStore::put_code` / `put_code_revision` | 2026-10-31 落地 |
| `invoke_skill`——那一步的 code 行 | 工具面 | `GET /code/{scope}/{id}`（当前版本） | `GraphStore::code` | 已落 |
| `invoke_skill`——调用本身 | 一步的脚本在 mount 上跑 | **不走 k10r**（见 §3） | — | 2026-10-26 落地（gravity `invoke_skill`：一次一步，`ctx.invoke` 打到该语言的 mount） |
| skill 提议——给一次走出的组合计数 | gravity 走到组合的那一刻（ADR-0016，同日修订） | `POST /skills/{scope}/propose` | `GraphStore::propose`（kind `skill_proposal`，计数是一个 prop） | 2026-10-26 落地；解析器永远看不到它——草稿不是候选；走路长大了才上报，所以重试不会数两遍 |
| skill 提议——复审队列 | 不是 gravity 的：这是**人**的门（今天用 curl） | `GET /skills/{scope}/proposals?min_count=N` | `GraphStore::proposals` | 2026-10-26 落地；面向人的动词仍欠（ADR-0016 后果段） |
| skill 声明——模型把一段做法写下来 | gravity `create_skill`（ADR-0004 的第五条工具） | `POST /skills/{scope}` | `GraphStore::put_skill`（kind `skill`，以 `name` 幂等；步形三部分以 JSON TEXT 到达） | 2026-10-26 落地（k10r ADR-0018） |
| skill 调用——给这次调用计数 | gravity `invoke_skill`（调用前记 attempt，返回后记 success） | `POST /skills/{scope}/{node_id}/touch` | `GraphStore::touch_skill`（2026-10-27 修订起是节点行上的声明字段——`invoke_calls` / `invoke_ok` / `last_invoked`，不再 merge 进段） | 2026-10-26 落地（ADR-0018）；尽力而为——是回执，不是前提 |
| 任务——开单 | gravity `open_task` | `POST /tasks/{scope}`（`{name, next?, state?, finishes_on?, ts_ms?}`；`finishes_on` 写 `finishes_on` 边，绑到关掉它的 code 行） | `GraphStore::open_task`（kind `task` 顶点 + ns 44 任务单 + 每个 code id 一条事实） | 2026-10-27 落地（ADR-0021），2026-10-31 加绑定（ADR-0023） |
| 任务——迁移（状态 / 下一步） | gravity `move_task` | `POST /tasks/{scope}/{id}/move`（`{id}` = 任务的 uuid；身份出现之前的行按 node id 应答）（`{state?, next?, ts_ms?}`；缺席即不动） | `GraphStore::set_task_state`（只写任务单那一行；顶点不动） | 2026-10-27 落地（ADR-0021）；uuid 门 2026-12-01 |
| 任务——什么还开着 | gravity `list_tasks`，以及 turn 开头那段提示词 | `GET /tasks/{scope}?state=open` | `GraphStore::list_tasks`（任务单的 `by_state` 面；不给状态就是 kind 扫描） | 2026-10-27 落地（ADR-0021） |
| 任务——依赖 / 父子 / 标签 / 引用 | gravity `commit_memory`（没有任务专用工具） | `POST /memories/{scope}`，类型写 `task` | `GraphStore::ingest`——普通的连边路径 | 2026-10-27 落地（ADR-0021：一张图，一套边词汇） |
| skill 晋升——人声明「提议所建议的那个 skill」 | 只有人 | `POST /skills/{scope}/{node_id}/promote` | `GraphStore::promote`（把 `steps` 拷进真 skill，并记录 `promoted_to`） | 2026-10-26 落地 |
| 初始化记忆（人设 / 风格） | 调用方无操作：它随投影到达 | — | 装配是 k10r 内部细节（从用户节点出发遍历，注入上下文头部） | 已声明（ADR-0001） |

## 3. 不属于 k10r 门的部分

执行从不落到 k10r。`invoke_skill` 通过框架里受管控的调用派发——
`invoke(mount_type, session_key, "execute", {"code": <source>, "args":
<model args>})`——到 **effector 节点 mount**；脚本是在上一步从 k10r 取出来
的（`GET /code/{scope}/{id}`），作为调用参数随行。mount 注册面在 prism
（`crates/prism/src/mounts.rs`）。所以两个族在边缘处分道：记忆族（以及技
能族的**解析**）是打到 k10r 的调用，技能族的**执行**是打到节点的调用。
k10r 的任何路由都不会成为 LLM 的工具目标，k10r 也从不回调——它不持有策
略，也不是 actor（ADR-0007）。

## 4. 让这张表读得通的几条不变量

- **追加优先是**图**的规则；会话日志只追加**（ADR-0002）：凡
  承载知识或数据的表（节点/边行、权重、派生项、code 行）默认追加——无读改
  写竞态、可重放、坏派生只是一次重试——并在「禁令比更新本身更贵」的地方允许
  修改。日志不是笼统的例外：ADR-0024 让一轮的行随跑随写、在轮次收尾时清掉冗余
  行，删除集合被一个已经结束的轮次界住，未完成的轮次是 OPEN、投影跳过。压缩点住在
  自己的表里，是指向某一条记录的 `(turn_id, ts_ms, sub)` 指针。
- **调用方持时钟。** `ts_ms` / `sub` 随请求走；服务端从不分配
  （ADR-0008 §3）。任何新门都带同一条规则。
- **一库两 keyspace，按写形态分**（每进程一个、一把锁）：`channel`
  （ns 33/34/39/41/42/45/46——日志以及它旁边的身份/关系表，自带 LSM 树，压缩不拖别的表）
  与 `memory`（ns 35/36/37/43/44/47——code、图及其副表；32 是已撤的 flat 记忆；38 已撤）。
  新表加入它写形态所属的那个 keyspace；批不跨 keyspace。
- **gravity 自己讲 mem-server 的 wire，而且是两处**：`HttpSurface`
  （`crates/core/src/surface.rs`）与 booth 的 turn guest
  （`crates/booth/src/bin/turn.rs`，自己拼同样的 URL）——一份契约、两个调
  用点，靠手工保持一致。
- **计数归 k10r，动作归 gravity**：`tool_invoke_count` 走权重系统
  （ADR-0005，Phase 5），而每个工具的快/幂等 vs 触人/外部性质是在 gravity
  侧注册时声明的（gravity Phase 2.5）。
- **失败是值**，不是撕裂的写：失败的一轮不写收尾记录，于是它写下的行是 **OPEN**，
  投影跳过它们（ADR-0024）；每道门要么以一次完整的交流被调用，要么完全不动。

## 5. 保持这页为真

- 新门在**落地同一批**登记在此（路由 + 原语 + ns + 状态，**以及它的类别**——
  核心 §1a 还是分析 §1b），通常与它的 PLAN 子步、ADR 正文一起。类别说不清的
  门，就是还没到能落地的时候。
- 门的状态只能凭证据移动：走真实服务的集成测试，或锁住原语的核心测试。
- 设计问题不住在这里。一句话若需要论证，它属于 ADR，本页只指过去。