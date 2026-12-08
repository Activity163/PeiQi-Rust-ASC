# MCP 可用性评估报告

> **状态更新（2026-12-09）：** 本报告中的 P1–P4 已全部修复，见 `MCP-使用手册.md`。
> 实测响应体积降幅 98.5%–99.9%，93 个测试全绿。下文保留原始评估，作为改造前的基线记录。

测试对象：`rust_ASC mcp`（v0.1.0，commit 202b4d0）
测试样本：`D:\下载\测试.apk`（20 MB，2 个 DEX，解压后 36.5 MB，14116 类 / 95981 方法 / 146968 字符串）
测试主机：10.0.0.131（Debian 12，8C / 9G）
测试方式：真实 JSON-RPC over stdio 端到端调用，非模拟

## 一、结论

**能用，且底层能力很强；但离"好用"还有明显距离，瓶颈不在性能，在 MCP 契约设计。**

可以用一句话概括当前状态：**它把 CLI 包了一层 MCP 外壳，而不是设计了一套 MCP 原生的接口。**

性能层面已经达到同类工具顶级水准（详见第二节），但工具体验层面存在 5 个结构性问题，
其中 3 个会实质性影响 Agent 的实际使用效果（详见第三节）。

## 二、实测数据：性能与稳定性都过关

### 2.1 延迟

| 操作 | 耗时 | 输出量 |
|---|---|---|
| `getmanifest` | < 100 ms | 完整 XML |
| `listclass` 全量 | **13–17 ms** | 14,116 行 / 720 KB |
| `listmethod` 全量 | **54 ms** | 95,981 行 / 9.2 MB |
| `liststring` 全量 | **57 ms** | 146,968 行 / 5.1 MB |
| `getclass` 单类 | **89 ms** | 30 KB 源码 |
| `findrefs string` | **15 ms** | 50 行 |
| `findrefs type/method/field` | **17 ms** | 230–300 行 |

连续 3 次 `listclass` 均为 13–14 ms，说明 OS page cache 命中后无状态设计的代价几乎为零。

### 2.2 MCP 协议层验证

| 检查项 | 结果 |
|---|---|
| `initialize` 握手 | ✅ 通过，protocolVersion 2024-11-05 |
| `tools/list` | ✅ 返回 6 个工具 |
| `getclass` 调用 | ✅ isError=false，返回 30,314 字符 |
| `listclass` 全量 | ✅ 736 KB 正常解析，14,116 行 |
| `listmethod` 全量 | ✅ **9.4 MB 正常解析**，95,981 行 |
| `liststring` 全量 | ✅ 5.4 MB 正常解析，3.6M 字符 |
| 路径不存在 | ✅ isError=true，报错清晰 |
| 非法参数 | ✅ isError=true，`unknown field 'bogus', expected one of ...` |

> 注：早期观察到的 "null byte" 警告是 shell `command substitution` 造成的假象，非程序缺陷。
> 大输出（9.4 MB）在 JSON-RPC 层没有截断或损坏。**这一点是好的。**

### 2.3 反编译质量（样本评估）

`getclass` 输出对 Kotlin 代码的还原质量明显高于一般工具：

- 正确还原 `function` 类型 lambda 与 `$lambda$N` 命名
- 保留 `kotlin.Lazy` delegate 字段
- 字符串字面量正确转义为 `\uXXXX`
- 方法体缩进、`return` 补全正常

## 三、五个结构性问题（按影响排序）

### P1｜大输出直接灌进 Agent 上下文 —— 最致命

`listmethod` 单次返回 9.4 MB、`liststring` 返回 5.4 MB。这些内容会**全量进入 MCP 的 text content**。

后果：
- 一次 `listmethod` 调用即可撑爆绝大多数模型的上下文窗口
- Agent 拿到的是一坨无法阅读的原始文本，而不是可推理的结构化信息
- 用户看到的"性能很快"在 Agent 侧实际不可用——快，但吞不下去

**根因**：`schema::execute` 始终返回完整 stdout，没有任何分页、截断或计数机制。

### P2｜缺少"聚合/摘要"型工具，Agent 被迫自己做二次加工

当前 6 个工具全是**原语（primitive）**：列类、列方法、列字符串、找引用、取一个类、取 manifest。
实际分析任务几乎都需要组合：

- "这个 APK 有哪些网络请求入口？" → 需要 `liststring` 过滤 URL + `findrefs` 交叉验证 + `getclass` 看调用链
- "列出所有 Activity 及其父类" → 需要 `getmanifest` + `listclass --prefix` + `findrefs extends`

MCP 层**没有 `extends` / `impl`**（CLI 有，schema 里明确缺失）。这恰恰是最常用的"找继承者"能力。

后果：一次分析要 5–10 次工具调用，每次都可能返回 MB 级文本，上下文迅速耗尽。

### P3｜`output` 参数语义割裂，且返回空字符串

看代码 `schema.rs` 各工具的注释：

```
/// Optional class list output file. When set, stdout is empty.
```

实测验证：传 `output=/tmp/str_out.txt` 时，返回 `{"content":[{"type":"text","text":""}], "isError":false}`。

