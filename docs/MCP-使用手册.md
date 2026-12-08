# rust_ASC MCP 使用手册

面向使用者的完整指南。`rust_ASC mcp` 把反编译和交叉引用查询暴露为 MCP 工具，
供 Agent 或任何 MCP 客户端直接调用。

---

## 1. 它是什么

`rust_ASC` 是一个**无状态**的 Android APK/DEX 反编译器。它不建索引、不写缓存，
每次查询直接 mmap APK、只解压需要的 DEX、并行搜索。

MCP 模式让 Agent 通过标准 stdio 协议使用这些能力，无需拼命令行。

**典型耗时（20 MB / 2 DEX / 14116 类的真实 APK，8 核机器）：**

| 操作 | 耗时 |
|---|---|
| `overview` | 45 ms |
| `listclass` 一页 | 14 ms |
| `listmethod` 一页 | 34 ms |
| `getclass` 单类反编译 | 89 ms |
| `findrefs` | 15–17 ms |

---

## 2. 安装与配置

### 2.1 构建

```bash
git clone --recurse-submodules https://github.com/Activity163/PeiQi-Rust-ASC.git
cd PeiQi-Rust-ASC
cargo build --release --locked
```

产物：`target/release/rust_ASC`（Windows 为 `rust_ASC.exe`）。

需要 Rust 稳定版（支持 edition 2024，即 rustc ≥ 1.85）和一个 C 编译器。

### 2.2 注册到 MCP 客户端

```json
{
  "mcpServers": {
    "asc": {
      "command": "/absolute/path/to/rust_ASC",
      "args": ["mcp"]
    }
  }
}
```

**必须是绝对路径。** 服务端通过 `current_exe()` 定位自身来派生子进程，相对路径会失败。

### 2.3 路径语义

所有 `apk_path` / `output` 都相对于 **MCP 服务端所在机器**的文件系统解析，
不是客户端机器。如果服务端跑在远端，路径要写远端可见的路径。

---

## 3. 工具清单

七个工具，全部标注为**只读**（`readOnlyHint: true`）。只有显式传 `output`
的调用会产生文件写入。

| 工具 | 用途 | 输出形态 |
|---|---|---|
| `overview` | 一次拿到 APK 全貌 | 固定摘要 |
| `getmanifest` | 解码 AndroidManifest.xml | 全文 XML |
| `listclass` | 列所有类描述符 | **分页** |
| `listmethod` | 列所有已定义方法 | **分页** |
| `liststring` | 列字符串池 | **分页** |
| `findrefs` | 交叉引用查找 | **分页** |
| `getclass` | 反编译单个类 | 全文源码 |

---

## 4. 分页机制（重点）

`listclass` / `listmethod` / `liststring` / `findrefs` 四个工具支持分页。

### 4.1 参数

| 参数 | 默认 | 说明 |
|---|---|---|
| `limit` | 200 | 本页最多返回多少条 |
| `offset` | 0 | 跳过多少条 |

### 4.2 返回格式

```
total: 95981
returned: 200
offset: 0
truncated: true
next_offset: 200
hint: call again with offset=200 to continue
---
Lcom/example/Main;->onCreate(Landroid/os/Bundle;)V
...
```

字段含义：

- `total` —— 结果总条数（精确值，不是估算）
- `returned` —— 本页实际条数
- `offset` —— 本页起始偏移
- `truncated` —— 后面是否还有
- `next_offset` —— 下一页该传的值（仅 `truncated=true` 时出现）

**关键：先读 `total`。** 如果 `total` 是 200000，不要盲目翻 1000 页，
应该先用 `filter` / `class_name` / `prefix` 缩小范围。

### 4.3 超长结果自动落盘

即使单页内容超过约 96 KB（例如字符串字面量极长），也不会直接塞回上下文，
而是写入临时文件：

```
total: 146968
written: /tmp/rust_ASC/liststring.txt
bytes: 3655063
note: the result was larger than the inline limit, so the full listing was written to the path above.
```

此时应读取该文件，或者加 `filter` 缩小查询。

### 4.4 效果实测量化

同一份 20 MB APK，改造前后单次响应体积：

| 工具 | 改造前 | 改造后 | 降幅 |
|---|---|---|---|
| `listmethod` | 9,398,812 B | 13,985 B | **99.9%** |
| `liststring` | 5,379,564 B | 6,873 B | **99.9%** |
| `listclass` | 736,644 B | 11,150 B | **98.5%** |

改造前一次 `listmethod` 会直接撑爆多数模型的上下文窗口；现在稳定在十几 KB。

---

## 5. `output` 参数（落盘模式）

