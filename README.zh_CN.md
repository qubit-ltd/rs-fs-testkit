# qubit-fs-testkit

[![Rust CI](https://github.com/qubit-ltd/rs-fs-testkit/actions/workflows/ci.yml/badge.svg)](https://github.com/qubit-ltd/rs-fs-testkit/actions/workflows/ci.yml)
[![Coverage](https://img.shields.io/endpoint?url=https://qubit-ltd.github.io/rs-fs-testkit/coverage-badge.json)](https://qubit-ltd.github.io/rs-fs-testkit/coverage/)
[![Crates.io](https://img.shields.io/crates/v/qubit-fs-testkit.svg?color=blue)](https://crates.io/crates/qubit-fs-testkit)
[![Rust](https://img.shields.io/badge/rust-1.100.1+-blue.svg?logo=rust)](https://www.rust-lang.org)
[![License](https://img.shields.io/badge/license-Apache%202.0-blue.svg)](LICENSE)
[![English Document](https://img.shields.io/badge/Document-English-blue.svg)](README.md)

`qubit-fs-testkit` 为 `qubit-fs` 0.4 provider 实现提供可复用、由 capability 驱动的契约测试。当前源码版本为 0.9.3，尚未发布。
截至 2026-11-23，crates.io 最新可用版本为 `qubit-fs` 0.3.3 和
`qubit-fs-testkit` 0.9.2；已发布的 testkit 0.9.1 和 0.9.2 均依赖 `qubit-fs` 0.3，
因此暂时没有兼容的 registry 版本组合。将 testkit 作为 provider 的开发依赖，提供隔离 fixture，
并运行同步或运行时无关的异步套件，无需将测试支持放入生产依赖图。

## 安装

```bash
cargo add --dev qubit-fs-testkit --path ../rs-fs-testkit
```

同步契约套件无需额外 feature 即可使用；使用异步套件时，请在开发依赖中加入
`features = ["async"]`。

截至 2026-11-23，crates.io 上 `qubit-fs` 最新为 0.3.3，`qubit-fs-testkit` 最新为
0.9.2；已发布的 testkit 0.9.1 和 0.9.2 均依赖 `qubit-fs` 0.3，不能配合 0.4 provider。
当前未发布的 0.9.3 候选请使用上面的同级源码命令，并在 provider manifest 中将
`qubit-fs` 与 `qubit-fs-testkit` 都指向各自的同级源码，确保解析到同一门面 checkout。
待 `qubit-fs` 0.4 和兼容的 testkit 0.9.3 发布后，才可改用 registry 依赖
`qubit-fs = "0.4"` 与 `qubit-fs-testkit = "=0.9.3"`。

## 快速开始

你正在交付 provider，需要用隔离 fixture 检查已声明的 capability。provider 已依赖
`qubit-fs` 0.4；只需将 testkit 加入开发依赖。当前源码版本为 0.9.3，尚未发布；已发布的 0.9.1 和 0.9.2 依赖
`qubit-fs` 0.3。以上命令假设 testkit 仓库位于同级目录 `../rs-fs-testkit`。
当前 0.9.3 候选请使用该同级源码命令，并在 provider manifest 中声明
`qubit-fs = { path = "../rs-fs" }` 与 `qubit-fs-testkit = { path = "../rs-fs-testkit" }`，确保两者解析到同一门面 checkout。
待 `qubit-fs` 0.4 与兼容的 testkit 0.9.3 发布后，registry 依赖才可使用
`qubit-fs = "0.4"` 和 `qubit-fs-testkit = "=0.9.3"`。同步套件无需 feature；异步套件使用 `--features async`。同级布局为 provider crate 的 `../rs-fs` 和
`../rs-fs-testkit`。使用这两个未发布源码时，provider 与 testkit 都必须将 `qubit-fs`
解析到同一个 `../rs-fs`；registry 与 path 即使版本相同也会成为不同 Rust 类型。

```toml
[dependencies]
qubit-fs = { path = "../rs-fs" }

[dev-dependencies]
qubit-fs-testkit = { version = "0.9.3", path = "../rs-fs-testkit" }
```

围绕 provider 的隔离门面实现 `FileSystemFixture`。`file_system()` 返回已配置的
`FileSystem`，suite 会检查其 `FileSystemProperties`；`path()` 将测试名称映射到隔离命名空间；
独立 hooks 负责准备、读取、观察和回收资源。完整可运行示例是
[`fs_testkit_contract.rs`](https://github.com/qubit-ltd/rs-fs-local/blob/main/examples/fs_testkit_contract.rs)，
其中展示 rooted local facade、独立 native 文件观察以及 `run_all().assert_satisfied()` 断言。
下面的命令会编译并运行示例；provider 存在契约违例时，该断言会失败：

```bash
cargo run --manifest-path ../rs-fs-local/Cargo.toml --example fs_testkit_contract
```

示例中的 fixture 类型为 `RootedFixture`。它能独立准备并观察 native copy，因此 `CopyNativeNonEmpty` 应得到
`Passed`；但它没有提供 `RandomAccessIdentity` 所需的独立观察。新建的 suite 会在首个阶段检查 provider 的
`FileSystemProperties`；另一次运行要使用新的 fixture 和 suite：

```rust,ignore
use qubit_fs_testkit::FileSystemContract;
use qubit_fs_testkit::FileSystemContractSuite;

let fixture = RootedFixture::new();
let mut suite = FileSystemContractSuite::new(&fixture);
suite
    .run_contract(FileSystemContract::Properties)
    .assert_satisfied();

let fixture = RootedFixture::new();
let mut suite = FileSystemContractSuite::new(&fixture);
suite.run_all().assert_satisfied();
```

异步 provider 实现 `AsyncFileSystemFixture`，并在注册宏中提供所用 runtime 的 future runner；
开发依赖需显式启用 async feature：

```toml
[dependencies]
qubit-fs = { path = "../rs-fs" }

[dev-dependencies]
qubit-fs-testkit = { version = "0.9.3", path = "../rs-fs-testkit", features = ["async"] }
```

套件按已声明 capability 运行：检查受支持操作的行为和不可用操作的结构化拒绝。正向行为要求必须有
`Passed` 证据；`RejectedAsExpected` 只证明拒绝符合预期。不适用的检查和缺失的可选探针会在报告中明确记录。

默认断言只在报告记录了非空 `SkippedOptional` 原因时接受缺失的可选探针。
这表示本次运行的必需检查已通过，但在所有适用的可选探针都有证据前，
`run.all_applicable_checks_verified()` 仍为 false。若某个可选探针是发布要求，
请使用 `run.assert_satisfied_with(&[check_id])`；已经执行的探针失败仍会使运行失败。

## 为什么需要这个项目

每个 `qubit-fs` provider 都要证明：已声明 capability 与真实文件系统行为一致，包括预检拒绝、
结构化限制、发布结果和清理。在各 crate 中重复实现同一套矩阵，成本高且容易与共享契约脱节。
`qubit-fs-testkit` 通过 fixture 与注册宏集中提供 capability 驱动的契约检查，让验证留在开发依赖中，
不进入生产依赖图。

## 核心能力

- `FileSystemFixture` 和 `AsyncFileSystemFixture`：提供隔离门面与 provider 特有路径映射；可选
  hooks 可在被测操作之外执行准备和观察。
- 两个套件均提供借用式 `run_all()` 和 `run_contract(...)` 入口。
  套件保留包含检查证据和清理失败的 `ContractRun`；调用 `run.assert_satisfied()`
  对完整运行结果执行严格断言。
- 注册宏为每个具名 `FileSystemContract` 阶段生成独立 fixture、自动清理的测试。可选的
  `required_checks` 回调可按阶段强制要求指定的可选证据；省略时保持现有默认策略。
- 覆盖门面属性、核心操作、capability 预检、结构化错误上下文、清理和已支持的可选操作的契约。
  同步与异步套件对全部 `FileSystemCapability` 保持对称覆盖，包括范围/条件读取、checksum、
  representation、copy policy、强化保证和临时资源持久化。
- `CopyNativeNonEmpty` 独立验证非空 native 复制结果；可选和强制要求方式见
  [用户手册](doc/user_guide.zh_CN.md)。
- `prepare_copy_cancellation` 和 `prepare_write_cancellation` 提供可选的阶段确认探针。
  套件检查取消状态、显式恢复和独立发布证据。可用 `run.assert_satisfied_with(&[check_id])`
  强制要求缺失的探针；已经执行的探针失败始终使运行失败。
- 随机读取检查归入 `Read` 阶段。`RandomAccessBounds` 检查空缓冲、EOF、尾部裁剪、溢出，
  以及出错后 reader 是否仍可使用；`RandomAccessRangeLimit` 则单独核对有限的声明上限。
  异步取消只有在确认读取已到达注入 gate 并处于 `Pending` 时才算通过。预算、结果含义，
  以及何时需要同时要求两项边界证据，见[用户手册](doc/user_guide.zh_CN.md)。

provider crate 仍需自行负责平台行为、路径编码、安全边界、服务注册，以及当前套件覆盖范围外的
capability。

## 延伸阅读

- [English user guide](doc/user_guide.md)
- [中文用户手册](doc/user_guide.zh_CN.md)
- [English design](doc/file_system_testkit_design.md)
- [中文设计](doc/file_system_testkit_design.zh_CN.md)
- [API 文档](https://docs.rs/qubit-fs-testkit)
- [English README](README.md)

尚未发布的 0.9.3 源码对应 `qubit-fs` 0.4。已发布的 0.9.1 和 0.9.2 对应
`qubit-fs` 0.3；历史 0.7.0 和 0.7.1 对应 0.2；
列举、取消与恢复的历史差异见[用户手册](doc/user_guide.zh_CN.md)。

## 测试

```bash
# 使用默认 feature 集运行测试
cargo test

# 使用项目声明的全部 feature 运行测试
cargo test --all-features

# 运行项目 CI 检查
./.infra/bin/ci-check.sh

# 检查代码覆盖率
./.infra/bin/coverage.sh
```

## 许可证

Copyright (c) 2025 - 2026. Haixing Hu. All rights reserved.

本项目基于 Apache License 2.0 授权。完整许可证文本请参阅
[LICENSE](LICENSE)。

## 贡献

欢迎贡献。请遵循 Rust API 指南，及时更新公共 API 文档与测试，并在提交
Pull Request 前运行 `./.infra/bin/align-ci.sh`格式化代码，运行`./.infra/bin/ci-check.sh`对齐CI要求。

## 作者

**Haixing Hu** - *Qubit Co. Ltd.*

仓库地址：[https://github.com/qubit-ltd/rs-fs-testkit](https://github.com/qubit-ltd/rs-fs-testkit)
