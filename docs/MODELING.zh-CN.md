# Krystallizer 数据建模

memory core 的 schema 集中一处：现有哪些表、key 与 row 形态、声明了
哪些访问方法。OKM 通用建模规则（四层、访问方法纪律、键尾规则）不在
此重复——见 okm 的
[MODELING.zh-CN.md](https://github.com/orbsh/okm/blob/main/docs/MODELING.zh-CN.md)，同样对本仓
规范生效。每张表背后的设计决策见各 ADR。

> **Languages:** [English](MODELING.md) · [中文](MODELING.zh-CN.md)（主文档）

## 表

一个实体类 = 一个 ns（OKM 规则）。现状：

| ns  | 实体              | 状态                     | ADR      |
|-----|-------------------|--------------------------|----------|
| 33  | Channel 消息日志   | 已实现（最小切片，2026-10-09；轮次轴已落） | ADR-0008, ADR-0024 |
| 34  | Checkpoint（channel 的指针 → 摘要 + 冻结的头部 edge id；指针带轮次，ADR-0024）| 已实现（最小切片，2026-10-09；轮次轴已落） | ADR-0008, ADR-0024 |
| 35  | Code（交付的脚本；单子键 `[scope][code_id][rev]`） | 已实现（bring-up 切片，2026-10-15；修订 2026-10-31） | gravity ADR-0001/0003, ADR-0023 |
| 36  | 实体（事实图），含 skill（`kind = skill`）、task（`kind = task`）与 code 顶点（`kind = code`） | 已实现（2026-10-17；skill 2026-10-26；task 2026-10-27；code 顶点 2026-10-31） | ADR-0010、ADR-0015、ADR-0021、ADR-0023 |
| 37  | 事实（事实图边）   | 已实现（2026-10-17）      | ADR-0010 |
| —   | 社区序号（ns 38） | 已撤除（2026-11）：社区是 okm 的顶点簇，编号由 store 分配，k10r 不再持有发号器 | ADR-0010, okm ADR-0066/0068 |
| 39  | 读游标（channel 的指针；仅多方） | 已实现（2026-10-20） | ADR-0008 §2 |
| 41  | 结构化日志（诊断用；内部，无门） | 已实装（2026-10-20） | ADR-0011 |
| 42  | Members（身份层：显示名 + 人或 agent；仅按成员 id 成键），兼作图的用户节点集合 | 已实现（2026-10-20；身份全局化 2026-11-04） | ADR-0009 §1, ADR-0014, ADR-0025 |
| 43  | 节点向量（嵌入向量搬进自己的表；同一个 `EntityKey`） | 已实现（2026-10-26） | ADR-0019, ADR-0003 |
| 44  | 任务单（`kind = task` 节点的状态与下一步；同一个 `EntityKey`） | 已实现（2026-10-27） | ADR-0021 |
| 45  | Channels（频道即一行：`app_id`、`scene`、`solo`、`created_ms`、`scope`、`subject_kind`/`subject_id`、`closed_ms`；`by_app`/`by_solo`/`by_subject` 三张面） | 已实现（2026-11-04；语料+主体+关闭 2026-12-01） | ADR-0025 |
| 46  | Memberships（`member → channel`，带 `nickname` 与 `by_member`） | 已实现（2026-11-04） | ADR-0025 |
| 47  | Run 快照（引擎自己序列化的状态，对 k10r 不透明；键 `[scope][run_id]`） | 已实现（2026-11） | gravity ADR-0011 §7 |
| 48  | Teams（成员身份之外的一种身份：`display_name` + `created_ms`，按 team id 成键；谁在其中是普通事实） | 已实现（2026-12-01，仅身份） | ADR-0025（身份规矩） |
| —   | 初始化记忆（人设 / 风格） | 已声明（ADR-0001） | ADR-0001 |

图的读侧（LPA、分箱、社区的渲染）已随之落地（2026-10-19/20）；
scope 级 Top-K 需要的 `[scope][weight][edge_id]` 投影表随需要它的读路径落地。
标 `已撤除` 的行是从前的表、号不再复用；标 `已声明` 的行是 ADR 承诺，非运行代码。
曾在 ns 43 计划的 `apps` 表已撤除：`app_id` 是 `channels` 行上的过滤值，
ns 43 是 `node_vectors` 的地址（ADR-0025）。

## 记忆种类（谁发起）

三种，按谁驱动分（ADR-0001）；命名是 被动 / 主动，
短期 / 长期 作内容时程的定语：

- **被动（短期）**——当前上下文：channel 日志（ns 33）+ 它的 checkpoint
  （ns 34：指向日志的指针 + 那一段的摘要）。循环自己取、自己追加，从不作为工具。
- **主动（长期）**——不在上下文里的事实，以**工具**形式到达，任何 agent 都能
  用。载体是事实图（ns 36/42/37）。原始对话不归这一类：channel 日志（ns 33）已经
  收了每一条消息。
- **初始化（人设 / 风格）**——图派生：从用户节点（成员节点，ns 42）出发遍历组装，投到
  投影头部。尚未分配 ns。

## 访问方法清单

okm 的纪律：查询只走声明过的路径——没有通用全表扫描的查询面。本仓的清单按形态分
三类，每条都写明它是哪一类：

- **点读**：`get`（主键）。
- **具名面**：声明的访问方法（前缀扫 / 区间扫 / 覆盖扫；等值匹配用 `scan_exact`）。
- **声明的退化路径**：全表扫描或表内过滤。它合法，但必须在清单里登记形态、前提与
  上限；前提失效（规模过界或成为热路径）时提升为具名面——声明即注册，加一条索引，
  而不是改调用点。

现状：

- Channel 消息（ns 33）：**具名面**——`[channel_id][ts_ms][sub]` 前缀扫描：回放、
  increment、max-gap 读都是一次前缀扫描，且区间就落在主表自己的排序段上（顺序扫、
  无回表），见 ADR-0008 §3。ADR-0024 把**轮次**插在 channel 与时间之间：
  这个面仍是每轮一次前缀扫描，但「整个频道按时间序」变成轮次段的归并。checkpoint
  （ns 34）按**键序读**——`[channel_id][ts_ms][sub]`，
  最新 = 一次前缀区间扫描的最后一个键，所以「最近一次压缩」不需要排序；ns 40
  （已撤除的决策日志）空出。
- Code（ns 35 的边表 + ns 36 的 `code` 顶点）：`code(scope, code_id)` 是**点读**；
  顶点让事实够得着这一行（`task --finishes_on--> code`，ADR-0023），边表装载荷。
- Fact graph：OKM 节点 collection（entities）+ 边 collection（facts）带声明面，
  见 ADR-0010 §1——不是 `edge:{src}:{label}:{dst}` 那种键布局（`EdgeTable` 是
  旧名：上面那层是 `Graph<S, E: GraphEncode>` + `NodeRef` + 谓词词汇表，okm
  ADR-0017）。weight 二级索引 = 边 collection 的 `weight` 声明字段的面
  （ADR-0005、ADR-0010 §1）。

## 读一个容器：类型化前缀

容器的读——这个频道的消息、这个 scope 的节点、这个成员的频道——都是**主键前缀扫描**，写法只有一种：用键自己的 builder 造探针，交给 `Collection::scan_keys`。

```rust
let probe = MembershipKey::prefix().channel_id(channel_id).finish();
for key in memberships.scan_keys(&probe) { … }      // key: MembershipKey，已解码
```

- builder 由 `KeyEncode` 派生在**消费方 crate** 里生成（okm ADR-0049）：字段方法只能按声明顺序调用，键里插一个字段会让旧调用编译不过，而不是悄悄换了含义；`finish()` 在任意深度可用，提前停就是探针（`PrefixProbe::empty()` 是全表）。
- 返回值是**解码后的键**，不是字节：okm 取主键那一段交给 `K::decode`。条目长度与声明不符时报 `Corrupt` 而不是跳过，比手工切分严格。
- 要行就 `get(&key)`；要与面一起读就 `scan(&probe)`，它返回 `PrefixKey<K>`（`decoded` 是整条键）加 `Option<R>`——okm 已经回表，`None` 表示扫到读之间那一行消失了。
- **不写** `store().scan_suffix(prefix)` 配 `Key::decode(&full[3..])`：header 宽度、主键槽 1 字节对索引槽 2 字节、suffix 的起算位置，全是键布局的内部细节；写在调用方就是把布局复制一份，改布局时两边漂移。`nil_member()` 那类「填空位哨兵」也随之消失。
- GRAPH 的边 id 恢复也不在调用方切字节：`Graph::max_edge_id()` 走主键槽的反向一步（okm 侧提供，`None` 表示没有边），`next_edge` 由它加一得到。至此容器读没有例外。

**条目字节**是 `[ns 2B][slot 2B][段…][键尾]`。`by_member` 因此长这样：

    [ns][0x5001][member_id 16B][channel_id 8B][member_id 16B]
                 ↑ 从键里切出来的段        ↑ 完整主键

两个 `member_id` 是同一条键的同一批字节：前导面（okm ADR-0054）把段从键自己的编码里切出来，而不是把身份复制成列，所以存储上只有一个位置，写入方没有东西可以写不一致。`scan` 解出的 `PrefixKey<MembershipKey>.decoded` 取的是尾巴（条目最后 24 字节 = 整条主键），所以反查拿到的 `channel_id` 与 `member_id` 都可信，不需要手工切分。

**按身份反查不需要付一列的代价。** 以前要：`#[ok_index]` 的字段来自 payload，所以成员 id 必须复制到行上，而 `merge` 可以把那份副本改成键不承认的值。`#[ok_lead(by_member { fields(member_id) })]` 去掉这份复制——行就是 `{ nickname, since_ms }`——别的什么都没换：条目形状一样，类型化探针一样（`.prefix().member_id(id).finish()`），而 `rebuild_faces` 修这张面时不解码任何一行，因为段就在键里。代价是多了一种声明，不是多了一份副本。配合 `key(channel_id)` 截短尾巴仍然是另一个独立决定：28 字节、只出键、用主键前缀续扫。

## Hex 稳定性

Key 布局由各套件自己的 hex 测试锁定——`tests/channel.rs` 与 `tests/code.rs` 的
`key_layout_is_hex_locked`、`tests/graph.rs` 的
`entity_key_layout_is_hex_locked` 与 `edge_payload_layout_is_locked`。不含 ns 头（`KeyEncode::encode()` 只返回
payload，不含 ns；Table 自行前置 `[ns 2B][slot 1B]`）。

## Channel 日志（ns 33）

消息表，加三张投影与压缩引擎读的表（ADR-0008）。「只追加」的边界是**已关闭的轮次**：
一轮的行随它运行逐次写入，轮次关闭时存储留下收尾记录点名的那几行、清除其余——日志只在
一个已经结束的轮次内部可变，别处不变。声明在
`crates/mem-core/src/channel.rs`。

**没有成员维度，也没有第三张表。** 这里的两张表属于 **channel**，不属于某个读者：
checkpoint（channel 的指针 + 那一段的摘要 + 冻结的头部 edge id）与——只在**多方**形态才有的
——读游标。一份日志上不存在第二个压缩主体：agent 的边界随长期记忆流动，一条
channel 也只有一道声音——所以成员段只能是一段恒量，而恒量不是维度（ADR-0008 §2
及其 Why Not）。**消息也没有成员**：消息属于日志。成员是**发送者**（显示名 /
角色，Phase 2.7）——以**行字段**加序列化归属的形式进来，不进这里的键。原先立在
旁边的决策日志已撤除（2026-10-20）：「哪一段被压过」checkpoint 行自己就答了，而
它存的参数快照没有读者（没有标签就没有拟合）。`DEFAULT_MEMBER = 1` 是代码仍带着、
正在去掉的占位。

### `MessageKey` / `MessageRow`（ns 33）

```rust
#[derive(KeyEncode, ...)]
#[ok_ns(33)]
pub struct MessageKey {
    pub channel_id: u64,
    pub turn_id: u64,
    pub ts_ms: u64,
    pub sub: u16,
}
```

- 键 `[channel_id 8B][turn_id 8B][ts_ms 8B][sub 2B]`，全 BE 定宽：一轮是一个连续前缀
  区间，区间**内** `(ts, sub)` 序就是字节序。读一轮、收敛一轮、轮内增量，各是一次前缀
  扫描，落在日志自己的排序段上——没有二级索引。
- **键序是轮次的创建顺序，再加轮内时间序——不是全局时间序。** 被挂起一小时的轮次恢复时
  用原 id、`ts_ms` 是新的，于是它的段落在睡眠期间创建的那些轮次之前，而它的行更新。要
  严格时间序的视图按行 `ts_ms` 归并轮次段；对带挂起和插话的对话，这个归并**就是**诚实的
  重建方式。
- `turn_id` 由**这里**在轮次开始时按频道发号（ADR-0024）：调用方的计数器会在多端之间、
  重试之间、同一客户端开的两个轮次之间撞。开启记录同时也是"这一轮还在跑"这个事实的来源
  ——存储自己知道，不用问谁。
- `ts_ms` 是**调用方**的钟（ADR-0008 §3）；`sub` 破轮内同毫秒平手（单写者、顺序追加）。
- 行：`role u8`（user/assistant/tool/system）、`kind u8`（text / tool_call / tool_result /
  final / background——ADR-0031 §6：以发言为查询的召回块，写成轮次的第一行）、`content String`。存储持有完整行，剪枝归视图（ADR-0006）。
- **轮次的生命周期就在这些行里。** 每一轮随跑随写；有开启记录、没有 `FINAL` 的轮次是
  OPEN，投影标出它并把它排除在模型视图之外——多个轮次同时开着（插话、挂在冷调用上的
  轮次）因此不需要任何特殊处理，"没写完"也从不等于"写坏了"。轮次以**一条**
  `kind = FINAL` 记录收尾，点名要保留的**记录**（问题、每次成功调用一行 `TOOL_CALL`、
  答案），其余由存储自己收敛。保留清单是参数不是存储数据：活下来的行本身就是答案，之后
  没有人再读那份清单。压缩只覆盖**已关闭**的轮次，所以 checkpoint 指针永远不可能指到一条
  即将被清除的行。

### `CheckpointKey` / `CheckpointRow`（ns 34）——channel 的指针

- 键 `[channel_id 8B][turn_id 8B][ts_ms 8B][sub 2B]`——**键就是指针**：一次压缩一行，
  指向它的摘要覆盖到的那条日志记录。轮次进键，因为一旦允许两轮同时开着，`(ts, sub)`
  就不再是地址（ADR-0024 §7）。读投影取**键序最大的、带摘要的那一行**——键序就是
  **覆盖序**，所以「最近一次压缩」是一次键比较，不用排序。
- 行：`summary String`（**空 = 正在压**；引擎看到它就下一轮放过——
  `SessionView::compressing`），以及一次压缩**本可以选**的切点作为标签：
  `suggested_turn_id` / `suggested_ts` / `suggested_sub`（全零 = 没有报）。标签不改变
  任何覆盖；它是训练数据，也是 `review` 尾操作的读取范围。
- 冻结的头部——那次压缩时组装人设/初始提示词所依据的 edge id——走行的**动态段**，
  字段名 `head`，值是 wire 键的数组。存快照而不是每次重算，前缀才字节稳定，
  prompt cache 才留得住。同一段还带着 `opened_ms`——存储侧的时钟，把「空摘要」
  变成**租约**：超过一个 prompt cache 生命周期还没落地的标记按已死处理，那一段
  重新被提议，用的仍是**同一个指针**——晚回来的摘要照样落在恰好覆盖它所总结内容
  的那一行上。
- 行是**累积**的，不覆盖：同一段压两次各写一行（读出来一样，代价一次多余的模型
  调用）；更早指针的摘要晚回来时落在最大行之下——读路径看不见，也不必删，那是
  免费的历史。

### `CursorKey` / `CursorRow`（ns 39）

- 键 `[channel_id 8B][member_id 8B]`——某个参与者的**读时钟**，在投影读取时盖上：
  缓存钟唯一的可观测物。只有**多方**形态才有这一行；单人与 agent 时不存，空闲时长
  直接是「现在 − 最后一条的 ts」。latest-wins，更早的读取不改动它——钟永不倒退。
  不存**位置**：每次读都答到最新一条，切增量的是 checkpoint。
- 行：只有 `read_at u64`——那次读取时调用方的钟。模型的每次读都答到最新一条，存位置
  就是个常数；缓存钟要的是「这个成员上次碰模型是什么时候」。

### 访问面（`ChannelStore`）

| 调用 | 做什么 |
|---|---|
| `append(channel, turn, ts_ms, sub, role, kind, content)` | 在某一轮里追加一条，返回它的键 |
| `fetch_full(channel, member)` | `SessionView { coverage, summary, head, compressing, increment, last_read }`——摘要、头部、截断点都取**最近那条带摘要**的节点；它上面若有空摘要节点，只让 `compressing` 为真 |
| `open_checkpoint(channel, pointer, head)` | 在切分点上放下**空摘要**的节点（正在压的标记），带着冻结的头部 edge id；读仍由它下面那个节点作答 |
| `complete_checkpoint(channel, summary)` | 把摘要填进最新的未完成节点——门唯一的 checkpoint 写 |
| `append_checkpoint(channel, pointer, summary, head)` | 裸的一次性写（测试、回填）——门不调它 |
| `channel::member_node(member)` | 成员事实所挂的图节点名——`member-{uuid}`，是规则不是表（改名不动任何事实） |
| `note_read(channel, member, read_at)` / `read_at` | 盖 / 读读时钟（游标行是多方形才有的；不存位置） |

`view::assemble(channels, graph, channel, member, scope)` 返回
`Projection { head, view }`——头部是用户节点的双向关联事实（36/37），门在出网前按
`?format=` 渲染它。

尚未落地：thread 与 topic tag（ADR-0008：thread 是带父指针的子频道；topic tag 是
消息上的索引项，绝非第三个容器）。members 表（ns 42）已随 ADR-0025 落地，
游标的「人」这一维已经存在。

代码已跟上模型（2.6d-i/ii 于 2026-10-20 落地）：键即指针、节点累积、
`open_checkpoint` / `complete_checkpoint` 就是那两个写、ns 40 已撤、头部是冻结的
edge id 集合。游标是**时钟**不是位置：`[channel][member] → read_at`，只有多方形才存行。

## 结构化日志（ns 41）——诊断用，没有门

ADR-0011。表与 store 在 `crates/mem-core/src/log.rs`。第一个写者是压缩判词——
`record_verdict(now_ms, channel, &verdict)` 写 `channel` / `split_ts` / `split_sub` /
`trigger`（词）/ `assembled_bytes`，以及真正触发的信号，键用 k10r 自己的钟；
没触发的信号不写字段。读是窗口（`since(ts_ms)`），不是查询语言。

字段形状（ADR-0011 §8，2026-10-20 已落地）：`event` 与 `source` 改成 `Vocab<u16>`——
封闭、小、无限重复的集合正是词汇表的用武之地，2 字节拼不错，拼错从「谁也 group 不了的行」
变成编译错误——`note Str` 留作唯一的自由文本字段，`level u8` 留作代码要比较的一小块
有序域。内化是**类型**的事，不是 store 的事：okm 写时自己内化（`Collection::put` →
`__okm_intern`）、读时自己解回标签（`get` → `__okm_deref_vocab`），所以 `append` 照样收
`&str`、内部 `Vocab::of(..)`，调用点一行不改；代价是声明了 Vocab 字段的表每次写多一次
文档克隆。`LogStore::row(key)` 返回声明字段（map 读给的是动态段），所以读 level 不必
走名字。见 PLAN 2.9c。

### `LogKey` / `LogRow`（ns 41）

```rust
pub struct LogKey { pub ts_ms: u64, pub seq: u64 }
pub struct LogRow { pub level: u8, pub event: Vocab<u16>,
                    pub source: Vocab<u16>, pub note: String }   // 另有动态段
```

- 键 `[ts_ms 8B][seq 8B]`——BE 定宽，字节序即时间序：「最近 N 条」「T 附近的窗口」
  与回放都是前缀/区间扫。`ts_ms` 是 **k10r 自己的钟**（写者就是进程；ADR-0008 §3
  的「调用方持钟」管的是调用方数据，不是进程自己的观察）。`seq` 是进程内单调计数，
  开库时从它自己的**水位**续上——一条声明式 `HighWater(seq)` reduce，fold 取「历史最大值」，
  unfold 是 NO-OP——所以重启是接着写而不是覆盖，裁剪也不会把号码发第二次。
- 行：`level u8`（trace/debug/info/warn/error）、`event Vocab<u16>`、
  `source Vocab<u16>`（模块或访问路径，空 = 无）、`note Str`（唯一的自由文本字段）。
  标签取自 `log::event` / `log::source` 的常量，且**都不挂 0x1 面**——面是每行多一条索引写，
  换来一个当前没人发的查询；等某个查询成了热路径再加。
- 变的部分全在槽 1 的动态段：**定位**（`channel` / `scope` / `entity` / `edge` /
  `msg`，哪个适用记哪个）与**载荷**（参数快照、信号实测值、切分点、错误原文）。
  嵌套值由 okm 的段编码器写成独立的块（ADR-0057），名字仍走同一张字段字典。
- 由 `logs { max-rows }` 封顶：写一行时在同一 batch 里从最老的键开始删。裁剪本身
  不记日志（否则裁剪产生日志、日志触发裁剪）。

## Code 行（ns 36 的顶点 + ns 35 的边表）

交付脚本的家——执行方的调用会读的那唯一一张表。声明在
`crates/mem-core/src/code.rs`；设计在 gravity（ADR-0001/0003：节点 mount
读的脚本以调用参数形态走），载荷由 ADR-0012 决定，而 ADR-0023 决定的是**地址**：
代码行是事实图里的一个顶点（`kind = "code"`，名 `code-{id}`），字段在它旁边的边表里。
它必须成为节点，是从 gravity 把任务绑到关掉它的那行代码开始的
（`task --finishes_on--> code`，gravity ADR-0003 §3）——事实只够得着顶点，
而一张裸表行不是顶点。

### 顶点

`kind = "code"`，ns 36，和其他所有节点同一个集合。名字是合成的（`code-{id}`），
除了 id 不承载任何东西：图需要一个名字来寻址节点，而一段代码身上没有哪样东西
称得上是名字（ADR-0012 拒绝有语义的键的理由照旧成立——调用方每次调用都重读这一行、
源码以参数形态走，所以没有会被读旧的缓存）。

### Key：`CodeKey`（`KeyEncode`）

```rust
#[derive(KeyEncode, ...)]
#[ok_ns(35)]
pub struct CodeKey {
    pub scope: u64,
    pub code_id: u64,
    pub rev: u64,
}
```

物理布局：`[scope 8B BE][code_id 8B BE][rev 8B BE]`——scope 在前，和这里每张表一样，
因为**顶点**活在那个 scope 的图里，语料之外的代码行就是一个无处安放的节点。

`rev` 是版本轴（ADR-0023 的更新）：从 1 起、只增不减、绝不复用，写下的版本正文永不覆盖。
所以一个脚本的各版本在键序里**连续**，而「当前版本」= 它键段的最后一个键——键序自己回答，
不需要一个会和行不一致的「头」指针。

### Row：`CodeRow`（`DocumentEncode`）

```rust
#[derive(DocumentEncode, ...)]
#[ok_ref(CodeKey)]
#[ok_ns(35)]
pub struct CodeRow {
    pub language: String,
    pub description: String,
    pub parameters: String,
    pub source: String,
}
```

- **一行是一段可复用的代码，不是 skill。** 一个「登录」脚本写一次，很多
  skill 都有一道步骤指向它——所以行上带 `description` 与参数定义
  （`parameters`，以文本形态承载的 JSON 文档：store 不解析它，投递这段
  代码的调用方拥有它的形态）。无论是把 skill 关联到这段代码，还是之后读
  图谱，判断依据都在行上，不必挨个读源码才知道它要什么参数。这两个字段
  都不是给 LLM 搜索用的面：**一个 skill 是什么**由图谱持有（有结构的节
  点：前置条件／流程步骤／经验／后置验证）。
- **语言是行上的数据。** 脚本即数据，数据带语言；没有任何组件替它默
  认。调用方按该语言把调用路由到对应的 mount，没有 mount 的语言是调用
  方的错误值——绝不在这里兜底。
- gravity 是唯一客户（ADR-0001：节点永不与 krystallizer 说话；字节路径
  是 gravity → 控制路径 → 节点）。

### 访问面（mem-core `GraphStore`）

`put_code(scope, language, description, parameters, source)` → store 分配的
`code_id`（代理键，重启后扫一遍边表的键取最大值恢复——被撤掉的行不会把 id 让出来）；
它先写顶点、后写边表：中途失败只会留下一个惰性节点，绝不会留下一张没人够得着的表。
`put_code_revision(scope, code_id, …)` 给已有脚本追加下一版并回答版本号；没写过的 id
按 id **拒掉**（给空处做修正属调用方 bug，而幽灵脚本会用没人交付过的正文回答调用）。
`code(scope, code_id)` → 当前版本的 `(rev, row)`：对这个脚本键段的**段尾做一次反向 seek**
再加一次点读——类型化 probe（`CodeKey::prefix().scope(..).code_id(..)`，okm ADR-0049）
配双向惰性扫描，不遍历历史、更不扫表。`code_at(scope, code_id, rev)` → 指定版本（审核用的读）。
`code_vertex` / `code_id_of` 在数字与节点之间互译——`finishes_on` 边两头都要。

`touch_code(scope, code_id, phase, now)` 把一次调用记在顶点的三个计数上
（`invoke_calls` / `invoke_ok` / `last_invoked`——与 skill 行同一组声明字段）：
未知 id = 不存在；不是 code 的节点按**它实际的 kind** 拒掉——一个 skill 完全可以
合法地叫 `code-7`，计数器绝不能去改一个陌生节点的数。

门按 scope：`POST /code/{scope}`（带 `code_id` = 改版，不带 = 新脚本）、
`GET /code/{scope}/{code_id}`（当前版）、`GET /code/{scope}/{code_id}/{rev}`（指定版）、
`POST /code/{scope}/{code_id}/touch`（一条调用记录，`attempt` 或 `success`）。
边表就是导出 bundle 里的 `code` 表，键一并带走——还原回来的链保持原版本号。

## 事实图（ns 36 实体，ns 42 用户，ns 37 事实）

主动面（长期）的载体：节点集合（实体，加上 members 表作为用户节点集合——ADR-0014）
与一个边集合，以及把一条事实落地的写时消解（ADR-0010 §1）。节点与边声明在
`crates/mem-core/src/graph.rs`；它引用的 members 表声明在
`crates/mem-core/src/channel.rs`。

**`scope` 是什么。** 一个用户的记忆语料——下表的每一张图都把它放在键的第一段
（`u64` 用户身份；单用户部署里就是 `1`，即 `view::DEFAULT_SCOPE`）。它是检索与
遍历的边界：一个 scope 的语料装进一个 scope 的索引，bucket 读也只在一个 scope 内。
channel 侧没有 scope——一个 channel 本身就是某个 scope 的一段对话。

### 实体（ns 36）——节点集合

```rust
#[derive(KeyEncode, ...)]
#[ok_ns(36)]
pub struct EntityKey {
    pub scope: u64,
    pub node_id: u64,
}

#[derive(DocumentEncode, ...)]
#[ok_ref(EntityKey)]
#[ok_ns(36)]
#[ok_index(
    by_kind { fields(kind) },        // 节点 kind 面
    by_name { fields(name) },
)]
pub struct EntityRow {
    pub kind: Vocab<u16>,            // 分类字段：写入时 intern
    pub literal_num: i64,
    pub name: String,
    // 布局 v4：这里没有向量——它在 ns 43 的 `NodeVector`（ADR-0019）
}

#[derive(DocumentEncode, ...)]
#[ok_ref(EntityKey)]              // 同一个键类型：一次 batch；删要成对
#[ok_ns(43)]
pub struct NodeVector {
    pub embedding: Vector<f32>,   // 有副行就是「有向量」
}
```

**向量不声明面。** `#[ok_index]` 声明的是「按键序做前缀 / 区间 / 覆盖扫」的派生条目；
向量不按键排序，所以没有它的面可声明。向量检索走 `okm-vector` 的 `ExactIndex`——
首次使用时重建的派生索引（写向量即失效），不是一张声明面。

**向量不在这行里了（ADR-0019）。** 它原本与使用计数共用一个 payload，而 prop 写入是整文档
写入：数一次调用就要把一个 384 维 1.5 KB、512 维 2 KB 的向量重新编码一遍，而计数根本不可能
改变它。现在它住在 ns 43，键类型仍是 `EntityKey`——okm 的副表模式，不是行 codec 内的字段级
抽取。行的写从此完全不碰它，`ExactIndex` 只从那张表重建，于是索引更新保持整体进行：改一个
字段不必先弄清它喂哪个重量级索引。节点与向量进同一个 batch，而删除路径（等到有那一天）必须
成对删——这里没有级联；今天这个 store 里还没有删除节点的路径。拆分之前的 store（布局 v3）是
重建而不是读——帧的位置整体挪了一格，容错解码只会静默读出损坏。

**节点携带的三个约定 prop（2026-10-23）。** `title`、`content`、`source` 住行的
**动态段**，不是声明字段：prop 本来就合并进节点，所以没有它们仍是合法节点，
同一份值也不会存两遍。`title` 是视图画的那行短标签（十个字左右、两三个词），
`content` 是节点**说了什么**（两三句话），`source` 指回它来自的文件与行号（或
URL）。`name` 仍是**身份**：唯一，且是检索锚点——向量覆盖 `name` + `title` +
`content`（ADR-0003 的补充），于是读者能按它说的话找到它，不必打开原文档。
`GET /graph/{scope}` 在每个节点上带出这些 prop，图的其余部分不变。

**同一段里也放节点自己的账。** skill 的 `invoke_calls` / `invoke_ok` / `last_invoked`
（ADR-0018）也是 prop——同一个载体，不同的读者：不是向量，而是问「这东西还活着吗」的回顾
阶段。上面那三个是**约定** prop（视图和嵌入读它）；计数器是节点自己的遥测，加一个的代价是
一次段合并而不是一个声明字段——计数之所以没有引起 schema 变更，原因就在这里。但段合并是整
文档写入，这正是向量要搬出这一行的理由（ADR-0019）：便宜的那个（计数）一直在替贵的那个
（向量）付钱。

- 键 `[scope 8B BE][node_id 8B BE]`——`scope` 打头是因为语料按用户划分
  （ADR-0003）。id 是 store 发放的代理键，重开
  时从最后一个键恢复。
- **面是「payload 字段在前、主键在后」**：key 尾由 okm 自己拼接，而派生只接受
  payload 字段（把 key 字段写进 `fields(...)` 是编译错误）。条目落成
  `[kind][scope][node_id]` 与 `[name][scope][node_id]`。
- **文本优先（text-first）形态**：`name` 变长且排在索引字段末位，所以按
  `alpha` 前缀扫描也会扫到 `alphabet`。精确查找因此要同时核验行里的 name
  与解出的 key 的 scope——这是把名字留在键之外要付的价。
- `name` 是**属性**（永不进键）；kind 是**分类字段**——声明形态是 `kind: Vocab<u16>`
  （okm ADR-0032），标签集归该字段自己的数据词表，所以 kind 既不需要分配代码、
  也不需要保留面。字段名是 `kind` 而不是 `kind_id`：值**就是**标签，id 只是它的编码。
  布局版本 3（字段的含义变了，wire 宽度没变：两字节）。
- `literal_num` 是字面量节点的整数投影（其余为 0）：声明的、定宽的、有序的字
  段，于是将来的数值读仍然是对某个面做 range scan，而不是向量距离的猜测。
- **实体属性是合并的。** 一个词项的属性（元组的 head/tail 属性）落在节点行的
  **动态段**（slot 1）——那是这个实体的属性，被关于它的每条事实共享——而且是
  合并：同名属性取较新的值，其余存活。
- **节点的向量是 `NodeVector.embedding`（ADR-0003；ADR-0019 搬到 ns 43）**：内建引擎对
  实体**名字**的输出，在 ingest 时于进程内计算——HTTP 客户端从不发送向量。任意长度的冷段帧
  （长度住在帧里，所以换模型换的是数据、不是 wire），源头做 L2 归一化，于是 `cosine` 就是
  一次内积。**没有引擎就没有这一行**：在场与否就是那个布尔，检索侧跳过该节点——绝不是零向量。
- **检索（`GraphStore::retrieve`、`GET /graph/{scope}/search?q=&k=`——**分析**类：
  只有落点，供检视；核心答案是下面的 `recall`）是向量落地，
  不是查询语言**：嵌 query → 向该 scope 的**派生**索引要最近的几行 → 丢掉
  `LANDING_FLOOR`（0.35 余弦）以下的 → 取前 `k` 个种子 `{node_id, score, name,
  kind}`。空结果是合法的（什么都没落地，调用方不注入记忆）。**扫描是
  `okm-vector` 的，不是 k10r 的**：索引是它的 `ExactIndex`（一整块 f32 加键表），
  首次使用时从 KV 重建、**写向量即失效**，所以不可能拿旧语料作答；字节预算与
  LRU 淘汰留在这边，因为那是 k10r 的内存账，不是搜索本身。索引是精确还是近似，是 `okm-vector`
  自己的事——该形态那个 crate 本来就有——不是 k10r 的 phase、也没有阈值参数，
  这边绝不自己养一份图实现（ADR-0003）。
- **`GraphStore::recall`（`GET /memories/{scope}/recall?q=&k=&budget=&ts_ms=`——**核心**
  类：消费方跑在上面的记忆答案**）是落地 + 着陆到的**社区**：种子的 `community_id`
  当作桶读（成员走 `by_community` 面，两端都在社区内的事实走遍历面），按权重
  （ADR-0005）排序，受 `budget` 条事实封顶，渲染成带 id 的文本——一个表头、每节点
  一行、每事实一行。空落地就是空答案（无种子、无文本），不是错误。更深的 walk 由
  调用方在 `out_edges` / `in_edges` 上组合。
- **`community_id` 与它的 `by_community` 面** 属于 ADR-0010 的步骤 3–4
  （增量 LPA + 分箱），并随之落地（2026-10-19）：读侧把这个面当作社区的桶来
  消费。ADR-0010 §1 保留设计形态。

### 任务（ns 36 的 `kind = task` + ns 44 的任务单）——活本身，ADR-0021

任务是事实图里一个**普通**顶点：ns 36 的 `kind = task`，与其它所有节点同一个集合。
于是依赖、父子、标签、引用都是普通边——`["task-12","task",{},"depends_on",{},"task-9",
"task",{}]` 就是一条普通事实，而一条点名了不存在任务的事实会把它创建出来（被当作活提到，
就是活）。

任务**会变的那部分**待在它旁边，ns 44，同一个 `EntityKey`（`NodeVector` 的模式）：

```rust
#[ok_ns(44)]
#[ok_index(by_state { fields(state) })]     // [state][scope][node_id]
#[ok_index(by_task_id { fields(task_id) })] // [task_id][scope][node_id]
pub struct TaskSheet {
    pub state: String,        // open | doing | blocked | done —— 闭集
    pub next: String,         // 下一步做什么，生产者自己的话
    pub created_at: u64,      // 开单时调用方的时钟
    pub updated_at: u64,      // ... 最后一次迁移时
    pub task_id: Uuid7,       // 对外身份；nil = 这个字段出现之前写的行
}
```

`task_id` 是任务在 **node id 之外**的身份：调用方可以在开单时给一个 uuid7，不给就由存储
用同一个时钟铸一个。频道的主体、或被带到另一个部署的引用，拿的就是它；`node_id` 仍是图内部
的地址（`by_task_id` 面把一个解析成另一个）。一个 uuid 只命名一个任务：重复给同一个是幂等，
给一个已有身份的任务另一个则拒绝；nil 对谁都答"没有"。字段出现之前写的行解码成 nil，
由 `backfill_task_ids(scope)` 一次性补上。

三条门，不多不少：`POST /tasks/{scope}`（开单，按名字幂等）、
`POST /tasks/{scope}/{id}/move`（`{id}` 是任务的 uuid；身份出现之前写的行仍按 node id 应答）（状态与/或下一步；**缺席的字段不动**）、
`GET /tasks/{scope}?state=open`（枚举，走面）。刻意没有依赖门：给一张图配第二套词汇，
就是多一样要同步的东西。

`gravity` 把 open 任务列进每一轮的提示词，尽力而为——答不上来的存储不算这一轮失败。
这正是让一轮对话从「还欠着什么」开始、而不是只从「说过了什么」开始的东西。

### skill（ns 36，kind `skill`）——可被选中的那一行，ADR-0015

skill 是事实图里的一个实体节点，不是自己的一张表：解析器要回答的问题（「这些里哪一个对得上
眼前这件事」）本来就是图的检索问题，所以向量、landing 距离、社区桶和权重系统都是借用，不是
重建。

```
kind   = "skill"                     // 词汇表标签，不占任何分配
name   = skill 的把手                // by_name 面，与其他属性一样是属性
title  = 短标签                      // 约定 prop（向量会读）
content= 它做什么、什么时候用它       // 约定 prop（向量会读）
preconditions = TEXT JSON 字符串数组
steps         = TEXT JSON 对象数组 {"code_id": n, "note": "…"}，按执行顺序
verification  = TEXT JSON 字符串数组
invoke_calls  = prop，u64：有多少次调用被**发起**过（ADR-0018）
invoke_ok     = prop，u64：其中有多少次回来了   // calls - ok 就是失败数
last_invoked  = prop，u64：最后一次记录时调用方的时钟
experience    = 不是 prop：节点的关联事实（权重 + 衰减，ADR-0005）
```

- **三个步形部分都是 TEXT JSON**，理由与 `CodeRow::parameters` 相同（ADR-0012 §2）：store
  承载它，形状归生产方。一个 store 要解析的 prop 就是第二份要迁移的 schema。
- **声明按名字幂等**：已存在的名字**就是**同一个 skill，props 合并，所以一次只声明
  `content` 的声明不会动 steps。`POST /skills/{scope}` 答 `{node_id, created}`。
- **`steps` 按 id 指向 ns 35 的行**，所以 skill 永不复制 script 的语言或参数定义——ADR-0012
  划的那条界线，这里用上了。
- **读一个是查 kind 的**（`GET /skills/{scope}/{node_id}`）：未知 id 404，别的 kind 的节点
  400 并说明它实际是什么。
- **解析是检索后只留这个 kind**（`POST /skills/{scope}/resolve` `{query, limit}` →
  `[{node_id, name, title, content, steps, score}]`），什么都没落着时退回 `by_kind` 面扫描：没有
  引擎也仍然「这是我都会什么」，而扫描报 `score: 0.0`，不编一个距离。这里**不计数**——没人
  选的候选不是一次读（ADR-0005）。而**发生了的调用要计数**，那是另一个问题（ADR-0018）。
- **使用情况在调用处计数，落在节点上。** `POST /skills/{scope}/{node_id}/touch` 收
  `{event, ts_ms}`：调用方派发时记 `attempt`，答案回来时记 `success`。两条记录，因为调用方
  在发起时并不知道结果——「试过而且坏了」正是靠这一点才看得见（`calls - ok`）。三个 prop 与
  别的 prop 一样 merge 进 dynamic segment——不声明字段、不加新列、不重贴标签（而 ADR-0019
  之后连向量都不再重编码：它住在 ns 43，不在这个 payload 里）。节点计数与边计数不是同一种测量——节点的说这东西还活着吗（遥测），边的说这两样
  东西有多该在一起（排序）；见下文「三个计数」。
- **没有 planner、没有排序、没有回写。** 那些属于 gravity（Phase 4.6）与 consolidation 层
  （Phase 5）：k10r 只回答「这是那一行」。

### 用户（ns 42）——身份集合，作为节点集合

这是 k10r 唯一**不**自己声明的节点集合：`MemberRow`（ns 42，
`crates/mem-core/src/channel.rs`）是 ADR-0009 §1 放在 channel 侧的身份层——
**每人一行，只按成员 id 成键**（ADR-0025 §2）：显示名 + 人或 agent。频道属于
`memberships` 表，不在这条键里。ADR-0014 让它成为图的参与者，而不是一条代理行：

```rust
#[derive(KeyEncode, ...)]
#[ok_ns(42)]
pub struct MemberKey { pub member_id: Uuid7 }

#[derive(DocumentEncode, ...)]
#[ok_ref(MemberKey)]
#[ok_ns(42)]
#[ok_index(by_name { fields(display_name) })]
pub struct MemberRow { pub display_name: String, pub role: u8 }
```

- **封闭类型**：user 只有一种、声明一次，于是 collection 就是类型标记，行上不需要
  `kind_id`。实体保持开放 kind 形态，因为它们的 kind 在摄入时才到达；人只能被登记，
  不能被"发现"。
- **键不需要任何改动就成了一条引用**：`[42][len][member_id 16B]` 与其他端点
  一样自描述。边声明的 `#[ok_nodes(EntityRow, MemberRow)]` 里多一个类型名，其余一字
  不动——成员集枚举与 ns 清单由这些表生成。
- **一条有用的面，没有向量。** `by_name` 回答「谁叫这个名字」（精确匹配：名字用来
  介绍一个人，id 用来称呼他）；一个 channel 的成员是 `memberships` 的前缀扫描，不是
  这张表的。完全没有向量，用户永远不是落点种子：检索落在知识上，永不落在人身上。
- **引用语法是 `member-{uuid}`**，当元组的类型是保留 token `user` 时由
  `ingest` 解析（ADR-0004 的开放词汇表，`literal` 之后的第二个保留 token）。这个字符
  串是 wire，永不作为名字存储，所以改名挪不动任何事实。未登记的成员让这条事实失败
  ——什么都不创建。成员事实所挂的图节点名同样是 `member-{uuid}`
  （`channel::member_node`）。
- **这一行是跨 keyspace 读的**：members 在 `channel` keyspace，事实在 `memory`。
  经 channel 句柄做一次点查没问题；但一条事实的批永不跨这两个 keyspace（okm 的
  `commit_batch` 只往它被调用的那个句柄里写）。

### 事实（ns 37）——边集合

一条事实 = 两个节点 + 一条边；这一张是**边**（ADR-0010 §1）。声明：

```rust
#[derive(GraphEncode, ...)]
#[ok_ns(37)]
#[ok_nodes(EntityRow, MemberRow)]   // 成员表：实体（36）、人（42）
#[ok_index(
    by_since { fields(since) },          // 两个面，各有一个读者
    by_scope_weight { fields(scope, weight) },  // scope 前缀的排序面（PLAN 4a）
)]
pub struct Facts { /* scope / since / confidence / weight / 三个计数 / 两个时钟 / 8 槽 recent 环 / by / vis */ }
```

- **`by` 与 `vis` 是断言的说话人和它的受众**（布局 v4，2026-12-01）。`by` 是成员 id
  （`Uuid7`，16 字节）或 nil，nil 意思是**部署**在说——恢复、迁移、定时任务，一切不是人在
  说话的东西。`vis` 只有**一个比特**：`1`（开放）= 同组织同事可见，`0`（私人）= 只有作者。
  两者都不在 8 元组里：说话人是**请求**的属性，像 checkpoint 的 `ts_ms`，所以一轮只用一个
  声音说话，元组保持原形。它们都是**热**字段，所以 v4 是**换布局代**而不是兼容追加——热段
  没有自己的长度，okm 拒绝挂载另一代的 store，新代读之前要先把行重新编码
  （ADR-0042/0075）。因此既有语料只能重建或经 export/import 回来，不能原地升级；回来之后
  它的事实没有说话人、是开放的，这正是「无主事实」的含义。

- **边集合自己造键，所以**键里**没有 scope 段。** 但**行上**有一个 `scope`——源端点 scope 的
  冗余副本，写一次不再改——因为面只能用索引里编码的东西做探针，而权重排序是按 scope 问的
  （PLAN 4a）。归属仍以端点为权威；这份副本是让那个面能用的东西。其余情况 scope 走**端点**：端点是
  `(ns, 主键)` 的引用，实体主键里带着 scope。遍历从带 scope 的节点出发，就一直在
  scope 内；只有整表扫描（「某个谓词的全部边」）跨 scope，按端点过滤是调用方的事。
  **用户端点是唯一不带 scope 的端点**：成员是 store 全局的（一个 channel 属于一个
  scope），把它留在事实写入的那个 scope 里的是边行自己那份冗余 `scope`。
  要在边键上带 per-scope 前缀，就得绕开库的边图手写这个集合——不值得。
- 声明字段是关系 props 的**投影**（一个数据只有一个家）：`since`（调用方的钟，裁决
  输入）、`confidence`（写侧的，255 = 缺省即不惩罚）、`weight`（权重系统的毫单位
  ），加上权重系统折进去的三个计数与两个访问时钟。**这三个数的是边。** 节点的使用计数
  （`invoke_calls` / `invoke_ok`，ADR-0018）是另一种测量，只是恰好共用「计数」这个词：
  边的数是喂给排序与衰减的关联强度，节点的数是回答「这东西还活着吗」的遥测。
- **最近 8 次访问住在行尾的一个定长环里**（`recent: Vector<u32>`，布局 v3）：每槽是从
  `1_767_225_600`（2026-01-01T00:00:00Z）起的**秒**偏移，升序，`0` = 未用，写入时右移
  一格；环永远 8 槽（`#[ok_len(8)]` 是写边界契约，`Default` 手工补齐），旧版本行缺这一
  帧时按声明的默认补 8 个 0，所以加这个字段不需要清库重建。它让衰减有一个分布可看，不再
  只是「上次访问」一个点；载体为什么是 `Vector<u32>` 而不是 `Offset`/`Bytes`/游标/wrapper，
  见 okm MODELING「同质列表」一节的案例。
- **关系的开放 props 走边的动态段**，与 link 同一批提交（ADR-0002：一个 WriteBatch
  = 一个事务）。按断言给的 `functional` 标志留在那里——这是该断言自己关于「它如何
  声明那个种类的基数」的记录。
- 面号、词汇表、动态段的帧构造都是 **okm 的内部**，不在本页重复：见 okm 的
  [MODELING](https://github.com/orbsh/okm/blob/main/docs/MODELING.zh-CN.md)。本页只
  登记 k10r 自己声明的东西（ns、键字段、声明的面、载荷字段）和它依赖的那条结论。

### 访问面（mem-core `GraphStore`）

`ingest(scope, fact)` 解一条 8 元组并跑 ADR-0010 §1 的步骤 1–2：端点按它的类型槽解析
——普通类型走 `entity_by_name`（不存在则新建，并分配它的种类）；保留 token `user` 则是
把 `member-{uuid}` **解析**成 ns 42 的 `NodeRef`（ADR-0014：什么都不创建，
未登记的成员让这条事实失败）。随后关系要么挂一条新边，要么
撞上一条已有的边。两条规则，按这个顺序（ADR-0020）：

- **同一性**：`(head, kind, tail)` 是**一条**边——这一对就在图索引的键里，所以它是一次 seek
  而不是扫描（okm ADR-0041）。再次断言、且 `since` 与 `confidence` 都相同时是 `Bumped`，
  什么都不写；断言带来**严格更新**的 `since` 或更高的 `confidence` 时才就地改写那一行
  （`Rewritten`，同一个 `edge_id`），因为那是同一个事实的新消息。
- **函数性**：事实声明了 `functional` 时，与「该源上该种类的在册边」裁决（`since >` 或
  `confidence >=` 胜出 → 就地改写，否则 `Dropped`）。

返回 `IngestOutcome::{Linked, Rewritten, Dropped, Bumped}`。

读：`entity(scope, node_id)`、`entity_by_name(scope, name)` → `(node_id, row)`、
`entity_props` / `fact_props`（动态段）（kind 的标签随行返回——`row.kind.as_str()`）、
`fact(edge_id)` → 解出的事实、`fact_in_scope(scope, edge_id)` → 确定性点读（见下）、`neighbours(scope, node_id)` → 一个节点的
双向边（代价随度数，两侧都是节点行上的引用表）、`anchored(scope, node_id)` → 该邻域再接上它的
社区切片、`timeline(scope, limit)` → 按 `since` 的事实序（最新在前），走 `by_since` 面
（该面不带 scope，所以别的 scope 的键会被跳过）、
`chain(scope, from, kind, hops)` → 沿一个谓词逐跳、
`out_edges` 与 `typed_out`（遍历通货），外加收 `NodeRef` 的 `out_edges_of` / `in_edges_of` /
`typed_out_of` 与 `user_ref(channel, member)`——**用户锚定**的遍历从这里起步（ADR-0014：身份
不带 scope，所以这几个收 `NodeRef`）；`resolve_ref` 答一个 `NodeId`（`Entity { scope, node_id }`
或 `User { channel, member }`），不再是裸节点 id。批量消费者
（可视化门）用 `scope_entities(scope)` 与 `scope_facts(scope)` 整取一个 scope——
扫描以主键前缀 `[scope]` 为界，而每条边只被走到一次（`ingest` 把两个端点都建在
调用时给的 scope 里）。函数式改写保住 `edge_id`，且它从不缺席：同一 id 上的新 head
**就是**一个 `incorporate` 批（okm 把旧 head 的行拿出去、把新的放进来），随后一个
第二批带走载荷自己的两条载体——旧载荷写下的声明面条目，以及 k10r 自己的动态段条目
（ADR-0010）。

三个动词，门与之一一对应：`ingest` **链接**（关系声明为 functional 时就地改写）、
`withdraw(scope, edge_id)` 撤掉一条事实——行与全部派生面条目在**一个**批里删净
（okm 的 `retract`）、`fact_in_scope(scope, edge_id)` 是确定性点读，答的正是写返回的
那个 `edge_id`。这个回路里没有任何一步需要搜索：引用就是一个 id。

**参考链接。** 一条事实在 props 的 `ref` 名下写下另一条事实的 id——一个 id 或一串 id——
当后者不够核心、不该占注意力头部时；读的那方自己决定要不要跟进去（`fact_in_scope`，
一个 id），还是就停在这。`FactView.refs` 带着这些 id，门以 `refs` 字段带出，渲染成**地址**
（`· refs=#41,#57`）：写者留一个可以取的指针，而不是强塞一整棵子树——正是 skill 那一层的
机制。目标不做任何校验：悬空的引用是读方的 404，而 `ref` 的值不是 id 时它压根不是引用。

### 存储组装

一个进程一个 Fjall **database**（一个目录、一把锁文件），**两个
keyspace**：`channel`（日志是类队列的，写频率全库最高，所以单独一棵 LSM
树，它的 compaction 不会拖着别的表）与 `memory`（code + 事实图，将来
的 fact graph 与 skill 也进这里——这些表靠 ns 区分）。
`crate::service::open_service` 打开 database，再用 `FjallStore::from_db`
把各组挂上去。Fjall 锁目录，所以对同一目录第二次 `FjallStore::open` 会失
败——keyspace 挂载就是让各组共用同一目录、同一把锁的办法。这只是进程内表
的组织方式；k10r 仍是 ADR-0007 定下的东西（独立服务、自有存储、只经 HTTP
到达）。

一个值得知道的后果：Fjall 的 batch 本身可以跨 keyspace
（`WriteBatch::insert(&keyspace, …)`，一次 commit = 一次 WAL 写），但 okm
的 `commit_batch` 会把每个 op 写进**它被调用的那个 store handle**，也就是
一个 keyspace。混着 channel op 与 code op 的批，会全部落进接住这次调用的
那个 keyspace——所以批必须留在同一个 keyspace 内（读写本来也不需要跨这两
个）。


## 事实的粒度与身份

**一条边一个断言。** 节点是概念（愿意画框的名词），边是断言（愿意画箭的动词或介词），修饰是边上的字段——不为修饰语造节点。图上一支箭，就是库里一条事实。

两条检验决定粒度，比任何"最佳大小"的说法可操作：

- **能否单独被推翻**：能想象这支箭是假的而旁边的箭仍然成立，粒度合适；不能想象它单独假，那是一段话，拆。
- **是否会被单独查询**：没有哪个问题会单独指向它，就太细——并进更大的断言，或降为 payload。

**修饰不进节点。** "在 2022 年被认为过誉"不是新节点，是既有断言上的时间与来源字段；一旦为每个限定语造节点，节点数会爆炸而关系仍然只有那几种。

**谓词词表闭合。** 关系是几十个的受控集合（`is_a`、`part_of`、`causes`、`requires`、`contradicts`、`prefers`、`said_by`、`observed_at`、`supersedes` 等），不是每写一条就发明一个。新的语义差别用**既有谓词 + payload**表达；表面形式的变化（"元宇宙" / "metaverse"）由别名边吸收，不由新关系吸收。

**身份独立于事实。** 事实被写下就不改；"这两个实体是同一个"是 `surface_form --alias_of--> canonical_id` 这条边，判错只需废掉它。所以合并永远不需要改写事实，也就不需要一次性的全局去重。

判定分三层：键完全相等就静默合并（计数前进）；同主体同关系、不同客体且高相似才交给 LLM 判断同义还是不同；其余直接是新事实。绝大多数写入应落在第一层，前提是候选先归一成 canonical id。

三个数可以测出粒度是否失调：每个 `(subject, relation)` 桶里的事实数（过大=太细或谓词太泛，恒为一=太粗或未归一）、写入时选既有节点与新建节点的比例、别名边的数量与增长。
