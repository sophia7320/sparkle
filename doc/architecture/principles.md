# 设计原则

[架构总览](README.md) / 设计原则

## 1. 框内核与安全边界

- 内核采用框内核（framekernel）模型：`unsafe` Rust 与汇编集中在 `ostd/`；`kernel/`、`console/`、`virtio/`、`syscall-macros/` 保持安全 Rust。
- `ostd` 对外只暴露安全接口；每个 `unsafe` 块必须在内部以 `// SAFETY:` 说明其前提。
- 架构相关代码只存在于 `ostd/src/hal/**`。内核中的 `kernel/src/hal/` 只是对 `ostd::hal` 的重导出 facade，不包含架构条件编译。
- `AddressSpace` 与地址空间策略保持架构无关；架构差异通过 `ostd::hal::paging::Arch` 实现 `PagingArch` trait 注入，并使用静态分派，无运行时查表。

## 2. 平台与运行模型

- 目标平台为 QEMU `virt`，支持 riscv64 与 loongarch64；两个架构均实现完整用户态与系统调用路径。
- 内核单 hart 运行，无 SMP 与内核抢占；用户态任务可通过 supervisor timer 中断在系统调用返回、阻塞等待和调度点之外被抢占。
- 非裸机目标（host）仅用于 `cargo check` 等静态检查，通过 `hal/host` 桩模块提供编译期回退，不用于实际运行。
- 硬件与设备前提封装在 HAL 与链接脚本中；trap 入口、上下文切换、信号帧布局由 `ostd` 定义并与内核共享 ABI。

## 3. 依赖与离线构建

- 第三方依赖以源码形式 vendored 在 `vendor/`；构建不访问网络。
- 仓库提交 `vendor-hidden.tar`，`make` 在构建前恢复隐藏元数据，以兼容评测 clone 过滤隐藏目录的情况。
- 依赖方向固定：

  | 依赖关系 | 约束 |
  | --- | --- |
  | `kernel` → `ostd` | 只能调用 `ostd` 的安全接口 |
  | `kernel` → `console` | 仅用于日志格式化输出 |
  | `kernel` → `virtio` | 通过 `virtio::Transport`/`DmaBuffer` 适配设备 |
  | `virtio` → `ostd` | 禁止依赖；`virtio` 只定义协议与 trait |
  | `tests` → `kernel` | 测试独立 crate，仅在测试内核中链接 |
  | 内核 → `tests` | 禁止；普通内核不链接测试库，也无测试专用 Cargo feature |

## 4. 性能与零成本

- 注解式系统调用分派在编译期生成 `match`，无运行时字符串查找、无链接段扫描、无额外堆分配。
- 平台页表/设备后端采用静态 `cfg` 选择，架构差异不进入热路径分支。
- 内存访问采用调用者提供闭包的接口，避免内核侧临时拷贝；用户内存访问通过 `&[&[u8]]` / `&mut [&mut [u8]]` 切片组交给闭包。
- 单页用户访问使用栈上单元素切片并直接获取内容页帧锁，不分配 `Vec`。
- 物理帧生命周期由 `FrameTracker` 与 `Arc` 在类型层保证；单页回收经过帧缓存，避免频繁进入 buddy 分配器。
- 地址空间激活缓存当前根页号 `ACTIVE_ROOT`；根未变化时跳过 `switch_root` 与 TLB 刷新。
- 文件系统元数据与路径映射使用有界缓存；块读取尽量直接读入目标缓冲区，对齐路径避免 4 KiB 栈中转。

## 5. 同步与锁规则

- `ostd::sync` 提供忙等自旋锁 `Mutex<T>`、`RwLock<T>` 与 `SingleHart<T>`；持有自旋锁期间禁止阻塞、睡眠、可能分配/缺页的路径与重 CPU 计算。
- 锁的顺序与粒度在 [内存子系统](memory/README.md)、[任务子系统](task/README.md)、[文件系统](fs/README.md) 与接口文档中分别声明；跨子系统顺序以 [内核接口索引](../interface/kernel/README.md) 为准。
- 页表页锁保护页表页内的 PTE 与 `PteMeta`；内容页帧锁按物理页号保护页框内容；两者不混用。
- `SingleHart<T>` 标记只能在单 hart 执行流中通过外部锁持有、本身非 `Send` 的值（如 `ext4_view::Ext4`）。

## 6. 可验证性与文档契约

- 主线不携带形式化验证规格或验证产物；形式化验证在独立实验分支维护，并以主线代码为对象。
- 接口文档采用声明式写法，只描述当前事实、签名、不变量与错误契约，不记录实现历史或评审过程。
- 每个公开方法/函数说明其依赖的其他公开项（见 [接口文档约定](../interface/README.md)）。
- 设计行为变化必须同步更新对应架构主题页与接口文档。

## 相关文档

- [组件划分](components.md)
- [内存子系统锁协议](memory/README.md#锁与不变量)
- [内核锁顺序](../interface/kernel/README.md)
- [接口文档约定](../interface/README.md)