后果：
- Agent 无法从返回值判断"到底找到几条"，只能再读文件
- 空字符串返回在 Agent 侧极易被误判为"查无结果"
- 写入文件是 `destructive(true)` 却又不反馈，语义不一致

### P4｜`ToolAnnotations` 全部标成 destructive + 非只读

`schema.rs:120` 处：

```rust
ToolAnnotations::new().read_only(false).destructive(true).idempotent(true)
```

所有 6 个工具都是 `read_only=false, destructive=true`。

问题：
- **绝大多数调用其实是纯只读查询**，标 destructive 会让谨慎的 MCP 客户端要求用户逐次确认，严重降低自动化效率
- 真正 destructive 的只有带 `output` 参数的写入行为，应该按参数区分，而不是一刀切
- 这会让 Agent 编排时倾向避开这些工具

### P5｜006 个工具全部共享"每次调用 spawn 一个新进程"

`schema::execute` 每次 `Command::new(current_exe())` 起新进程。

在 page cache 热的情况下代价只有 ~15 ms（实测），**这个设计本身没问题**，甚至正确地保证了 CLI/MCP 行为一致。

但要知道它的含义：**无法在 MCP 会话内缓存任何跨调用状态**。如果要实现 P2 的聚合工具、
或做"同一 APK 多次查询"的优化，必须改这条路径。这是后续优化的架构分水岭。

## 四、离"好用"还有多远

用四档刻度衡量：

| 维度 | 现状 | 评价 |
|---|---|---|
| 性能 | 13–89 ms，10–100 倍于 JADX | ✅ **优秀，无需优化** |
| 正确性 | 14116 类全部列出，反编译质量高 | ✅ **优秀** |
| 协议健壮性 | 握手/大输出/错误传递均正常 | ✅ **合格** |
| 工具体验 | 无分页、无聚合、无继承查询、标注错误 | ❌ **不及格** |

**判断：能力已达标，接口设计未达标。** 从"能用"到"好用"的差距，
几乎全部集中在 `src/mcp/` 这 414 行——这是好消息，意味着优化面很小、风险很低。

工作量估计：核心问题（P1+P2+P3+P4）用 3 个提交可解决，不触碰 `asc_core`。

## 五、后续优化方向（按优先级）

### 阶段一：让 Agent 吞得下（解决 P1）

1. **给所有列表类工具加 `limit` / `offset`**，默认 `limit=200`，返回结构改为：
   ```json
   { "total": 95981, "returned": 200, "offset": 0, "truncated": true, "items": [...] }
   ```
   关键是把 `total` 一起返回，让 Agent 知道"还有多少没看到"，而不是盲猜。

2. **大结果默认走 `output`，返回摘要而非全文**
   超过阈值（如 256 KB）时自动落盘，text content 只返回 `total / path / preview`。

### 阶段二：让 Agent 少绕路（解决 P2）

3. **补 `extends` / `impl` 到 `findrefs`**（CLI 已有实现，只需透传，成本最低）
4. **新增 `overview` 聚合工具**：
   ```json
   { "package": "...", "activities": [...], "permissions": [...],
     "dex_count": 2, "class_count": 14116, "native_libs": [...] }
   ```
   一次调用替代现在 3–4 次。
5. **新增 `search` 统一入口**：一个 query 描述符覆盖 string/type/method/field/class/method-body，
   返回结果带定位信息（dex + class + method），便于链式 `getclass`。

### 阶段三：修正契约语义（解决 P3+P4）

6. **按参数动态计算 annotations**：无 `output` → `read_only=true, destructive=false`；
   有 `output` → `destructive=true`。
7. **`output` 模式不再返回空串**，返回 `{ "written": "/path", "count": N }`。
8. **工具描述补上"典型用法"**，当前描述过短（如 `"List string pool values from every DEX in an APK."`），
   缺少"何时该用我、输出多少条、怎么分页"的指引——这对 Agent 选择工具影响很大。

### 阶段四（可选，架构决策）

9. 若要实现跨调用缓存，需把 `spawn_blocking(CLI)` 改为**进程内直接调用 `asc_core`**。
   代价：MCP 与 CLI 行为可能分叉，需要专门的一致性测试。
   **建议暂不做**——当前无状态设计是项目卖点，且实测代价很低。

## 六、建议的下一步

阶段一（P1 分页 + total 语义）性价比最高，且完全不触碰核心逻辑。
建议先做这一项，然后用同一份 `测试.apk` 复测，验证 Agent 侧上下文占用能降一个数量级。

阶段二的 `extends/impl` 透传成本极低（CLI 已实现），可以顺带一起做。

## 附：实测命令留存

```bash
# 在 10.0.0.131 上
cd /opt/src/PeiQi-Rust-ASC
./target/release/rust_ASC getmanifest /opt/samples/测试.apk
./target/release/rust_ASC listclass  /opt/samples/测试.apk | wc -l   # 14116
./target/release/rust_ASC listmethod /opt/samples/测试.apk | wc -l   # 95981
./target/release/rust_ASC liststring /opt/samples/测试.apk | wc -l   # 146968
./target/release/rust_ASC getclass   /opt/samples/测试.apk com.kuaizhou.jiasuqi.ui.activity.InitActivity
```
