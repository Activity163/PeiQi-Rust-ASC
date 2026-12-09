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
| `getclass` | 反编译单个类；`focus` 可只留相关方法 | 全文源码 |

`listclass` / `listmethod` / `liststring` / `findrefs` 四个列表工具支持 `limit` / `offset` 分页（详见第 4 章）。
`getclass` 是单文档工具，不分页，但支持 `focus` 做方法级过滤（详见第 8 章）。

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
total: 13578
written: /tmp/rust_ASC/liststring-44c5e322daffcd3a.txt
bytes: 601609
note: the result was larger than the inline limit, so the full listing was written to the path above.
```

此时应读取该文件，或者加 `filter` 缩小查询。

**文件名带查询指纹。** 路径形如 `liststring-<hash>.txt`，hash 由该次调用的查询参数算出，
因此：

- 同一查询重跑 → 落到同一个文件（覆盖写，不堆积垃圾）
- 不同查询 → 落到不同文件，**不会互相覆盖**

这对并行调用很重要：早期版本固定用 `liststring.txt`，两个并发查询会互相踩掉结果。
指纹只用于在当前进程生命周期内区分调用，不需要跨进程稳定。

### 4.4 二进制字符串的净化

DEX 的字符串池里有大量**二进制内容**：protobuf 序列化数据、变长整数、混淆块。
它们本身完全合法，但直接返回就是一堆不可读的控制字符——实测可达条目的 **48%–74%**。

MCP 层会在分页输出里把这些字符转成 `\xNN` 转义：

```
\x02\x18\x02
\x02\x08\x03\x08æ\x01\x18\x002\x020\x01J\x17\x10\x05...
```

并在末尾说明：

```
note: 30 entries contained non-printable bytes, shown as \xNN escapes.
      The raw bytes are unchanged in the full listing.
```

**为什么不直接丢弃**：丢弃会改变条数和分页偏移，也会掩盖"这里有二进制数据"这个信息。
转义既保留了字节本身，又让结构可见。

> **落盘文件（`output` / 自动 spill）保留原始字节**，不做转义。
> 需要精确分析二进制内容时，读文件即可。

### 4.5 效果实测量化

同一份 20 MB APK，改造前后单次响应体积：

| 工具 | 改造前 | 改造后 | 降幅 |
|---|---|---|---|
| `listmethod` | 9,398,812 B | 13,985 B | **99.9%** |
| `liststring` | 5,379,564 B | 6,873 B | **99.9%** |
| `listclass` | 736,644 B | 11,150 B | **98.5%** |

改造前一次 `listmethod` 会直接撑爆多数模型的上下文窗口；现在稳定在十几 KB。

**超大包压测**（161 MB / 9 DEX / 64,950 类 / 405,465 方法）：

| 调用 | 耗时 | 响应体 |
|---|---|---|
| `overview` | 272 ms | 21 KB |
| `listclass`（一页）| 17 ms | 276 B |
| `listmethod`（一页）| 76 ms | 482 B |
| `findrefs string` | 22 ms | — |
| `getclass` + `focus` | 29 ms | 2.4 KB |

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

### 6.1 加固（加壳）APK 的识别

这是 `overview` 最重要的一项保护。加固包会**伪装成健康的小 App**：manifest 正常、
`classes.dex` 存在、几十个类可能看起来也正常。但真实业务代码是运行时解密加载的，
静态一个字节都看不到。

不加提示的话，agent 会照着 manifest 里 200 多个组件名去 `getclass`，然后**全部失败**。

`overview` 在检测到加固时，会在末尾追加警告块：

```
!! PACKED APK — the code below is a stub loader, not the app
packer: NetEase Yidun (dexshell)
evidence: 13 stub classes under com/netease/dexshell
missing_components: 100% of manifest components are not defined in any DEX
stub_class_count: 83 (real code is decrypted at runtime and cannot be read statically)
what_this_means: listclass/listmethod/getclass only see the packer stub. `not found` for a
  business class does not mean the class is absent from the app, only that it is not
  statically visible. Decompiling this APK requires unpacking first (dump the DEX from a
  running process), which is outside what these tools do.
what_is_still_useful: getmanifest (full declared components), liststring on what the stub
  holds, and the native library inventory.
