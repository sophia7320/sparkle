# 构建与运行

## 工具链

- 仓库根 `rust-toolchain.toml` 固定 `nightly-2025-01-18`（rustc 1.86）及 `riscv64gc-unknown-none-elf`、`loongarch64-unknown-none` target。
- 内核代码必须与该工具链兼容，不依赖 nightly 专属特性。
- `rust-analyzer` 本体独立使用 stable 工具链中的二进制；Neovim/rustaceanvim 直接指向该二进制，不使用 `rustup run stable rust-analyzer`，以保持子进程 `cargo`/`rustc` 遵循项目 pin。
- 不在 `rust-toolchain.toml` 中添加 `rust-analyzer` 等可选组件。

## Makefile 目标

| 目标 | 说明 |
| --- | --- |
| `make all` | 评测入口：构建并生成根目录下的 `kernel-rv` 与 `kernel-la`（ELF），不链接测试 |
| `make build` | 同 `all` |
| `make kernel-rv` | 构建 riscv64 内核并复制为 `kernel-rv` |
| `make kernel-la` | 构建 loongarch64 内核并复制为 `kernel-la` |
| `make check-block` | 块设备正确性测试（默认测试层）：构建 `sparkle-test-kernel` 并以空白磁盘运行双架构测试，断言页分配器自测与块设备正确性测试通过 |
| `make smoke-block` | 块设备 smoke 测试：构建 `sparkle-test-kernel` 并以 EXT4 镜像运行双架构测试，运行页分配器自测并挂载 EXT4 读取文件 |
| `make run-riscv64` | 在 QEMU 中运行 `kernel-rv` |
| `make run-loongarch64` | 在 QEMU 中运行 `kernel-la` |
| `make user-smoke` | 构建 riscv64 正常内核 `sparkle-kernel` 与 EXT4 镜像，运行 U-mode `write`/`getpid`/`exit` 测试 |
| `make official-test` | 复现官方评测流程：依赖 `all`，准备官方磁盘镜像（默认使用 `../release-pre-20250615/sdcard-{rv,la}.img`，缺失时回退到 `testsuite/root`），用官方 QEMU 参数运行并校验输出；`ARCH=riscv64`（默认）或 `ARCH=loongarch64` 选择架构 |
| `make official-image` | 仅准备官方测试镜像（release 模式从对应架构 SD 卡镜像提取所选测试并生成根目录包装脚本及 `/bin/{busybox,sh,sleep,ls}`；`OFFICIAL_IMG_SOURCE=rootfs` 回退到原有根目录布局镜像） |
| `make official-full` | 在所选套件上运行除 `OFFICIAL_FULL_EXCLUDE` 外的全部测试组 |
| `make official-full-image` | 仅准备 `official-full` 使用的测试镜像 |
| `make clean` | 清理构建产物与 `kernel-rv`、`kernel-la` |

`check-block` 与 `smoke-block` 各有 `-rv` / `-la` 子目标，均构建 `sparkle-tests` 的 `sparkle-test-kernel` 并链接 `sparkle_kernel` 与 `sparkle_tests`；测试内核的 `run_disk_tests` 根据磁盘内容自动选择 EXT4 smoke 或块设备正确性测试。两者均断言内核输出包含 `page allocator: OK`，`check-block` 另断言 `block correctness: OK`，`smoke-block` 另断言 `ext4 mount: OK` 与 `ext4 read: OK`。构建目标均依赖 `vendor-restore`，并传入 `source.crates-io` 替换为 `source.vendored-sources` 的 Cargo 配置以使用 `vendor/`。

可使用 `CARGO="cargo +nightly-2025-01-18" make all` 以评测工具链构建。

## 官方测试镜像

- 镜像来源为 `oscomp/testsuits-for-oskernel` 的 `pre-20250615` release，包含 `sdcard-rv.img` 与 `sdcard-la.img`；本地目录由 `RELEASE_DIR`（默认 `../release-pre-20250615`）指定，单个镜像路径可用 `OFFICIAL_RELEASE_IMG` 覆盖。
- 下载与解压：

  ```bash
  gh release download pre-20250615 -R oscomp/testsuits-for-oskernel -p 'sdcard-*.img.xz'
  xz -dk sdcard-rv.img.xz sdcard-la.img.xz
  ```

  镜像准备目标在对应 `.img` 缺失且 `.xz` 存在时自动解压；镜像缺失时自动回退到 `testsuite/root` 布局，也可通过 `OFFICIAL_IMG_SOURCE=rootfs` 显式选择回退模式。
