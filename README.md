# rust_ASC

**rust_ASC 是一个无状态的 Android APK / DEX 反编译器，用 Rust 编写，交叉引用搜索可达毫秒级。** 它直接查询编译产物本身，不建立全局索引，所以没有预处理、没有磁盘缓存、也没有动辄几 GB 的内存占用。

它是 Python 参考实现 [MG1937/ASC](https://github.com/MG1937/ASC) 的 Rust 版本，保持相同的源码结构、数据结构、控制流与运行时行为。在下面列出的 CLI 负载上，速度约为 Python 版的 **10 倍**。

本项目曾在 Black Hat Europe Arsenal 上做过分享：[Droid ASC: R8 Compiler Optimization as a DeCompiler Primitive](https://blackhat.com/europe/arsenal/schedule/index.html#droid-asc-r8-compiler-optimization-as-a-decompiler-primitive-54834)。

https://github.com/user-attachments/assets/f1f71a75-1eca-4647-89ce-406ed2c63c6b

## 相关仓库

- Python 参考实现：[MG1937/ASC](https://github.com/MG1937/ASC)
- Rust 实现：[MG1937/rust_ASC](https://github.com/MG1937/rust_ASC)
- 全 APK 伪代码导出器：[MG1937/radguard](https://github.com/MG1937/radguard)

## 功能

- 在 APK 的全部 DEX 中搜索字符串、类型、方法、字段的代码引用。
- 直接从 APK 定位并反编译单个类。
- 列出类与已定义方法，解码 `AndroidManifest.xml`。
- 借助 [MG1937/radguard](https://github.com/MG1937/radguard) 的公开接口，导出整个 APK 每一类的伪代码。
- 支持多 DEX 的 APK 与 DEX 041 逻辑容器。
- 内存映射访问 APK，不使用任何磁盘缓存。
- 通过 stdio 把 CLI 查询能力以 MCP 工具的形式暴露出来。

## 为什么快

- 设计上无状态：不预处理、不建全局索引、不写磁盘缓存。
- APK 以内存映射方式打开，只对查询真正需要的 DEX 条目做解压。
- 跨 DEX 扫描并行执行，几十个 DEX 的搜索仍停留在毫秒级。
- R8 的输出本身已高度结构化，搜索直接跳到候选偏移，不需要重建臃肿的交叉引用数据库。
- 命中之后，rust_ASC 在内存中重建一个最小的自洽 DEX，立即反编译。

## 构建

`radguard` 是一个 Git 子模块，克隆时要一并拉取：

```bash
git clone --recurse-submodules https://github.com/MG1937/rust_ASC.git
cd rust_ASC
cargo build --release
```

已有本地检出的，补一次子模块初始化即可：

```bash
git submodule update --init --recursive
cargo build --release
```

MCP 默认启用。若只想构建原始 CLI：

```bash
cargo build --release --no-default-features
```

产物路径：

```text
target/release/rust_ASC
```

Windows 下产物名为 `rust_ASC.exe`。

## 让 AI 帮你安装这个 MCP

下面这段提示词可以直接丢给任意支持 MCP 的 AI 客户端（Claude Code、Cursor、Cline、WorkBuddy 等），它会把克隆、编译、配置全部做完：

```text
帮我安装 rust_ASC 这个 Android 反编译器，并接入你的 MCP。

要求：
1. 选一个合适的目录，执行
   git clone --recurse-submodules https://github.com/Activity163/PeiQi-Rust-ASC.git
2. cd 进去执行 cargo build --release
   （需要 Rust 1.85+ 和 C 编译器；缺哪个先帮我装）
3. 把下面这个配置写进你的 MCP 配置文件，
   并把 command 换成本机实际产物的绝对路径：
   {"mcpServers":{"asc":{"command":"/abs/path/target/release/rust_ASC","args":["mcp"]}}}
4. 重启 MCP 服务，然后调用 asc 的 overview 工具，
   传一个真实 APK 的路径，确认能正常返回。
5. 把最终产物路径和验证结果告诉我。
```

如果你不想让 AI 代劳，手动两步就能完成：

```bash
git clone --recurse-submodules https://github.com/Activity163/PeiQi-Rust-ASC.git
cd PeiQi-Rust-ASC && cargo build --release
```

然后把产物路径填进 MCP 客户端配置（见[接入 MCP](#接入-mcp)）。

## 命令行用法

`getclass`、`listclass`、`listmethod`、`liststring`、`findrefs`、`export` 的线程控制方式完全一致：

- 只用 `--thread <N>`。
- `--thread` 紧跟子命令之后。
- 不指定时，使用 Rust `available_parallelism()` 的返回值。

```bash
# 搜索某个字符串的全部代码引用。
rust_ASC findrefs --thread 10 --debug app.apk string https://

# 搜索类型、方法、字段。
rust_ASC findrefs --thread 10 app.apk type com.example.Main
rust_ASC findrefs --thread 10 app.apk method onCreate --class com.example.Main
rust_ASC findrefs --thread 10 app.apk field apiKey --class com.example.Main

# 搜索子类或接口实现。
rust_ASC findrefs --thread 10 app.apk extends android.app.Activity
rust_ASC findrefs --thread 10 app.apk impl android.os.IInterface

# 把 --class 当作描述符子串做模糊匹配，而不是精确类名。
rust_ASC findrefs --thread 10 app.apk method notify --class poc --fuzzy-class

# 从 APK 反编译单个类。
rust_ASC getclass --thread 10 --debug app.apk com.example.Main
rust_ASC getclass --thread 10 app.apk com.example.Main -o Main.java

# 列出所有类，可用包名/类名前缀过滤。
rust_ASC listclass --thread 10 app.apk
rust_ASC listclass --thread 10 --prefix com.example app.apk

# 只列方法定义，不反编译，可按类名/方法名过滤。
rust_ASC listmethod --thread 10 app.apk
rust_ASC listmethod --class com.example.Main -f onCreate app.apk
rust_ASC listmethod app.apk -o methods.txt

# 列出字符串池内容，可按子串过滤。
rust_ASC liststring --thread 10 app.apk
rust_ASC liststring -f https app.apk
rust_ASC liststring app.apk -o strings.txt

# 解码 AndroidManifest.xml。
rust_ASC getmanifest app.apk -o AndroidManifest.xml

# 导出每一类的伪代码到指定输出目录。
rust_ASC export --thread 10 --debug app.apk output
```

`findrefs` 的查询类型可以是 `string`、`type`、`extends`、`impl`、`method`、`field`。其中 `extends` 和 `impl` 输出匹配到的类的描述符，其余输出引用它的方法。对 `method` 和 `field`，`--class` 是精确的点分名或 Dalvik 描述符，加 `--fuzzy-class` 则改为大小写敏感的子串匹配。`-o` 会同时把结果写入文件。

`listmethod` 每行输出一个 Dalvik 方法描述符，例如 `Lcom/example/Main;->onCreate(Landroid/os/Bundle;)V`。它只列 class data 中真正定义的方法，顺序为 DEX / 类 / 声明顺序，重复项保留。`--class` 接受精确点分名或描述符，`-f` 是大小写不敏感的方法名子串。`-o` 写入文件而非 stdout。

`liststring` 每行输出一个字符串池的值，直接来自 DEX 字符串表，包括没有任何引用的字面量。顺序为 DEX 中央目录顺序加字符串索引顺序，跨 DEX 的重复项保留。`-f` 是大小写不敏感的子串过滤，而 `findrefs string` 是大小写敏感的。`-o` 写入文件而非 stdout。含换行的值会占多行。

`export` 在输出目录下按包路径为每一类写一个 `.java` 伪代码文件，内部复用 [MG1937/radguard](https://github.com/MG1937/radguard) 的并行 APK 处理管线。`--debug` 打印导出生命周期日志。

## 接入 MCP

`rust_ASC mcp` 启动一个 stdio MCP 服务，把 CLI 能力暴露为 7 个工具。

| 工具 | 用途 |
|---|---|
| `overview` | 一次调用给出包名、版本、组件、权限、DEX 数、类数、native 库，并在疑似加固时告警。**建议第一个调用。** |
| `getmanifest` | 解码 `AndroidManifest.xml` 为格式化 XML |
| `getclass` | 反编译单个类；`focus` 参数可只保留提及某字符串的方法 |
| `listclass` | 列出所有类描述符，支持 `prefix` 过滤与分页 |
| `listmethod` | 列出已定义方法描述符，支持 `class_name` / `filter` 与分页 |
| `liststring` | 列出字符串池内容，支持 `filter` 与分页 |
| `findrefs` | 交叉引用查询，`kind` 支持 `string` / `type` / `method` / `field` / `extends` / `impl` |

所有工具都带 `readOnlyHint: true`，不会修改任何文件。为了不撑爆 agent 的上下文，MCP 层额外做了三件事：

- **分页**：列类/列方法/列字符串/找引用都返回 `{total, returned, offset, truncated, next_offset}` 头部，单页默认 200 条。
- **超限落盘**：结果超过 96 KB 时自动写入临时文件，响应里只给路径、字节数和收窄建议。
- **二进制净化**：字符串池里混入的控制字符转义为 `\xNN`，原始字节在落盘文件中保持不变。

配置示例（把 `command` 换成本机实际产物的绝对路径）：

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

> 详细使用说明（分页契约、`focus` 用法、加固识别、错误处理、推荐分析流程）见 [`docs/MCP-使用手册.md`](docs/MCP-使用手册.md)。

## 基准测试

### rust_ASC 对比 JADX

相同负载。JADX 数据来自 ASC 的基准测试套件。

**全局字符串交叉引用搜索**

| | TelegramX (59 MB) | WhatsApp (130 MB) | Grab (228 MB) | TencentQQ (318 MB) |
| --- | ---: | ---: | ---: | ---: |
| rust_ASC | 55 ms | 67 ms | 118 ms | 136 ms |
| JADX | 20 s | 32 s | 2m14s | 8m2s |

全局字符串引用搜索场景下，rust_ASC 比 JADX 快 **364 倍到 3,544 倍**。

**单类反编译**

| | TelegramX (59 MB) | WhatsApp (130 MB) | Grab (228 MB) | TencentQQ (318 MB) |
| --- | ---: | ---: | ---: | ---: |
| rust_ASC | 79 ms | 70 ms | 111 ms | 118 ms |
| JADX | 6 s | 15 s | 37 s | 1m32s |

单类反编译场景下，rust_ASC 比 JADX 快 **76 倍到 780 倍**。

**CLI 峰值内存**

| | TelegramX (59 MB) | WhatsApp (130 MB) | Grab (228 MB) | TencentQQ (318 MB) |
| --- | ---: | ---: | ---: | ---: |
| rust_ASC | 32 MB | 116 MB | 358 MB | 443 MB |
| JADX | 1,016 MB | 2.1 GB | 7.1 GB | 13.2 GB |

CLI 场景下，rust_ASC 的内存占用比 JADX 低 **19 倍到 32 倍**。

**磁盘缓存**

| | TelegramX | WhatsApp | Grab | TencentQQ |
| --- | ---: | ---: | ---: | ---: |
| rust_ASC | 0 MB | 0 MB | 0 MB | 0 MB |
| JADX | 119 MB | 30 MB | 127 MB | 322 MB |

rust_ASC 全程驻留内存、零磁盘缓存，而 JADX 最多会写出 322 MB。

因为每次查询都是无状态的，一个 agent 可以同时分析成百上千个 APK，在性能较弱的机器上同样可行。

### rust_ASC CLI 明细

以下测量均使用 CLI 命令，无缓存、无预处理，直接搜索字符串 `https://` 的全部代码引用。

| APK | APK 体积 | CLI 字符串引用搜索 | CLI 单类反编译 | CLI 峰值 RSS | 持久缓存 |
| --- | ---: | ---: | ---: | ---: | ---: |
| TelegramX | 59 MB | 55 ms | 79 ms — `com.coremedia.iso.boxes.AlbumBox` | 32 MB | 0 MB |
| WhatsApp | 130 MB | 67 ms | 70 ms — `com.whatsapp.apollo.Apollo` | 116 MB | 0 MB |
| Grab | 228 MB | 118 ms | 111 ms — `com.grab.arrears.view.ArrearsPickUpDropOffView` | 358 MB | 0 MB |
| TencentQQ | 318 MB | 136 ms | 118 ms — `com.tencent.icgame.game.trtc.roomservice.voiceroom.a.b` | 443 MB | 0 MB |

- **CLI 字符串引用搜索**：不依赖缓存与预处理，直接从 APK 搜索 `https://` 的全部代码引用。
- **CLI 单类反编译**：直接从 APK 定位并反编译指定类。
- **持久缓存**：命令结束后工具写入磁盘的缓存体积。

## 全 APK 伪代码导出基准

全 APK 伪代码导出由 [MG1937/radguard](https://github.com/MG1937/radguard) 的公开接口 `export_to_directory` 提供，复用其共享的并行 APK 导出管线。以下基准完整反编译 **TencentQQ.apk**（383 MB，41 个 DEX）。

| 工作线程 | 实际耗时 | 相对 8 线程加速比 | 说明 |
| ---: | ---: | ---: | --- |
| 8 | 7.4 s | 1.00× | 725% CPU，峰值 RSS 827,840 KiB |
| 16 | 4.17 s | 1.78× | 报告中引用的那次运行 |
| 32 | 2.56 s | 2.89× | 2166% CPU，峰值 RSS 2,639,588 KiB |

工作线程数是导出过程的全局预算。导出器让 APK/DEX 处理与类反编译相互重叠，同时对单个 DEX 内的并发类工作做了上限约束。

## 维护

本仓库是 [MG1937/rust_ASC](https://github.com/MG1937/rust_ASC) 的个人 fork，长期独立维护，并对 MCP 层做了大幅改造。fork 相关的构建点、脚本、CI 约定见 [`MAINTENANCE.md`](MAINTENANCE.md)。

## 许可证

基于 [Apache License 2.0](LICENSE) 授权。