```

**检测依据**（按可靠性排序）：

| 信号 | 说明 | 可靠性 |
|---|---|---|
| manifest 组件缺失率 | 声明的组件有多少不在任何 DEX 里 | 决定性（≥80%）|
| 类数规模 | 超过 2000 类不可能是壳 | 决定性（反向）|
| 壳的类名前缀 | 如 `com/netease/dexshell`、`com/tencent/StubShell` | 触发怀疑 |
| 壳的 native 库 | 如 `libnenn.so`、`libjiagu.so` | 仅辅助 |

> **签名命中不等于加固。** 必须先通过结构验证（`code_is_hidden`）：
> 壳的本质是"代码不在那里"，所以只要这个 App 自己写了足够多的类
> （>2000），或者 manifest 声明的组件基本都在 DEX 里，就**不会**报警——
> 哪怕签名撞上了。
>
> 这条规则来自一次真实误报：一个 40,959 类的游戏加速器因为含有
> `com/baidu/protect/crypto/facect`（4 个人脸加密类）和两个广告 SDK 的
> 混淆库，被误判为百度加固。清理签名表是治标，结构验证才是治本。

> **实测对照**（同一套工具、四个包）：
>
> | APK | 包体积 | 类数 | 组件缺失率 | 判定 |
> |---|---|---|---|---|
> | 未加固 | 20 MB | 14,116 | 1 / 33（3%）| 正常，无警告 |
> | 加固（网易易盾）| 48 MB | 83 | 213 / 213（**100%**）| 加固 |
> | 带安全库但**未加壳** | 161 MB | 64,950 | 正常 | **不报**（正确）|
> | 百度 YBB 加速器 | 88 MB | 40,959 | 正常 | **不报**（正确）|

**后两行是关键反例**：

- 161 MB 那个包带着 `libjybox.so`、`libjypine.so`、`libqyguard.so` 这类"加固"命名的库，
  但 9 个 DEX 共 68 MB 真实代码完好——是运行时保护，不是壳。
- 88 MB 那个包带着 `com/baidu/protect/crypto/facect`（人脸加密）和 `libmaparmor.so`
  （字节广告 SDK 混淆库），早期版本因此**误报**为百度加固。

两个反例共同说明：**库名和包名都不能单独定罪**，必须靠结构验证。

**没有检测到加固时不会输出任何额外内容**，正常包的输出保持干净。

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

### 输出格式：方法带完整签名

`method` / `field` 查询的每行由三段组成：

```
<dex> | <引用方完整描述符> | matched=(<被引用的目标>; ...)
```

这里的关键是**方法描述符带完整 Dalvik 签名**，格式为 `类;->方法名(参数)返回类型`：

```
classes.dex | La/a/a/a/b/g/a;->onCreate(Landroid/os/Bundle;)V | matched=(Landroid/app/Activity;->onCreate(Landroid/os/Bundle;)V; ...)
classes.dex | La/a$a;-><init>(Le/d;Ljava/lang/String;)V | matched=(Ljava/lang/Object;-><init>()V)
classes.dex | La/a$b;-><init>()V | matched=(Ljava/lang/Object;-><init>()V)
```

早期版本丢掉了签名，只输出 `La/a/a/a/b/a;-><init>`。后果是**重载无法区分**——上面两个 `<init>` 会变成两条一模一样的字符串，既没法判断是哪一行被引用，也没法把它交给 `getclass` 定位。

有了签名后可以直接链式使用：

```
1. findrefs method <init>        → 得到 La/a$a;-><init>(Le/d;Ljava/lang/String;)V
2. getclass  La/a/a/a/b/a;       → 反编译该类
3. getclass  ... focus=<符号>    → 只看相关方法
```

> 复制描述符时**连同分号一起复制**（`La/a/a/a/b/a;`）。`getclass` 同时接受点号类名（`a.a.a.a.b.a`）和 Dalvik 描述符（`La/a/a/a/b/a;`），但描述符是零歧义的。

---

## 8. `getclass` 的 `focus`：只看你关心的那个方法

一个类反编译出来常有几十到上百 KB。真正要看的往往只是其中两三个方法，其余全是不相关的噪音。

`focus` 参数让 `getclass` 只保留**方法体里出现过指定字符串**的方法：

```json
{
  "apk_path": "/path/app.apk",
  "class_name": "Landroidx/appcompat/app/AppCompatDelegateImpl;",
  "focus": "dispatchKeyEvent"
}
```

返回：

```
focus: dispatchKeyEvent
matched_methods: 1
dropped_methods: 99
---
package androidx.appcompat.app;
 class AppCompatDelegateImpl extends ... {
    /* 类头与全部字段都保留 */
    ...
    public boolean dispatchKeyEvent(android.view.KeyEvent p1)
    {
        ...
    }
}
```

### 规则

- **匹配方式**：大小写敏感的**纯子串**匹配，逐方法判定。命中一个方法不会带出无关方法。
- **始终保留**：包名行、类声明行、全部字段声明。这些是理解命中方法的上下文，体积也小。
- **注解跟随方法**：`@Signature(...)` 这类注解行会跟着它的方法一起输出。
- **能匹配什么**：任意字符串——字符串常量片段、字段名、方法名、类型名皆可。
- **无命中时**：不返回空页面，而是给一句提示，建议先用 `findrefs` 定位符号在哪个类。

### 实测效果

| 类 | 完整大小 | `focus` 后 | 降幅 |
|---|---|---|---|
| `BoosterEngine`（focus: `stopVpn`）| 320 KB | 6.1 KB | **98.1%** |
| `BoosterEngine`（focus: `startVpn`）| 320 KB | 32.9 KB | **89.7%** |
| `BoosterEngine`（focus: `initSdk`）| 320 KB | 34.7 KB | 89.2% |
| `AppCompatDelegateImpl`（focus: `dispatchKeyEvent`）| 91 KB | 4.5 KB | **95.1%** |
| 同上（focus: `findViewById`，命中 8 个方法）| 91 KB | 18 KB | 79.8% |

> **`focus` 只在 MCP 层可用，CLI 的 `getclass` 没有这个参数**（传 `--focus` 会报
> `unexpected argument`）。想用这个能力必须走 `rust_ASC mcp`。
> 实测一个 320 KB / 244 方法的类，指定 `stopVpn` 后只剩 6 KB，且耗时不变（46–53 ms）。

### 什么时候用

- ✅ 已经从 `findrefs` 知道符号名，想看在某个类里的具体用法
- ✅ 追踪一个字符串常量（URL、key）被哪个方法处理
- ✅ 大类里只关心个别方法，不想让 90 KB 的无关代码占满上下文

- ❌ 第一次看这个类、需要整体结构 → 不要传 `focus`
- ❌ 符号在别的类里 → 先用 `findrefs`，否则只会得到"无命中"提示

> **`focus` 的输出含 `matched_methods` / `dropped_methods` 两个计数**，用它们判断过滤是否合理：`matched_methods` 太大（比如 50）说明关键词太宽泛；为 0 说明关键词错了或符号不在这个类。

---

## 9. 推荐分析流程

```
1. overview                → 知道包名、组件、混淆程度，以及「是否加固」
2. getmanifest             → 需要完整清单或深层 intent-filter 时
3. findrefs                → 从"线索"入手：URL、密钥、方法名、接口实现
4. listclass --prefix      → 锁定业务包
5. getclass                → 读具体实现
```

**原则：从聚合到具体，每次调用都要能缩小范围。** 不要在第 1 步就 `listmethod` 全量。

> **第 1 步如果看到 `!! PACKED APK`，就到此为止。**
> 后面的步骤对这个包没有意义——`listclass` / `getclass` 只能看到壳。
> 这时应该改用 `getmanifest` 看声明结构、`liststring` 看壳里残留的线索，
> 或者转向动态脱壳。继续硬查只会得到一连串 `not found`。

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

## 10. 错误处理

失败时返回 `isError: true`，`text` 字段是 CLI 的 stderr。

**错误信息带可执行的下一步**，因为 agent 拿到裸报错不知道该往哪修：

| 场景 | 返回 |
|---|---|
| APK 路径不存在 | `APK not found: /path/x.apk` + `hint: the path is resolved on the machine running this tool, not on the client...` |
| 路径是目录 | `APK path is a directory: /path/x` + `hint: pass the .apk file itself, not the folder...` |
| APK 是 0 字节 | `APK is empty: ...` + `hint: the file is 0 bytes, so the download or copy did not complete.` |
| 权限不足 | `APK is not readable: ...` + `hint: check file permissions...` |
| 类不存在（**加固包**）| `Class Lx; not found in APK.` + `likely cause: this APK is packed with <壳名>, so only the stub loader is present...` |
| 类不存在（正常包）| `Class Lx; not found in APK.` |
| 参数非法 | `invalid arguments: unknown field 'bogus', expected one of ...` |

一次调用失败不影响后续调用，服务保持可用。

> **关于"文件不存在"的历史问题**：早期版本里，`getclass` 对"文件打不开"和"类不存在"
> 会返回**同一句** `Class Lx; not found in APK.`，因为底层把 I/O 错误直接丢成了 `None`。
> 结果是把"路径写错"误导成"类名写错"，方向完全跑偏。现在前置校验会明确区分四类文件问题。

---

## 11. 与 CLI 的关系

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

## 12. 已知限制

1. **无跨调用缓存**：每次调用重新 mmap + 解析。
2. **无 `export` 工具**：MCP 只有查询能力，没有批量导出。
3. **`extends` / `impl` 不支持 `fuzzy_class`**：需要精确类名或描述符。
4. **字符串查询大小写敏感**：`findrefs string` 区分大小写；
   `liststring --filter` 不区分。两者行为不同，注意区分。
5. **加固 APK 无法静态分析**：这是工具的本质限制，不是 bug。加固包的代码在运行时
   解密，静态只能看到壳。`overview` 会明确告警，但工具本身**不提供脱壳能力**。
   需要脱壳请用动态方案（Frida dump DEX 等），脱壳后再用本工具分析。
6. **加固检测基于签名**：只认识清单里列出的那批壳。如果遇到未知壳、
   或者 RASP 类保护（只保护不加密），可能不会告警。此时可人工核对：
   `listclass` 的类数是否远小于 manifest 声明的业务规模。

---

## 13. 故障排查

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
| `class_name` | string | 是（点号类名或 Dalvik 描述符） |
| `thread` | int | 否 |
| `output` | string | 否 |
| `focus` | string | 否（大小写敏感子串，只留命中方法） |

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
