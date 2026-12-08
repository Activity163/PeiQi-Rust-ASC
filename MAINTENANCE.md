# 维护说明（Fork 自维护）

本仓库是 [`MG1937/rust_ASC`](https://github.com/MG1937/rust_ASC) 的个人 fork，用于独立维护与二次开发。
上游原始说明见 `README.md`；本文只记录 **fork 维护相关的额外约定**。

## 仓库角色

| Remote | 地址 | 用途 |
|---|---|---|
| `origin` | `git@github.com:Activity163/PeiQi-Rust-ASC.git` | 个人 fork，日常读写 |
| `upstream` | `git@github.com:MG1937/rust_ASC.git` | 上游作者仓库，只 fetch |

`radguard/` 子模块指向 `MG1937/radguard` 的一个固定 commit。子模块内另配了 `upstream`
remote，便于查看可用更新。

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

`10.0.0.131`（Debian 12，8C / 9G，rustc 1.100.1）实测：

- 冷克隆含子模块：约 4 秒
- 增量 `cargo build --release`：约 12 秒，产物 3.8 MB
- `cargo test --release`：93 passed / 0 failed

**内存注意**：`export` 子命令并行导出时峰值 RSS 可达约 2.5 GB（官方 32 workers 数据）。
在 9 GB 机器上跑大 APK 全量导出时，建议显式限制 `--thread`。

## 本地脚本

```bash
./scripts/build.sh          # cargo build --release --locked
./scripts/check.sh          # clippy + 全量测试，等价于 CI 检查项
./scripts/sync-upstream.sh            # 干跑：报告与上游的差异
./scripts/sync-upstream.sh --apply    # 实际 rebase 到 upstream/main
```

`check.sh` 覆盖的内容与 CI 一致，本地绿了 CI 一般也会绿。
所有测试用 `dex_fixture` / `zip_fixture` 在内存里合成 DEX 与 APK，**不需要真实 APK 即可跑全量测试**。

## CI

| Workflow | 触发 | 内容 |
|---|---|---|
| `test.yml` | push `main`/`dev`、PR | ubuntu / windows / macos 三平台 `build --release --locked` + `test --release --locked` |
| `clippy.yml` | push `main`/`dev`、PR | `cargo clippy --release --all-targets --locked` |
| `release.yml` | 打 `v*` tag 或手动 | 交叉编译多平台发布件 |

**clippy 门禁策略**：当前仓库存在约 70 条存量 style warning。为避免一次性把 CI 打红，
`clippy.yml` 只卡 **deny 级** lint（`uninit_vec` 等）。待存量清理完成后再加 `-D warnings`。

## 已知约束（改动前必读）

1. **依赖方向单向**：`asc_client → asc_core`，反向禁止。`src/asc_client/mod.rs` 头部注释列了
   明确边界与三条禁令（不得新建第二套 APK 扫描管线、`apk/dex_reader` 不得依赖 locator 等）。
2. **无状态设计是核心卖点**：无全局索引、无磁盘缓存、每次查询直接 mmap APK。
   任何引入持久化缓存的改动都会违背项目定位。
3. **`uninit_vec` 的两处 allow 是有意的**：`src/asc_client/apk/loader.rs` 中 `set_len` 前不预清零，
   因为多 MB buffer 预清零会让解压吞吐接近减半（实测 915 MB/s vs 460 MB/s）。
   这两处请勿"修复"，改动前先读函数上方的注释。
4. **不要擅自升级 `radguard` 指针**：父仓库 pin 的是特定 commit，升级属于依赖变更，
   需要单独验证反编译回归，不能当作日常同步顺带做。
5. **子模块提交**：改动 `radguard/` 内部代码需先 fork `MG1937/radguard` 并切换子模块 URL，
   否则无法提交。只做 CLI / API 层维护时不必碰子模块。
6. **`*.sh` 必须保持 LF**：已在 `.gitattributes` 中锁定，否则 Windows 检出后脚本在 Linux 上
   会因 shebang 带 `\r` 无法执行。

## 同步上游

```bash
./scripts/sync-upstream.sh            # 先看差多少、radguard pin 落后多少
./scripts/sync-upstream.sh --apply    # 干净工作区下 rebase
git push origin main
```

## 模块地图

| 路径 | 职责 | 改动风险 |
|---|---|---|
| `src/cli.rs` | 参数解析与输出，无扫描逻辑 | 低 |
| `src/mcp/` | CLI/ApkHandler 的薄适配层 | 低 |
| `src/asc_client/apk_handler.rs` | 唯一的 APK/ZIP 访问与调度入口（mmap、worker、取消、输出序） | 中 |
| `src/asc_client/apk/` | loader（ZIP+inflate）、dex_reader、worker | 中 |
| `src/asc_core/findrefs/` | xref 扫描与各类 locator，性能命脉 | 中 |
| `src/asc_core/core/dex/` | DEX 重建、remapper、tinydex、dex041 容器 | 中高 |
| `src/asc_core/core/dvm_*` | Dalvik 指令解释与 handler | 中高 |
| `radguard/` | 反编译后端（子模块，基于 Androguard DAD 重写） | 高 |