五个工具（`getclass`、`getmanifest`、`listclass`、`listmethod`、`liststring`、`findrefs`）
支持 `output`，把**完整结果**写入指定文件。

### 5.1 列表类工具

```json
{"apk_path": "/path/app.apk", "output": "/tmp/methods.txt"}
```

返回：

```
written: /tmp/methods.txt
total: 95981
bytes: 9302740
```

`total` 与 `bytes` 是**真实值**，可直接用于判断是否拿到了完整数据。

### 5.2 单文档工具

`getclass` / `getmanifest`：

```json
{"apk_path": "/path/app.apk", "class_name": "com.example.Main", "output": "/tmp/Main.java"}
```

返回：

```
written: /tmp/Main.java
bytes: 30314
```

### 5.3 何时用 output 而不是分页

- 需要完整清单做本地处理（`grep`、脚本分析）→ 用 `output`
- 只需要看前若干条、或需要在对话里推理 → 用分页
- **注意：** `output` 会覆盖已存在的文件

> 设计说明：早期版本在 `output` 模式下返回空字符串，调用方无法区分
> "写入成功但没有结果" 和 "查询无结果"。现已改为返回写入路径与统计。

---

## 6. `overview`：默认第一站

分析任意 APK，**第一步应该调 `overview`**，而不是直接 `listclass`。

```json
{"apk_path": "/path/app.apk"}
```

返回样例：

```
package: com.kuaizhou.jiasuqi
version_name: 2.1.1
version_code: 211
min_sdk: 22
target_sdk: 33
dex_count: 1
class_count: 14116

activities (dot names as declared in the manifest):
  com.kuaizhou.jiasuqi.ui.activity.HomeActivity
  com.kuaizhou.jiasuqi.ui.activity.AboutMeActivity
  ...
services:
  ...
providers:
  ...
permissions:
  android.permission.READ_EXTERNAL_STORAGE
  ...

native_libs:
  libBugly_Native.so (arm64-v8a)
  libhisec.so (arm64-v8a)
  ...

package_prefixes (top subpackages, class counts):
   4821  a.a.a
    995  com.kuaizhou.jiasuqi
    ...
```

**`package_prefixes` 特别有用**：能立刻看出混淆程度（`a.a.a` 占大头说明重度混淆），
以及真正的业务包在哪。

一次 `overview`（约 3 KB、45 ms）可以替代 3–4 次其他调用。

---

## 7. `findrefs`：交叉引用

六种 `query.kind`：

| kind | 含义 | 参数 |
|---|---|---|
| `string` | 谁引用了某字符串常量 | `value` |
| `type` | 谁引用了某类型 | `value`（Dalvik 描述符子串） |
| `method` | 谁调用了某方法 | `name` / `class_name` / `fuzzy_class` |
| `field` | 谁访问了某字段 | `name` / `class_name` / `fuzzy_class` |
| `extends` | 谁继承了某类 | `value` |
| `impl` | 谁实现了某接口 | `value` |

### 示例

查找所有 `Activity` 子类：

```json
{"apk_path": "/path/app.apk", "query": {"kind": "extends", "value": "android.app.Activity"}}
```

返回：

```
total: 6
returned: 6
offset: 0
truncated: false
---
classes.dex | La/a/a/a/b/g/a; extends Landroid/app/Activity;
classes.dex | Lcn/com/chinatelecom/account/sdk/ui/PrivacyWebviewActivity; extends Landroid/app/Activity;
...
```

查找 Runnale 实现者（691 个，已分页）：

```json
{"apk_path": "/path/app.apk", "query": {"kind": "impl", "value": "java.lang.Runnable"}}
```

> `extends` / `impl` 在早期 MCP 版本中不可用（仅 CLI 有），现已补齐。

---

## 8. 推荐分析流程

```
1. overview                → 知道包名、组件、混淆程度
2. getmanifest             → 需要完整清单或深层 intent-filter 时
3. findrefs                → 从"线索"入手：URL、密钥、方法名、接口实现
4. listclass --prefix      → 锁定业务包
5. getclass                → 读具体实现
```

**原则：从聚合到具体，每次调用都要能缩小范围。** 不要在第 1 步就 `listmethod` 全量。

### 实战示例：追踪网络请求

```jsonc
// 1. 先看全貌
{"name": "overview", "arguments": {"apk_path": "/path/app.apk"}}

// 2. 找 URL 线索
{"name": "findrefs", "arguments": {
  "apk_path": "/path/app.apk",
  "query": {"kind": "string", "value": "https://api"}
}}

// 3. 读命中位置的类（结果里有 dex | 类名 | 方法名）
{"name": "getclass", "arguments": {
  "apk_path": "/path/app.apk",
  "class_name": "com.example.net.NetworkHelper"
}}
```

