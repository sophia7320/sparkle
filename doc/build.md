# 构建与运行

## 工具链

- 本地默认工具链：Rust stable（当前 1.95.0），已安装 `riscv64gc-unknown-none-elf` 与 `loongarch64-unknown-none` target。
- 评测工具链：`nightly-2025-01-18`（rustc 1.86），已安装两架构 target。
- 内核代码必须同时兼容以上两种工具链，不依赖 nightly 专属特性。

## Makefile 目标

| 目标 | 说明 |
| --- | --- |
| `make all` | 评测入口：构建并生成根目录下的 `kernel-rv` 与 `kernel-la`（ELF），不链接测试 |
| `make build` | 同 `all` |
| `make kernel-rv` | 构建 riscv64 内核并复制为 `kernel-rv` |
| `make kernel-la` | 构建 loongarch64 内核并复制为 `kernel-la` |
| `make verify` | 等价于 `make verify-fast`，用 `cargo verus focus` 验证工作区包 `sparkle-verified`、`ostd`、`virtio` |
| `make verify-fast` | 同 `verify`，跳过重新验证 vendored `vstd` |
| `make verify-full` | 用 `cargo verus verify` 验证同样三个包，同时验证 vendored `vstd` |
| `make check-block` | 块设备正确性测试（默认测试层）：以 `--features block-correctness` 构建并运行双架构测试，并断言页分配器自测通过 |
| `make smoke-block` | 块设备 smoke 测试：以 `--features selftest` 构建，运行页分配器自测，挂载 EXT4 镜像并读取文件 |
| `make run-riscv64` | 在 QEMU 中运行 `kernel-rv` |
| `make run-loongarch64` | 在 QEMU 中运行 `kernel-la` |
| `make clean` | 清理构建产物与 `kernel-rv`、`kernel-la` |

`check-block` 与 `smoke-block` 各有 `-rv` / `-la` 子目标；`block-correctness` feature 隐含启用 `selftest`。两者均断言内核输出包含 `page allocator: OK`，`check-block` 另断言 `block correctness: OK`，`smoke-block` 另断言 `ext4 mount: OK` 与 `ext4 read: OK`。构建与验证目标均依赖 `vendor-restore`，并传入 `source.crates-io` 替换为 `source.vendored-sources` 的 Cargo 配置以使用 `vendor/`。

可使用 `CARGO="cargo +nightly-2025-01-18" make all` 以评测工具链构建。

## 构建流程

- 根 workspace 成员：`ostd`、`kernel`、`virtio`、`tests`、`verified`、`syscall-macros`。
- `kernel` 依赖 `ext4-view` 1.0.0、`ostd`、`sparkle-syscall-macros`、`virtio`，以及可选的 `sparkle-tests`；`kernel/src/fs/ext4.rs` 通过只读 `ext4-view` 访问文件系统。
- `ostd` 的堆分配器使用 `buddy_system_allocator` 的 `LockedHeap<32>`；物理页分配器使用同一 crate 的 `LockedFrameAllocator<33>`，启用 `alloc` feature。
- `syscall-macros` 是过程宏 crate（`sparkle-syscall-macros`），提供 `#[syscall_api]` 与 `#[syscall(Name, Num)]`，为各子系统 API 模块生成 syscall 枚举与基于 `match` 的 `dispatch`。
- 第三方 crate（含 `ext4-view`、`buddy_system_allocator`、`vstd`）以源码形式位于 `vendor/`，离线构建；评测 clone 过滤隐藏文件，`vendor-restore` 从 `vendor-hidden.tar` 恢复 `vendor/` 的隐藏元数据。
- `kernel/build.rs` 按目标架构注入链接脚本 `ostd/src/hal/linker/<arch>.ld` 与 `--gc-sections`。
- 链接地址：riscv64 `0x80200000`，loongarch64 `0x200000`。
- 构建产物为静态 ELF，不依赖动态链接器。

## 评测约束

- 评测在项目根目录执行 `make all`，必须生成 ELF 格式的 `kernel-rv` 与 `kernel-la`。
- 评测 QEMU 以 `-kernel` 加载内核，并附加 `-smp`、`-m`、`-drive`（EXT4 测试磁盘）、virtio-blk/net、`-icount`、`-no-reboot` 等参数。
- 内核输出测试结果后必须主动关机，使 QEMU 进程退出。
- 评测 clone 仓库时过滤所有隐藏文件与目录；构建不得依赖 `.cargo` 等隐藏目录。
- 构建期间禁止在线下载依赖，禁止提交二进制第三方库；第三方库必须以源码形式随仓库提交。
- 不生成 `disk.img`（可选辅助镜像）。

## 当前行为

`make all` 构建的内核不链接测试：`kernel_main` 初始化堆与物理页分配器后调用空的 `main`，随后主动关机，QEMU 退出码为 0。`check-block` 与 `smoke-block` 构建的内核在 `selftest` 下先运行页分配器自测，再运行对应块设备测试。
