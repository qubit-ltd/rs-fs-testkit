# qubit-fs-testkit 用户手册

[English](user_guide.md) · [README](../README.zh_CN.md) · [API 文档](https://docs.rs/qubit-fs-testkit)

## 手册目标与读者

本手册面向使用当前 `qubit-fs-testkit` 0.9.3 源码契约套件的同步或异步
`qubit-fs` 0.4 provider 作者。0.9.3 候选尚未发布。截至 2026-11-23，crates.io 最新可用版本为
`qubit-fs` 0.3.3 和 `qubit-fs-testkit` 0.9.2；已发布的 testkit 0.9.1 和 0.9.2 均依赖
`qubit-fs` 0.3，因此暂无兼容的 registry 版本组合。testkit 属于测试支持，应作为 provider 的开发依赖。下文提到的 testkit 0.7
和 `qubit-fs` 0.2 均指历史接口。

## 概念模型

```text
provider 测试
   │
   ├─ 隔离的 FileSystemFixture ─────► FileSystemContractSuite
   │
   └─ 隔离的 AsyncFileSystemFixture ► AsyncFileSystemContractSuite
                                               │
                                               ▼
                                  capability 驱动的契约断言
```

fixture 暴露待测具体门面，并将 testkit 的非空、`/` 分隔相对名称映射为 provider 路径，同时映射
list prefix。可选 fixture hook 可预置/读取文件、观察资源版本、预置空目录或 symlink，并准备
native-copy 用例。异步 fixture 提供对应的 future 观察，以及可选 copy cancellation 用例。

## 实战场景

你正在新增 provider，需要确认其已声明 capability 与可观察的文件系统行为一致。成功标准是一个全新、
隔离的 fixture 能跑完套件，并在测试结束后回收资源——即使 provider 未声明 `Delete`，也要通过
独立的 `teardown` 完成清理。

## 安装与最小配置

当前 0.9.3 源码面向 `qubit-fs` 0.4，但尚未发布。截至 2026-11-23，registry 最新版本为
`qubit-fs` 0.3.3 和 `qubit-fs-testkit` 0.9.2；已发布的 0.9.1 和 0.9.2
面向 `qubit-fs` 0.3，因此暂无兼容的 registry 组合。假设同级检出了 `../rs-fs-testkit`，将源码作为开发依赖：

```bash
cargo add --dev qubit-fs-testkit --path ../rs-fs-testkit
```

provider manifest 必须从对应同级 checkout 解析两个 crate：

```toml
[dependencies]
qubit-fs = { path = "../rs-fs" }

[dev-dependencies]
qubit-fs-testkit = { path = "../rs-fs-testkit" }
```

同级布局中 `rs-fs`、`rs-fs-testkit` 与 provider crate 并列。使用未发布源码时，
provider 的 `qubit-fs` 必须设置 `path = "../rs-fs"`，testkit 的 `qubit-fs` 也解析到
同一 checkout；registry 与 path 即使版本相同也是不同 Rust 类型。testkit 开发依赖使用
`path = "../rs-fs-testkit"`；当前候选继续使用上述同级源码命令，并确保 provider 与 testkit 都解析到同一
`../rs-fs` checkout。待 `qubit-fs` 0.4 与兼容的 testkit 0.9.3 发布后，registry 依赖才写作
`qubit-fs = "0.4"` 与 `qubit-fs-testkit = "=0.9.3"`。使用异步套件时为
testkit 添加 `features = ["async"]`。仓库中的完整本地 provider fixture 示例
[`fs_testkit_contract.rs`](https://github.com/qubit-ltd/rs-fs-local/blob/main/examples/fs_testkit_contract.rs)
包含 properties、独立 seed/read/exists hooks 和 teardown。检出同级仓库后可直接编译并运行：

```bash
cargo run --manifest-path ../rs-fs-local/Cargo.toml --example fs_testkit_contract
```

为拥有或保留隔离文件系统资源的 fixture 实现 `FileSystemFixture`。至少实现 `file_system`、`path` 和独立的 `teardown`；
`list_prefix` 有默认实现。对于异步门面实现 `AsyncFileSystemFixture`；它有相同的必需映射方法，并要求
`Sync`。

## 核心工作流

使用注册宏为每个契约阶段创建全新 fixture 和精确测试名。下方同步示例中的
`RootedFixture` 定义于前文链接的完整
[`fs_testkit_contract.rs`](https://github.com/qubit-ltd/rs-fs-local/blob/main/examples/fs_testkit_contract.rs)：

```rust,ignore
qubit_fs_testkit::register_file_system_contract_tests! {
    module: provider_contracts,
    fixture: super::RootedFixture::new,
    required_checks: |phase| match phase {
        qubit_fs_testkit::FileSystemContract::Copy => vec![
            qubit_fs_testkit::ContractCheckId::CopyNativeNonEmpty,
        ],
        _ => Vec::new(),
    },
}
```

末尾的 `required_checks` 是可选字段，接受逻辑签名为
`FnOnce(FileSystemContract) -> Vec<ContractCheckId>` 的函数或闭包。每个生成阶段运行前调用一次。
返回空列表时，可选检查仍保持可选；若选中的检查被跳过或未验证，断言会失败。传入不属于当前阶段的
检查 ID 也会失败，并显示 “outside this run”。`NotApplicable` 结果继续遵循套件现有适用性规则；
已经执行的检查若失败，运行始终失败。省略字段时保持旧默认行为。

如果需要手动选择执行范围，应让 fixture 和 suite 覆盖整个运行周期，并同时断言契约结果与独立清理结果：

```rust,ignore
use qubit_fs_testkit::FileSystemContractSuite;

let fixture = RootedFixture::new();
let mut suite = FileSystemContractSuite::new(&fixture);
let run = suite.run_all();
run.assert_satisfied();
assert!(run.cleanup().completed());
```

注册宏生成的测试也使用相同的断言策略。

链接中的 `RootedFixture` 实现了 native copy 的准备和独立观察 hooks，因此 `CopyNativeNonEmpty` 应得到 `Passed`。它没有提供随机读取 identity 的独立探针；若要求 `RandomAccessIdentity`，该示例就会失败。策略要求某项正向行为时，结果必须是 `Passed`。`RejectedAsExpected` 适用于“应当拒绝”的检查，不能代替正向行为证据。只有套件确认检查不适用时，带原因的 `NotApplicable` 才可接受；未被调用方要求的可选检查可带原因跳过。`Unverified`、缺失证据和 `Failed` 均不满足要求。


同步与异步套件都会依次检查 properties、`stat`、read、write、list、创建目录、delete、copy、
rename、追加写、递归删除、必需原子 rename/replace、必需持久 copy、包括原子持久化在内的临时
资源和错误上下文，随后执行清理。门面未声明的核心操作会被检查是否返回结构化的
`UnsupportedCapability` 预检错误。复制有两条执行路径：声明了 `Copy` 的 provider，即使门面不提供
`Read` 或 `Write`，也可以由 `TryCopy` operation 处理请求。是否尝试原生复制由 provider 是否提供
`TryCopy` operation 决定；`Copy` capability 表示应用可使用复制能力，并不决定分派路径。原生复制
decline 后，只有请求属于 allowlist，且 `Stat`、`OpenReader`、`OpenWriter` operation 与对应的
`Read`、`Write` capability 均可用，才可流式 fallback。`CopyAssessment` 只报告静态路由评估，不能
证明某次复制已成功。原生路径无法处理请求且 fallback 前提不齐时，门面会返回结构化的
unsupported-capability 错误。未声明的强化保证会被检查是否返回结构化的 `RequirementNotMet`
预检错误。

`CopyNativeNonEmpty` 是单独报告的可选检查，用于验证非空文件确实通过 native 方法复制成功。
它不会按 `max_write_bytes` 缩短源文件：该限制描述单个写入会话，而 native 请求不经过门面 writer。
fixture 若无法准备不同目标和独立预置的 1..=64 KiB 源文件，可返回 `Unsupported`；默认将缺少场景记为
`SkippedOptional`。case 已返回后，若 `exists_out_of_band` 或 `read_file` 无法提供观察，则记为
`Unverified`；观察 hook 出错仍会失败。要求这项证据的调用方可在 Copy phase
或 `run_all()` 后调用
`run.assert_satisfied_with(&[ContractCheckId::CopyNativeNonEmpty])`。注册宏只在 Copy phase
要求该项时可写：

```rust,ignore
required_checks: |phase| match phase {
    FileSystemContract::Copy => vec![ContractCheckId::CopyNativeNonEmpty],
    _ => Vec::new(),
}
```

可选跳过会使 `all_applicable_checks_verified()` 返回 false；fixture 已提供场景后若执行不符，
运行会失败。`CopyNativeNonEmpty` 是新增的公开枚举变体，下游对 `ContractCheckId` 的穷尽 match
需要新增该分支，或提供默认分支。

fixture 相关复制检查的结果对照：

| 检查 | 无法准备场景 | 已准备但缺少独立观察 | 准备后必须提供的证据 |
| --- | --- | --- | --- |
| `CopyNativeNonEmpty`（`Native`） | `SkippedOptional` | `Unverified` | Native 方法、统计、源保持不变和目标字节 |
| `CopyServerSide`（`ServerSide`） | `Unverified` | `Unverified` | Server-side 方法以及 source/target 独立状态 |
| `CopyBasic` / `CopyRepeatedExecute` | 必需 seed hook 不支持时为 `Unverified` | `Unverified` | 目标初始不存在、source 完整字节 |

`ServerSideCopy` 的正向检查 `ContractCheckId::CopyServerSide` 要求 fixture 独立预置并能独立读取
大小为 `1..=64 KiB` 的非空源文件，同时确认目标初始不存在。若缺少准备或独立观察能力，结果为
`Unverified`，不能沿用 Native 检查的可选跳过策略。已经返回 `FixturePreparation::Ready` 的用例
若源为空或超过预算，检查会失败。空对象复制仍是合法的 API 行为，只是不能作为这项正向能力检查的
内容证据；原先使用空源的 fixture 应改为准备上述非空场景。

迁移 fixture 时，同步与异步套件的 `CopyBasic`，以及异步
`CopyRepeatedExecute`，都要求独立确认目标最初不存在，并通过 `exists_out_of_band`
观察；还要用 `read_file` 核对源文件完整内容。这两个 hook 应读取原生文件系统、provider
SDK 或独立测试状态模型，不能调用待测门面。缺少目标或源观察能力时结果为 `Unverified`；
若目标实际已存在，初态检查失败；观察 hook 出错则保留为失败及其原始 cause。这是核心复制证据。
单独的 `CopyNativeNonEmpty` 仍是可选探针：默认把无法准备场景记为 `SkippedOptional`，调用方也可显式要求该检查。

套件直接检查公开门面结果、必需副作用和 fixture 独立 hook 能提供的观察。必要事实无法独立观察时，
结果记为 `Unverified`，不算通过。testkit 自己的 recording provider 与故障 fixture 用来验证套件
是否正确记账、保留恢复责任并拒绝指定违规；它们不替 provider 提供行为保证。properties getter
不执行 I/O、clone 共享同一 snapshot、diagnostics 不含 secret，以及每个操作的
`Display`／`Debug`／`Error::source` 语义，都不能由 provider suite 的黑盒观察证明。core 门面和
SPI 分派、预检由 core 自身测试负责；native 行为、平台语义和服务特有保证仍由 provider 验证。

读取预算针对本次选中窗口实际消费的字节，而不是整个资源或元数据长度。例如，从
`0123456789` 读取 `offset = 2`、`length = 3`，且 `max_bytes = 3`，必须返回 `234`；
预算为 `2` 时必须返回 `ResourceLimitExceeded`。元数据高估长度时，不能在读取前拒绝
实际较短的流。套件始终先打开 reader，即使窗口长度为零也如此，因此 NotFound、权限和
条件错误仍会保留。

范围读取的 offset 位于 EOF 或之后时返回空窗口；请求长度超过 EOF 时截断。零长度请求仍会打开资源，
以保留 not-found、权限和条件错误。打开 reader 不承诺资源内容快照。

`ReadRange` 检查还会用等于窗口长度的 caller budget 再次读取同一个非空、非零偏移窗口，
并核对精确字节；随后将预算减少一个字节，要求 `Read` 操作返回
`ResourceLimitExceeded`。caller budget 由门面执行，与 provider 声明的最大范围长度是不同约束。
`max_bytes` 不会作为参数传入 SPI request，所以这只验证调用方侧的消费预算，
不代表 provider 或服务端的字节预算。

writer 成功 commit 后再次 commit，应返回 `InvalidState`，并将 `WriteFailureState` 报告为
`Published`。它不得再次调用 provider commit，也不得自动 abort；已发布目标仍应可观察。
只有可重试的 `NotPublished` 失败仍允许再次 commit。

异步门面需要由 provider fixture 实现 `AsyncFileSystemFixture`，并使用 provider 已采用的
runtime 驱动 suite。以下是启用 Tokio 的 provider 可用 runner 示例：

```toml
tokio = { version = "1", features = ["rt"] }
```

```rust,ignore
use std::future::Future;

fn run_on_tokio<F: Future<Output = ()>>(future: F) {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("test runtime must start")
        .block_on(future);
}
```

注册时传入 provider 自己的 `AsyncFileSystemFixture` 实现和上面已定义的 runner：

```rust,ignore
qubit_fs_testkit::register_async_file_system_contract_tests! {
    module: async_provider_contracts,
    fixture: super::MyAsyncProviderFixture::new,
    runner: super::run_on_tokio,
    required_checks: super::required_checks,
}
```

回调的阶段到 ID 行为与同步宏一致。异步 wrapper 在 runner 外调用回调一次，再将列表移动到
future 中，并在阶段完成后检查。

Runner 必须驱动传入的 future 直到完成。若它提前返回或捕获了契约断言 panic，生成的测试会以
`[fs-testkit:runner/incomplete]` 诊断失败。此检查不设置 deadline，也不会在 future 被丢弃后恢复异步清理。
需要在超时后保留运行状态并重试清理时，应直接管理 suite，并分别设置运行和清理预算。

## 进阶用法

只有当通用套件需要在被测操作外进行 provider 所有的观察时，才实现可选 fixture hook。例如
`seed_file`、`read_file`、`resource_version`、`seed_empty_directory`、`seed_symlink`
和 `copy_fast_path_case`。对于 provider 无法提供的可选观察，返回
`FixtureSupport::Unsupported`，而非伪造断言。

`seed_file` 与 `read_file` 必须通过独立于待测门面的通道完成观察。例如，本地 provider 的 fixture 可
直接用原生文件系统 API 预置和检查隔离临时目录。若用同一个门面完成准备或观察，彼此匹配的读写缺陷可能
仍会通过契约套件。

使用 `prepare_read(ReadScenario, ...)` 和 `prepare_write(WriteScenario, ...)`
准备指定场景。准备成功时返回包含路径或请求的 `FixturePreparation::Ready`；无法提供证据时
返回 `Unavailable`；认为场景不适用时返回带原因的 `NotApplicable`，由套件判断。
实际准备错误必须保留为 `Err(FixtureError)`。缺少准备或无法提供观察，都不能证明声明的能力有效。

读取场景分别准备各自的内容。条件写入、原子替换、持久化写入和追加检查也独立准备：缺少基础创建
证据不会阻止这些检查执行。基础创建仍为 `Unverified` 时，整个运行依然不能通过验收。

默认写入准备提供新目标创建、持久化创建请求，并通过 `seed_file` 准备创建冲突、原子替换和追加目标。
`CreateConflict` 请求必须使用 `CreateNew`，目标已存在且其内容不同于待写入载荷。
`Replace` 默认也通过 `seed_file` 预置目标；如果该目标不适合 provider，可重写准备方法。
初始内容必须比新载荷更长，以便套件验证旧内容已被截断。
`IfAbsent` 与 `IfMatch` 需要重写准备方法：保持请求的载荷和条件，前者使用不存在的目标，
后者独立预置已有目标并读取当前版本。原子替换的初始内容必须不同于新内容；追加的初始内容必须非空。
套件会独立检查这些前提和发布内容，不接受 fixture 提供的更弱预期。

先构造 `let mut suite = FileSystemContractSuite::new(&fixture)`，再调用
`suite.run_contract(phase)` 或 `suite.run_all()`。返回的 `&ContractRun` 仍由套件持有。
使用 `run.assert_satisfied()` 同时检查执行、必需证据和清理；仅报告通过不能证明清理成功。
注册宏执行相同的严格策略。

每个套件只对应一次运行。第一次尝试 `finish` 后，准备和运行入口都会关闭。若清理失败或其
future 被取消，只能通过 `finish` 重试清理；不要再 seed 资源或启动运行。新运行须创建新的
fixture 和套件。异步套件由调用方选择 runtime 并 await 相同入口。运行 future 被丢弃后，可通过
`suite.run()` 检查保留的中断状态，先恢复 provider session，再用 `suite.finish().await` 重试套件清理。丢弃整个套件不会执行异步 I/O，
fixture 所有者必须安排独立 teardown。

`ContractReport` 的断言和查询只描述检查证据。报告成功不能证明运行已完成或清理成功。要验收整次
运行，应使用对应的 `ContractRun` 方法，例如 `run.assert_satisfied()`。

独立的 `write/abort` 检查准备新的 `Abort` 场景，并在 abort 前后调用 `exists_out_of_band`。
`NotPublished` 要求目标仍不存在；`Published` 要求能独立观察到目标，但不要求目标字节与先前内容不同；
`Indeterminate` 保留不确定性。
套件也会检查对应的 writer 状态。流式写入或 abort 失败时，运行结果通过 `ContractSource`
保留 `ContractWriterFailure<W>`，其中 `W` 为 `FileWriter` 或 `AsyncFileWriter`。
取出 source 并向下转换后，可通过 `writer_mut()` 显式恢复，通过 `error()` 检查原始错误。
恢复成功不会把原先失败的运行变成通过。

已准备的异步整文件写入发生非预期失败时，保留 `ContractAsyncWriteFailure`。
其 `failure()` 保存发布状态和已接受字节数；`operation_mut()` 提供持有恢复 writer 的
operation，可调用 `take_recovery()` 取出 writer 并显式 abort。
请求准入失败时没有 operation。取出 source 即转移恢复责任；丢弃它不会执行异步 abort。

复制探针的执行失败通过 `ContractAsyncCopyFailure` 同时保留原始 `AsyncCopyFailure`
快照和已准入的 operation。写入或复制在目标取消阶段之前失败时，运行器先丢弃执行 future、
解除探针，再保留 operation 供恢复使用。若恢复过程中的 abort 失败，
`ContractWriterFailure<AsyncFileWriter>` 会继续保留 writer，允许显式重试。

取消确认、探针解除或状态诊断失败时，source 会保留
`ContractWriterFailure<AsyncWriteAllOperation>` 或
`ContractWriterFailure<AsyncCopyOperation>`，即使该阶段尚未打开 writer 也会保留 operation。
取出并向下转换 `ContractSource` 后，`error()` 是原始诊断 `ContractFailure`，
`writer_mut()` 可访问 operation。有 recovery 时，可调用 `take_recovery()` 取出已打开的
writer，并匹配 `AsyncWriterRecovery::Opened` 或 `AsyncWriterRecovery::Rejected`；两种变体都持有
可通过 `abort_async()` 显式中止的 writer。suite 仍持有 operation 时，恢复 guard 会保管
operation 或 writer；若 suite 执行的 abort future 被丢弃，guard 会登记中断证据。请求在目标取消阶段前执行失败时，仍使用
`ContractAsyncWriteFailure` 或 `ContractAsyncCopyFailure`，其 `operation_mut()` 可访问 operation。
一旦通过任一 source 取走 recovery，writer 就归调用者所有。调用者自行启动并丢弃
`abort_async()` future 后，仍须保管 writer，并按 backend 契约恢复或清理；suite 无法重新取回
writer，也不会为调用者自行执行的 abort 登记证据。

外层 `run_check`、`run_contract` 或 `run_all` future 被丢弃后，应检查
`suite.run().cleanup().failures()` 中实际登记的中断证据。若 failure 包含
`ContractSource`，沿 `std::error::Error::source` 找到它，只取出一次，再向下转换所有权值。
复制和写入取消检查可能分别保留 `ContractWriterFailure<AsyncCopyOperation>` 与
`ContractWriterFailure<AsyncWriteAllOperation>`。通过 `writer_mut()` 检查 operation，调用
`take_recovery()` 取得 `AsyncWriterRecovery`；对 `Opened` 或 `Rejected` 两种变体，都应显式
abort 其中的 writer。suite 自己的恢复 abort 若被中断，已登记的 source 可保留
`ContractWriterFailure<AsyncFileWriter>`，供后续重试。这些 source 只说明中断时 suite 仍持有的资源。
`suite.finish().await` 只重试套件已记录的清理和 fixture teardown。报告未保留的资源仍由
fixture 所有者负责；清理或 provider 恢复成功都不会抹去历史 failure，也不会使中断检查满足。

临时操作明确返回错误时，检查可能通过 `ContractTempFailure<T>` 保留资源；`T` 是具体的同步或
异步临时文件、临时目录类型。沿该返回错误的 source 链找到 `ContractSource`，只取出一次，
向下转换为 `ContractTempFailure<T>`，再用 `error()` 检查原始错误，并通过 `resource_mut()` 显式
恢复或清理。只有明确错误分支确实把资源放进这个 typed source 时，才能这样取回资源。
若外层异步执行 future 丢弃时，局部临时操作仍在驱动中，只能使用 run 报告里实际登记的中断证据；
不要假定能从 `ContractSource` 取回该局部资源。`suite.finish().await` 会重试套件记录的 facade 清理
和 fixture teardown，剩余清理责任由 fixture 所有者处理。两条路径都不会清除历史 failure，
也不会使中断检查满足。

临时文件在 keep 或 persist 前通过 `write_file_out_of_band` 写入非空的 `b"temp-data"`，
再用 `read_file` 独立确认。目录检查写入两个内容不同的子项，并在发布后通过
`outcome.target()` 下的相同相对路径核对内容，包括覆盖场景。这些 hooks 不得依赖被测门面的
Write 或 CreateDirectory capability。hook 不支持时，内容证据记录为 `Unverified` 并说明缺少哪个 hook；
setup 返回错误仍然是失败。

目录覆盖以独立预置的空目标目录为基线，再核对发布后的替换内容；这不表示套件要求 provider
覆盖非空目录。取消恢复结果为 `Published` 时，只能说明目标可被独立观察，不代表它包含完整请求载荷。

`TempAtomic` 独立执行强制原子持久化请求。普通临时资源检查使用优先原子性，分别验证
发布、清理、keep、命名选项及目录替换。若任何临时资源类型都不受支持，原子和重复生命周期
检查会明确记录为不适用。

`teardown` 是必需、独立且幂等的操作。即使 provider 没有声明 `Delete`，它也必须回收部分准备
产生的资源和暂存数据，包括套件未知的路径。独立 teardown 成功不能抹去门面清理的失败。

目录创建要求独立确认目标原先不存在。递归创建时，`exists_out_of_band` 必须观察新父目录
和子目录；仅报告子目录创建成功不能满足契约。套件还验证目录元数据，以及重复请求的
`already_existed` 结果。

`prepare_delete(DeleteScenario, relative, bytes)` 为基本删除或条件删除准备现有文件。
条件删除要求独立观察不同的当前版本和陈旧版本：陈旧版本请求必须拒绝且内容不变，
随后当前版本请求必须成功删除。忽略缺失目标的删除会在执行前后验证目标不存在。
递归删除通过 fixture 钩子准备目录及子文件，并逐层独立确认移除；准备过程不依赖
被测 provider 的目录创建操作。

空目录与符号链接检查相互独立。未声明能力时记录带原因的 `NotApplicable`，不会虚构
已执行的拒绝证据；声明能力却无法准备对应资源时保持 `Unverified`。

每项重命名检查分别准备不同的源和目标路径。冲突检查先确认拒绝后两者内容均未改变，
再验证显式覆盖。基本、原子及持久重命名成功后，除检查请求的保证及返回路径外，
还必须独立确认源已移除、目标内容完全正确。必需观察 hook 返回 `Unsupported` 时，检查记为
`Unverified`，并在缺失证据被后续 rename 依赖前停止；已支持但不正确的观察和 fixture 错误仍为失败。

列举检查按独立 seed 核对条目类别：层次路径中的目录必须报告 `Directory`，文件可报告
`File` 或 `Object`。两个 flat listing scope 中应出现的独立 seed 则核对 file-like 证据，
接受 `File` 或 `Object`。namespace 路径快照建立完整预期路径集合（含既有 key），但仅出现在
快照中的条目没有独立类型预期。类别来自 seed 操作，不从路径文本推断；这不表示所有 metadata
字段均已验证。
子树检查使用固定的目录及文件预期集合；分页检查独立准备
三个条目，并请求大小为一的分页提示。层次路径使用子树过滤，原始对象键使用
`ListOptions::object_keys()` 和字面前缀过滤；跨路径模型的过滤必须产生结构化拒绝。
结果收集有条目上限，重复或非预期条目不能造成无限增长。
对于层次路径，`ListBasic` 检查直接文件和子目录，并排除孙级条目。`ListPrefix` 检查所选子树
内的递归遍历，包含子树目录及更深层后代。应使用 `seed_empty_directory` 独立预置每个目录；
不要依赖预置文件使其父目录可见。

随机读取检查仅在捕获的文件系统属性包含 `Read` 时适用。缺少该能力时，检查会在调用随机读取声明或
准备 hook 前记为 `NotApplicable`。`ReadBasic` 仍会验证门面针对缺少 `Read` 返回结构化拒绝。

同步和异步的 `exists_out_of_band` 默认都返回 `FixtureSupport::Unsupported`。这表示 fixture 无法独立观察，不代表观察成功，也不表示操作本身失败。`WriteBasic`、`CopyBasic` 和受支持的临时资源发布需要独立确认目标初态；缺少该能力时，套件无法证明目标原本不存在，结果会是 `Unverified`。若 hook 已执行但返回 `FixtureError`，则作为失败保留，不会伪装成“不支持”。只服务于可选场景的 hook 可以在该场景不需要时保持不支持。

随机读取证据按验证目标拆分。`RandomAccessBounds`
（`read/random-access-bounds`）检查空缓冲、EOF 读取、按 reader 打开时长度裁剪、溢出拒绝，
以及同一 reader 在该错误后能否继续读取，前提是声明上限允许执行非空边界探针。
合法的 `Maximum(0)` 无法执行这些非空边界探针，因此 `RandomAccessBounds` 会带原因记为
`SkippedOptional`。它不检查 provider 声明的最大范围长度。
`RandomAccessRangeLimit`（`read/random-access-range-limit`）会独立准备种子和 reader；
对有限上限 `Maximum(n)`，它要求长度为 `n` 的读取成功、`n + 1` 的读取以 `Read` 操作返回
`ResourceLimitExceeded`，并确认错误后 reader 仍可用。当 `n` 为零时，允许的请求和拒绝后的复查都是
空读取；单字节请求仍必须被拒绝。因此零是合法上限，但该检查不声称零上限下可以成功读取非空内容。
该探针最多准备或请求 64 字节。
上限达到 64 字节时，套件会因不执行更大的探针而记录带原因的 `SkippedOptional`；
上限为 `Unknown`、`Unbounded` 或 `NotApplicable` 时，则因没有有限值可测而记为
`NotApplicable`。fixture 无法预置独立样本时是 `Unverified`；准备或打开出错、内容或错误不符则失败。
缺少 `Read` 时，两项随机读取检查均为 `NotApplicable`。如果 fixture 未声明随机读取能力，检查会被可选跳过；
若 fixture 明确声明不支持，套件会验证门面是否结构化拒绝该操作。

需要同时证明普通边界行为和 provider 的有限范围上限时，必须在
`run.assert_satisfied_with` 中同时要求 `ContractCheckId::RandomAccessBounds` 与
`ContractCheckId::RandomAccessRangeLimit`。只要求 Bounds 不涵盖范围上限；只要求
RangeLimit 也不涵盖 EOF、裁剪或溢出行为。

异步 `RandomAccessCancel` 通过 fixture 注入一次 Pending 读取。实现
`random_access_pending_read_reached(&self, path)`，独立报告读取是否到达 gate；默认实现返回
`FixtureSupport::Unsupported`。套件先 poll 读取，再丢弃该 future，随后查询独立 hook 并解除 gate。
只有 poll 确实返回 `Pending` 且 hook 返回 `FixtureSupport::Supported(true)` 才会通过；没有 Pending、
返回 `Supported(false)` 或 `Unsupported` 都是 `Unverified`。无法注入 gate 时是可选跳过。
hook 错误或 panic，以及解除 gate 后 reader 无法继续使用，都会使检查失败。观测 hook 只能读取
fixture 自身的 instrumentation，不得执行 I/O；该探针不依赖任何特定 runtime。

随机读取上限为零时，取消检查无法发起 arm gate 所需的非空读取。套件仍会打开 reader 并检查长度，
随后将 `RandomAccessCancel` 记为带原因的 `SkippedOptional`，且不会调用 arm 或 disarm。
默认断言接受该跳过；显式要求 `ContractCheckId::RandomAccessCancel` 则不能满足。
这不影响零范围和范围上限检查各自的证据。

迁移写入与临时资源 fixture 时，`WriteBasic`、`WriteIfAbsent`、`WriteDurable`、`WriteLimit`，
以及异步 `WriteOwningOperation` 的新目标写入路径，会先通过 `exists_out_of_band` 检查目标初态。
非覆盖的临时文件或目录持久化也会先检查，包括受支持的原子持久化路径。`Supported(false)` 才允许继续，`Supported(true)` 表示
场景初态不符；不支持观察时为 `Unverified`，hook 出错仍是失败。写入既有目标的场景仍需独立核对原内容
或版本。资源回收继续由 fixture 独立的 `teardown` 负责；teardown 成功不能证明门面操作没有副作用。

异步 pending-read arm hook 还承担部分失败回滚义务：若 arm 返回错误或 panic，套件会同步尝试一次
disarm，因为 hook 可能在失败前已改变 gate 状态。运行结果保留原始 arm 错误或 panic；disarm 失败单独保留在清理证据中。
确定性合成回归覆盖了该路径；目前没有证据表明真实下游 fixture 曾发生 gate 泄漏。

属性中的路径限制探针通过门面提交超限 `stat` 请求，要求结构化的资源限制拒绝。
请求遵守套件的分配预算及声明的绝对／相对路径形式。若另一项路径限制会掩盖所选边界，
则记录带原因的可选探针跳过结果。

`prepare_copy_cancellation` 和 `prepare_write_cancellation` 返回可选的阶段确认探针。
探针必须确认提供者确实停在指定 pending 阶段；套件先丢弃执行 future，再解除门闩。
独立观察验证源内容保持及恢复过程中的发布声明。缺失的可选探针会明确记录，可通过
`run.assert_satisfied_with(&[check_id])` 强制要求指定探针；已执行的探针失败始终使运行失败。

copy fixture 的结果取决于缺失内容。`Native` copy 的准备 hook 不支持时记为 `SkippedOptional`；hook 已返回用例后，如果无法独立观察 source 或 target，则记为 `Unverified`。对已声明的 `ServerSide` 能力，缺少准备或必要的独立观察也会记为 `Unverified`。默认 `prepare_copy` 无法构造场景时可自行覆盖。当前没有专门的 `Clone` 探针，相关观察由共享的 exists hook 提供。

仓库还提供一个独立且不可发布的真实远程后端验证 crate：`fixtures/s3-contract/`。它使用
S3 兼容 endpoint 和同一套公共 testkit，验证真实 range read、create-only write、冲突、取消
以及清理，并且不进入已发布 provider 的依赖图。bucket 必须事先存在；测试只在显式配置 prefix
的唯一子路径下创建并清理对象，不会创建 bucket，也不会清理整个共享 prefix。一次本地 testkit
通过不能作为远程后端证据；
任何关于 S3 兼容性的结论都必须同时记录该 crate 的环境、后端版本、lockfile 和运行输出。
fixture 锁定 `object_store` 0.14.2，默认 adapter 是 `InMemory`；HTTP 测试是单独的本地协议检查，其中包括不可满足 range 时返回 416。两项连接真实 S3 兼容服务的测试默认 ignored，需要 endpoint、已存在的 bucket、凭据和隔离 prefix。源码本身不能证明这些 live 测试已经运行。

## 异步运行与清理的独立超时

示例需要 `futures-util`、启用 `time` 与适用 runtime feature 的 `tokio`。testkit 不选择
runtime 或 deadline。调用方可以分别限制运行和清理时间；fixture 与 suite
必须留在计时 async block 外，以便取消后继续访问 suite：

```rust,ignore
use std::{any::Any, time::Duration};
use futures_util::FutureExt;
use qubit_fs_testkit::{AsyncFileSystemFixture, AsyncFileSystemContractSuite, ContractCheckId};
use std::panic::AssertUnwindSafe;

fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else if let Some(message) = payload.downcast_ref::<&'static str>() {
        (*message).to_owned()
    } else {
        "non-string panic payload".to_owned()
    }
}

async fn check_with_deadlines<F: AsyncFileSystemFixture>(fixture: &F, id: ContractCheckId) {
    let mut suite = AsyncFileSystemContractSuite::new(fixture);
    let run = tokio::time::timeout(Duration::from_secs(30), suite.run_check(id)).await;
    if let Err(run_elapsed) = run {
        // timeout 已 drop run_check，其对 suite 的可变借用已结束。
        let interrupted = suite.run().was_interrupted();
        let cleanup = tokio::time::timeout(
            Duration::from_secs(30),
            AssertUnwindSafe(async { suite.finish().await }).catch_unwind(),
        ).await;
        let cleanup_detail = match cleanup {
            Ok(Ok(())) => "completed".to_owned(),
            Ok(Err(payload)) => format!("panicked ({})", panic_message(payload.as_ref())),
            Err(cleanup_elapsed) => format!("deadline elapsed ({cleanup_elapsed})"),
        };
        let cleanup_complete = suite.run().cleanup().completed();
        panic!("contract {id}: run deadline elapsed ({run_elapsed}); interrupted={interrupted}; cleanup={cleanup_detail}; cleanup_completed={cleanup_complete}");
    }
    suite.run().assert_satisfied_with(&[id]);
}
```

运行和清理使用独立预算，可按 provider 调整。`timeout` 返回后已 drop 运行 future，其对 suite 的
可变借用已结束。运行超时后先读取保留的中断证据，再尝试清理；即使清理成功，原 contract 测试仍必须失败。
清理也超时时，应报告清理尚未完成，并由 fixture 所有者继续恢复；不能声称异步资源已经回收。
协作式 runtime timeout 不能抢占阻塞的 `poll`。

## 异步整文件写入恢复

`qubit-fs` 0.4 的 `begin_write_all` 要求转移数据所有权。异步 Write 阶段验证
`write/owning-operation`、`write/repeated-execute`，并真实调用 Open、Write、Flush、Commit
四阶段的 `prepare_write_cancellation`。`WriteCancellationProbe::poll_reached` 应确认
提供者已经在指定阶段 Pending，等待时按需唤醒调用方；`disarm` 只释放 gate，不启动文件系统
I/O。suite 仅取消执行 future，保留 operation，检查确认进度，再释放 gate 并恢复 writer。

声明 Write 能力却缺少探针时，对应 `write/cancel-*` 会记录带原因的 `SkippedOptional`。
普通 `run.assert_satisfied()` 接受这个明确的可选跳过；
`run.all_applicable_checks_verified()` 或
`run.assert_satisfied_with(&[ContractCheckId::WriteCancelOpen])` 会要求指定证据。
只有请求参数的 case 不能证明阶段到达。不支持 Write 的提供者会验证调用前拒绝，异步取消检查不适用。
同步 Write 目录不包含这些异步要求。

内存 fixture 自测记录四阶段探针调用，并故意遗漏一个阶段检查严格完整性。gate 使用确定性
poll，不依赖 sleep。已有 copy 取消探针继续采用其独立的检查标识和适用规则。

## 文件系统契约更新

List 契约新增可独立执行的 `list/namespace` 和 `list/raw-root-prefix` 检查。
层次路径中的目录必须报告 `Directory`，文件可报告 `File` 或 `Object`。两个 flat listing
scope 会核对独立 seed 的 file-like 类型证据（`File` 或 `Object`）。
`snapshot_namespace_paths` 快照建立完整预期路径集合，必须包含本次检查之前已存在的键；
仅在快照中出现的条目没有独立类型预期。缺少该观察能力时，完整性标记为 **Unverified**。
原始前缀检查区分 `folder`、`folder/a`、`folderish` 与无关键；字面过滤器在非空根范围下验证。

在包含这些项目的同级检出目录中，可运行下面的生态验证命令。`tests` 阶段使用
每条命令都带 `--no-default-features`，显式矩阵为：`rs-fs` 不额外启用 feature 和启用 `async`；
`rs-fs-local` 不额外启用 feature 和启用 `registry`；`rs-fs-registry` 不额外启用 feature 和启用
`async`；`rs-fs-testkit` 不额外启用 feature 和启用 `async`；`rs-mime` 不额外启用 feature，
随后另行运行 `fixtures/s3-contract/`。`ci` 阶段只运行
`rs-fs-testkit/.infra/bin/ci-check.sh`，不会把 downstream 检查加入本 crate CI。两阶段都会
核对所选 crate 的 core 依赖图，并对所选范围内的 Cargo.lock 做前后快照；若验证改动锁文件则失败。
S3 测试需显式配置，不会把被忽略的测试算作通过。

```bash
python3 scripts/check-fs-ecosystem.py --sibling-root .. --phase tests
python3 scripts/check-fs-ecosystem.py --sibling-root .. --phase ci
```

## 恢复所有权

writer／临时资源打开的负面检查遇到 provider 契约违例时，会完整保留 `OpenFailure<R>`。
应检查 `OpenFailureStage`，并区分恢复类型；隔离会话只允许显式清理。
整文件操作通过 `WriterRecovery` / `AsyncWriterRecovery` 的 `Opened` 和 `Rejected`
变体交回所有权。套件不要求健康 provider 人为制造提交失败；不可变失败状态和确认字节数
由 testkit 自身的 recording provider 回归测试验证。

预期的条件拒绝也可能带有已打开 writer。IfAbsent、IfMatch、CreateConflict、WriteLimit
检查在持有会话时，只有确认未发布并显式 abort 后才通过。没有恢复会话时，
保留原始失败状态，并通过独立观察验证目标结果。清理失败时保留
`ContractWriterFailure<WriteAllFailure>` 或
`ContractWriterFailure<ContractAsyncWriteFailure>`：`error()` 表示清理错误，
`writer()` 持有原始失败及恢复责任。恢复不会改变历史状态和字节数。
对于 `WriteLimit`，套件会在超限请求前独立记录目标是否存在。既有的
`CreateOrReplace` 目标还必须独立读取并保留原始字节。typed recovery 清理后，套件独立确认目标仍缺失，
或仍存在且字节不变。缺少观测能力记为 `Unverified`；观测错误或状态变化会使检查失败，
不能用 teardown 成功推断拒绝写入没有副作用。
缺少的可选写取消探针会明确记录为跳过；已执行探针失败仍然失败。既有检查 ID 不变，
范围能力允许时，读取契约增加零长度和 EOF 窗口验证。

`WriteLimit` 的探针预算为 64 KiB。`Maximum(65535)` 可以执行边界及超出一字节的请求；达到 `Maximum(65536)` 或更高时，套件不会分配或发送更大的边界探针，而是记录带原因的 `SkippedOptional`。如果调用方显式要求 `WriteLimit`，该跳过会导致断言失败。同步与异步套件遵循同一规则。

当 `max_write_bytes` 为有限值时，`WriteLimit` 检查整文件请求在声明边界上的写入，
以及超出一个字节的请求。它验证结构化的 `ResourceLimitExceeded` 拒绝，并独立确认
被拒请求后目标仍缺失或内容未变。这不会对同一个打开的 writer 执行多次写入；流式累计
限制由 `qubit-fs` 核心负责。同步核心回归
[`test_open_writer_rejects_cumulative_bytes_over_finite_write_limit`](https://github.com/qubit-ltd/rs-fs/blob/ed022d4f20ad6299d3a28346966244a5866ec248/tests/writer/write_all_failure_tests.rs)
在上限 3 下依次写入 `two`（接受）和 `xx`（拒绝），检查 typed 写入上限错误，并确认
仍打开的 writer 可以 abort。异步核心回归
[`test_async_writer_rejects_cumulative_bytes_over_finite_write_limit`](https://github.com/qubit-ltd/rs-fs/blob/ed022d4f20ad6299d3a28346966244a5866ec248/tests/async_handle_review_tests.rs)
在上限 3 下接受 `abc` 后拒绝 `d`，检查 typed 错误和仅接受了 `abc`，并确认 writer 仍可 abort。
另一个测试 [`test_async_writer_enforces_limit_and_closed_state`](https://github.com/qubit-ltd/rs-fs/blob/ed022d4f20ad6299d3a28346966244a5866ec248/tests/async_handle_review_tests.rs)
还覆盖单次超限 payload 以及 commit 后拒绝写入。

随机访问声明 `Maximum(0)` 时仍可验证空范围。`Bounds` 因探针需要非空读取而记为可选跳过；
`Basic` 和 `Identity` 也仅在打开并检查资源后跳过其非空内容／身份验证。若调用方要求其中
任一检查，必须显式列出对应检查 ID；跳过不满足该要求。

对于临时资源，testkit 0.9.3 遵循 qubit-fs 0.4 将 publication 事实与源资格分开的契约。本套件
检查既有的重复生命周期，包括成功 `keep` 后的发布目标；新增源状态、非法重试、
cleanup 失败与取消由核心及 adapter 回归覆盖。

## 错误与诊断

套件以包含阶段信息的断言消息报告失败。当 capability 未被声明时，套件期望结构化的
`UnsupportedCapability` 错误，其中包含对应 operation 和 required capability context。fixture 映射
或 hook 失败会以 `FixtureError`/`FixtureResult` 失败呈现。

## 排障

| 现象 | 检查项 |
| --- | --- |
| properties 阶段失败 | 确保 ID 非空、capability 没有缺失依赖，且 fixture 路径符合门面约束。 |
| 未声明的核心操作导致失败 | 返回结构化 unsupported-capability 预检错误，而非成功或无关错误。 |
| 多次运行之间状态泄漏 | 创建隔离 fixture，在套件期间保持资源存活，并确保独立的 `teardown` 在没有 `Delete` 能力时也能回收全部资源。 |
| 无法完成 provider 特有断言 | 保持相应可选 hook 为 unsupported，并为该行为添加 provider 自有测试。 |

## 限制与最佳实践

- 契约由 capability 驱动，并不宣称每个 provider 都具备相同 feature 集。
- 平台行为、路径编码、安全边界、服务注册和当前套件覆盖范围外的 capability，仍需由 provider
  自己测试。
- testkit 是开发依赖；不要将其加入 provider 的生产依赖面。

## 延伸阅读

- [README](../README.zh_CN.md)
- [English user guide](user_guide.md)
- [API 文档](https://docs.rs/qubit-fs-testkit)
- [English design](../doc/file_system_testkit_design.md)
- [中文设计](../doc/file_system_testkit_design.zh_CN.md)