---

## 9. 错误处理

失败时返回 `isError: true`，`text` 字段是 CLI 的 stderr：

| 场景 | 返回 |
|---|---|
| 文件不存在 | `Error: cannot open APK: No such file or directory (os error 2)` |
| 参数非法 | `invalid arguments: unknown field 'bogus', expected one of ...` |
| 类不存在 | `Error: Class Lcom/x/Y; not found in APK.` |

一次调用失败不影响后续调用，服务保持可用。

---

## 10. 与 CLI 的关系

MCP 是 CLI 的**薄适配层**：每次工具调用派生一个 CLI 子进程。
好处是行为与命令行严格一致；代价是无法跨调用缓存状态。

**因此：** 同一 APK 反复查询时，不要期望有缓存加速（实测 page cache 命中后
单次仍只有 13–17 ms，这个代价可以接受）。

CLI 独有的能力：`export`（全量导出伪代码）。MCP 未暴露，因为它的输出是
整个目录，不适合对话场景。需要时直接跑命令行：

```bash
rust_ASC export app.apk output_dir
```

---

## 11. 已知限制

1. **无跨调用缓存**：每次调用重新 mmap + 解析。
2. **无 `export` 工具**：MCP 只有查询能力，没有批量导出。
3. **`extends` / `impl` 不支持 `fuzzy_class`**：需要精确类名或描述符。
4. **字符串查询大小写敏感**：`findrefs string` 区分大小写；
   `liststring --filter` 不区分。两者行为不同，注意区分。
5. **输出文件名固定**：自动落盘使用 `/tmp/rust_ASC/<tool>.txt`，
   并发调用同一工具会互相覆盖。

---

## 12. 故障排查

**工具调用无响应**
确认客户端传的是绝对路径，且 `rust_ASC mcp` 单独运行不报错：

```bash
echo '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{
  "protocolVersion":"2024-11-05","capabilities":{},
  "clientInfo":{"name":"t","version":"1"}}}' | ./rust_ASC mcp
```

应返回 `serverInfo.name = "rust_ASC"`。

**结果被截断**
读 `truncated` 字段。若为 `true`，用 `next_offset` 继续翻页。

**想确认版本**
`initialize` 响应里的 `serverInfo.version`（当前 `0.1.0`）。

---

## 附录：工具输入 schema 速查

### overview
| 字段 | 类型 | 必填 |
|---|---|---|
| `apk_path` | string | 是 |
| `thread` | int | 否 |

### getmanifest
| 字段 | 类型 | 必填 |
|---|---|---|
| `apk_path` | string | 是 |
| `output` | string | 否 |

### getclass
| 字段 | 类型 | 必填 |
|---|---|---|
| `apk_path` | string | 是 |
| `class_name` | string | 是 |
| `thread` | int | 否 |
| `output` | string | 否 |

### listclass
| 字段 | 类型 | 必填 |
|---|---|---|
| `apk_path` | string | 是 |
| `prefix` | string | 否 |
| `thread` | int | 否 |
| `output` | string | 否 |
| `limit` | int | 否（默认 200） |
| `offset` | int | 否（默认 0） |

### listmethod
| 字段 | 类型 | 必填 |
|---|---|---|
| `apk_path` | string | 是 |
| `class_name` | string | 否 |
| `filter` | string | 否（不区分大小写） |
| `thread` | int | 否 |
| `output` | string | 否 |
| `limit` | int | 否（默认 200） |
| `offset` | int | 否（默认 0） |

### liststring
| 字段 | 类型 | 必填 |
|---|---|---|
| `apk_path` | string | 是 |
| `filter` | string | 否（不区分大小写） |
| `thread` | int | 否 |
| `output` | string | 否 |
| `limit` | int | 否（默认 200） |
| `offset` | int | 否（默认 0） |

### findrefs
| 字段 | 类型 | 必填 |
|---|---|---|
| `apk_path` | string | 是 |
| `query` | object | 是 |
| `thread` | int | 否 |
| `output` | string | 否 |
| `limit` | int | 否（默认 200） |
| `offset` | int | 否（默认 0） |

`query` 按 `kind` 分派：

```jsonc
{"kind": "string",  "value": "..."}
{"kind": "type",    "value": "..."}
{"kind": "extends", "value": "..."}
{"kind": "impl",    "value": "..."}
{"kind": "method",  "name": "...", "class_name": "...", "fuzzy_class": false}
{"kind": "field",   "name": "...", "class_name": "...", "fuzzy_class": false}
```
