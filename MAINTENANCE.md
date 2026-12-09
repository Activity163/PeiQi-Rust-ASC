# 维护说明（Fork 自维护）

本仓库是 [`MG1937/rust_ASC`](https://github.com/MG1937/rust_ASC) 的个人 fork，用于独立维护与二次开发。
上游原始说明见 `README.md`；本文只记录 **fork 维护相关的额外约定**。

## 仓库角色

| 远端 | 地址 | 用途 |
|---|---|---|
| `origin` | `git@github.com:Activity163/PeiQi-Rust-ASC.git` | 个人 fork，日常读写 |
| `upstream` | `git@github.com:MG1937/rust_ASC.git` | 上游作者仓库，只做拉取 |

`radguard/` 子模块指向 `MG1937/radguard` 的一个固定提交。子模块内另配了 `upstream`
远端，便于查看可用更新。

## 环境要求

最小依赖，不需要 Python / Node / Android SDK / Gradle：

- 稳定版 Rust 工具链，需支持 **edition 2024**（rustc ≥ 1.85）
- C 编译器（`gcc` / `cc`），`mimalloc` 与 `libdeflate-sys` 会编译 C 代码
- git；首次构建需访问 crates.io

Debian/Ubuntu 最小安装：

```bash
sudo apt install -y build-essential curl git
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
rustup component add clippy
```

### 已验证的主机构建点

`10.0.0.131`（Debian 12，8C / 9G，rustc 1.100.1，gcc 12.2）实测：

| 场景 | 耗时 | 说明 |
|---|---|---|
| 冷克隆含子模块 | **4.8 秒** | 网络正常时 |
| 冷构建（清空 cargo 缓存）| **38–47 秒** | 依赖全量下载 + 编译，产物 3.9 MB |
| 改 `main.rs` 后增量构建 | **15 秒** | 改动 main 会触发全量链接，属于最慢的增量 |
| 无任何改动时构建 | 0.03 秒 | 直接命中缓存 |
| `cargo test --release` | 约 29 秒 | **118 通过 / 0 失败** |
| `cargo clippy --all-targets` | 约 8 秒 | 0 错误，约 20 条 unused 警告 |

**内存注意**：`export` 全量导出的峰值 RSS 与包体积相关，实测值比早期记录低得多：

| APK | 类数 | 耗时 | 峰值 RSS |
|---|---:|---:|---:|
| 40,959 类（84 MB 包）| 40,959 | 0.8 秒 | — |
| 64,950 类（153 MB 包）| 64,950 | 1.3 秒 | **515 MB** |

在 9 GB 机器上跑大 APK 全量导出完全够用。只有在同时并行多个导出任务时，才需要显式限制 `--thread`。

### 本机（Windows）跑不了 cargo

当前开发机的 PATH 里 `cargo` 指向一条**失效路径**，`~/.cargo`、`~/.rustup` 均不存在，
也没有 gcc 或 MSVC 工具集。**所有构建与测试请在 `10.0.0.131` 上执行。**

同步代码到 131 的推荐方式（131 网络不通时用打包）：

```bash
# 本地打包，排除 .git 与 radguard 的大体积测试样本
tar --exclude='.git' --exclude='radguard/.git' --exclude='radguard/tests/fixtures' \
    --exclude='target' --exclude='.workbuddy' -czf /tmp/asc-src.tar.gz .

# 传到远端后单独补一个 sample.dex（编译期 include_bytes! 需要它）
# 注意：radguard/tests/fixtures/sample.dex 不能排除，否则编译直接失败
```

## 本地脚本

```bash
./scripts/build.sh          # cargo build --release --locked
./scripts/check.sh          # clippy + 全量测试，等价于 CI 检查项
./scripts/sync-upstream.sh            # 试运行：报告与上游的差异
./scripts/sync-upstream.sh --apply    # 实际 rebase 到 upstream/main
```

`check.sh` 覆盖的内容与 CI 一致，本地通过后 CI 一般也会通过。完整跑一轮约 **53 秒**。
所有测试用 `dex_fixture` / `zip_fixture` 在内存里合成 DEX 与 APK，**不需要真实 APK 即可跑全量测试**。

> ⚠️ **脚本没有可执行位，直接 `./scripts/check.sh` 会静默失败**（约 2 ms 就退出，不报错也不测试）。
> git 只记录可执行位，但仓库里这些文件是 `100644`，检出后是 `-rw-r--r--`。
> 请统一用 `bash scripts/check.sh` 调用，或先执行一次：
>
> ```bash
> chmod +x scripts/*.sh && git update-index --chmod=+x scripts/*.sh
> ```

> 唯一的测试前置条件：`src/asc_core/utils/decompiler.rs` 里用 `include_bytes!` 引用了
> `radguard/tests/fixtures/sample.dex`，这个文件必须存在于磁盘上，否则**编译阶段**就会失败。

## 持续集成

| 工作流 | 触发条件 | 内容 |
|---|---|---|
| `test.yml` | 推送 `main`/`dev`、PR | ubuntu / windows / macos 三平台 `build --release --locked` + `test --release --locked` |
| `clippy.yml` | 推送 `main`/`dev`、PR | `cargo clippy --release --all-targets --locked` |
| `release.yml` | 打 `v*` 标签或手动触发 | 交叉编译多平台发布件 |

**clippy 门禁策略**：当前仓库存在约 20 条存量 unused 警告。为避免一次性把 CI 打红，
`clippy.yml` 只卡 **deny 级** lint（`uninit_vec` 等）。待存量清理完成后再加 `-D warnings`。

## 已知约束（改动前必读）

1. **依赖方向单向**：`asc_client → asc_core`，反向禁止。`src/asc_client/mod.rs` 头部注释列了
   明确边界与三条禁令（不得新建第二套 APK 扫描管线、`apk/dex_reader` 不得依赖 locator 等）。
2. **无状态设计是核心卖点**：无全局索引、无磁盘缓存、每次查询直接 mmap APK。
   任何引入持久化缓存的改动都会违背项目定位。
3. **`uninit_vec` 的两处 allow 是有意的**：`src/asc_client/apk/loader.rs` 中 `set_len` 前不预清零，
   因为多 MB 缓冲区预清零会让解压吞吐接近减半（实测 915 MB/s vs 460 MB/s）。
   这两处请勿「修复」，改动前先读函数上方的注释。
4. **不要擅自升级 `radguard` 指针**：父仓库固定的是特定提交，升级属于依赖变更，
   需要单独验证反编译回归，不能当作日常同步顺带做。
5. **子模块提交**：改动 `radguard/` 内部代码需先 fork `MG1937/radguard` 并切换子模块地址，
   否则无法提交。只做 CLI / API 层维护时不必碰子模块。
6. **`*.sh` 必须保持 LF 换行**：已在 `.gitattributes` 中锁定，否则 Windows 检出后脚本在 Linux 上
   会因 shebang 带 `\r` 无法执行。
7. **MCP 层与 CLI 层要同步演进**：`focus` 参数目前只在 MCP 层实现，CLI 的 `getclass` 没有。
   后续若给 MCP 加能力，要么同时在 CLI 补上，要么在文档里显式标注「仅 MCP 可用」。

## 同步上游

```bash
./scripts/sync-upstream.sh            # 先看差多少、radguard 指针落后多少
./scripts/sync-upstream.sh --apply    # 干净工作区下 rebase
git push origin main
```

## 模块地图

| 路径 | 职责 | 改动风险 |
|---|---|---|
| `src/cli.rs` | 参数解析与输出，无扫描逻辑 | 低 |
| `src/mcp/schema.rs` | MCP 工具定义、参数校验、分页与超限落盘 | 低 |
| `src/mcp/server.rs` | MCP 请求分发 | 低 |
| `src/mcp/overview.rs` | 聚合摘要、DEX 计数、native 库提取 | 低 |
| `src/mcp/packer.rs` | 加固检测与结构验证 | 低 |
| `src/mcp/focus.rs` | `getclass` 的方法级过滤 | 低 |
| `src/asc_client/apk_handler.rs` | 唯一的 APK/ZIP 访问与调度入口（mmap、worker、取消、输出序） | 中 |
| `src/asc_client/apk/` | 加载器（ZIP + inflate）、dex_reader、worker | 中 |
| `src/asc_core/findrefs/` | 交叉引用扫描与各类定位器，性能命脉 | 中 |
| `src/asc_core/core/dex/` | DEX 重建、重映射、tinydex、dex041 容器 | 中高 |
| `src/asc_core/core/dvm_*` | Dalvik 指令解释与 handler | 中高 |
| `radguard/` | 反编译后端（子模块，基于 Androguard DAD 重写） | 高 |

## 加固检测的维护约定

`src/mcp/packer.rs` 里的签名表**只负责触发怀疑，不负责定罪**。真正的判定由结构验证
`code_is_hidden()` 完成：

- 类数超过 2000 → 直接排除，不可能是壳
- manifest 组件缺失率 ≥ 80% → 判定为壳
- 小 DEX 且运行时类占比 ≥ 60% → 判定为壳

新增签名必须遵守三条：

1. 必须是**厂商独有**的路径，不能是通用词（`shell`、`app`、`protect` 一律不收）
2. 必须同时具备结构证据
3. 必须补一条回归测试，用正反例各一个锁住

> 这条规矩来自一次真实误报：一个 40,959 类的游戏加速器因为含有人脸加密类和广告 SDK 的
> 混淆库，被误判为百度加固。清理签名表是治标，结构验证才是治本。

## 文档

| 文件 | 内容 |
|---|---|
| `README.md` | 项目介绍、构建、AI 安装提示词、CLI 与 MCP 用法、基准数据 |
| `docs/MCP-使用手册.md` | MCP 完整使用说明：分页契约、`focus`、加固识别、错误处理、推荐流程 |
| `docs/MCP-可用性评估.md` | 改造前的基线评估，保留作历史记录 |
| `docs/MCP-验收报告-2026-12-09.md` | 改造后的四包端到端验收结果 |