- 镜像根目录为 `/glibc` 与 `/musl`，各自包含 `basic`、`busybox`、`lua`、`ltp`、`lmbench` 等测试组及 `*_testcode.sh` 脚本；组标记带 `-glibc` / `-musl` 后缀。
- 架构选择：`ARCH=riscv64`（默认）使用 `kernel-rv`、`sdcard-rv.img` 与 `qemu-system-riscv64`；`ARCH=loongarch64` 使用 `kernel-la`、`sdcard-la.img` 与 `qemu-system-loongarch64`。
- 镜像准备：`official-image` 与 `official-full-image` 从所选套件（`OFFICIAL_SUITE=glibc|musl`，默认 `glibc`）提取顶层文件与 `basic` 目录到新的 ext4 镜像，跳过 1.6 GB 的 `ltp` 目录以避免整盘导入超出内核内存；生成根目录 `*_testcode.sh` 包装脚本，将套件 busybox 链接为 `/busybox`，并以符号链接提供 `/bin/{busybox,sh,sleep,ls}`。原始 release 镜像内容不变。
- 测试组选择：`OFFICIAL_BASIC_GROUPS`（默认 `basic busybox lua`）控制 `official-test` 的组；`official-full` 运行所选套件内除 `OFFICIAL_FULL_EXCLUDE`（默认 `ltp`）外的全部组。
- 运行与校验：`official-test` 与 `official-full` 依赖 `all`，保留官方 QEMU 命令行：riscv64 使用 `-machine virt`、`-bios default`、`virtio-blk-device`、`virtio-net-device`；loongarch64 使用 `virtio-blk-pci`、`virtio-net-pci`、`hostfwd`；两者均带 `-no-reboot`、`-icount shift=3,align=off,sleep=off`、`-rtc base=utc,clock=vm`，仓库根目录存在 `disk.img`（riscv64）或 `disk-la.img`（loongarch64）时追加为 `x1` 块设备。`OFFICIAL_MEM`、`OFFICIAL_SMP`、`OFFICIAL_TIMEOUT`、`OFFICIAL_FULL_TIMEOUT` 分别控制 `-m`、`-smp` 与超时时间。QEMU 输出实时显示并保存到 `target/official-<arch>.log`；执行结果校验测试组 START/END 标记一致且无缺组，`basic` 组另由 `test_runner.py` 校验全部测例通过，JSON 保存到 `target/official-<arch>.log.json`。

## 构建流程

- 根 workspace 成员：`ostd`、`kernel`、`virtio`、`tests`、`syscall-macros`。
- `kernel` 是库 `sparkle_kernel` 与二进制 `sparkle-kernel` 的组合，依赖 `ext4-view` 1.0.0、`ostd`、`sparkle-syscall-macros`、`sparkle-console`、`log`，不依赖测试库；`kernel/src/fs/ext4.rs` 通过只读 `ext4-view` 访问文件系统。
- `tests` 是库 `sparkle_tests` 与测试二进制 `sparkle-test-kernel` 的组合，依赖 `sparkle-kernel`、`ostd`、`sparkle-console`、`ext4-view`；测试二进制链接内核库与测试库，使用自定义 `kernel_main` 运行测试。
- `kernel` 依赖 `virtio` 与 `ostd`，在 `kernel/src/driver/virtio` 实现 `virtio::Transport`（MMIO 与 PCI 传输）与 `virtio::DmaBuffer` 适配器，并通过 `sparkle_kernel::driver` 暴露 `VirtioBlk`、`probe_block`、`BlockError`、`SECTOR_SIZE`；`virtio` 不依赖 `ostd`，`ostd` 不依赖 `virtio`。
- `ostd` 的堆分配器使用 `buddy_system_allocator` 的 `LockedHeap<32>`；物理页分配器使用同一 crate 的 `LockedFrameAllocator<33>`，启用 `alloc` feature。
- `syscall-macros` 是过程宏 crate（`sparkle-syscall-macros`），提供 `#[syscall_api]` 与 `#[syscall(Name, Num)]`，为各子系统 API 模块生成 syscall 枚举与基于 `match` 的 `dispatch`。
- 第三方 crate（含 `ext4-view`、`buddy_system_allocator` 等）以源码形式位于 `vendor/`，离线构建；评测 clone 过滤隐藏文件，`vendor-restore` 从 `vendor-hidden.tar` 恢复 `vendor/` 的隐藏元数据。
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

`make all` 构建的 `sparkle-kernel` 不含测试：`kernel_main` 初始化日志、堆与物理页分配器后，在 riscv64 下初始化 `fs` 并启动用户 init，在 loongarch64 下不执行额外启动流程，随后主动关机，QEMU 退出码为 0。`check-block` 与 `smoke-block` 使用 `sparkle-test-kernel`，其 `kernel_main` 先运行页分配器自测，再由 `run_disk_tests` 自动选择 EXT4 smoke 或块设备正确性测试。
