# 构建与运行

## 工具链

- 本地默认工具链：Rust stable（当前 1.95.0），已安装 `riscv64gc-unknown-none-elf` 与 `loongarch64-unknown-none` target。
- 评测工具链：`nightly-2025-01-18`（rustc 1.86），已安装两架构 target。
- 内核代码必须同时兼容以上两种工具链，不依赖 nightly 专属特性。

## Makefile 目标

| 目标 | 说明 |
| --- | --- |
| `make all` | 评测入口：构建并生成根目录下的 `kernel-rv` 与 `kernel-la`（ELF） |
| `make build` | 同 `all` |
| `make kernel-rv` | 构建 riscv64 内核并复制为 `kernel-rv` |
| `make kernel-la` | 构建 loongarch64 内核并复制为 `kernel-la` |
| `make verify` | 在 `verified/` 中运行 `cargo verus verify` |
| `make run-riscv64` | 在 QEMU 中运行 `kernel-rv` |
| `make run-loongarch64` | 在 QEMU 中运行 `kernel-la` |
| `make clean` | 清理构建产物与 `kernel-rv`、`kernel-la` |

可使用 `CARGO="cargo +nightly-2025-01-18" make all` 以评测工具链构建。

## 构建流程

- `kernel/build.rs` 按目标架构注入链接脚本 `ostd/src/hal/linker/<arch>.ld` 与 `--gc-sections`。
- 链接地址：riscv64 `0x80200000`，loongarch64 `0x200000`。
- 构建产物为静态 ELF，不依赖动态链接器。
- 内核 workspace 只包含 `ostd` 与 `kernel`，无第三方依赖，可离线构建。

## 评测约束

- 评测在项目根目录执行 `make all`，必须生成 ELF 格式的 `kernel-rv` 与 `kernel-la`。
- 评测 QEMU 以 `-kernel` 加载内核，并附加 `-smp`、`-m`、`-drive`（EXT4 测试磁盘）、virtio-blk/net、`-icount`、`-no-reboot` 等参数。
- 内核输出测试结果后必须主动关机，使 QEMU 进程退出。
- 评测 clone 仓库时过滤所有隐藏文件与目录；构建不得依赖 `.cargo` 等隐藏目录。
- 构建期间禁止在线下载依赖，禁止提交二进制第三方库；第三方库必须以源码形式随仓库提交。
- 不生成 `disk.img`（可选辅助镜像）。

## 当前行为

内核启动后在串口输出 `Hello, world!`，随后主动关机，QEMU 退出码为 0。
