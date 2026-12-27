# verified — 实验性 Verus 证明套件

本目录是独立的 Verus 形式化验证层，只验证内核纯逻辑与安全不变量的抽象模型；不参与正常内核构建（`make all` 不依赖本目录、`make verus` 或 `make verus-sync`）。证明文件与内核源码不共享实现，模型随源码变化通过 `source_manifest.txt` 哈希守卫检查。

## 证明索引

完整源码模块覆盖矩阵、逐函数映射和未建模/TCB 说明见 [`COVERAGE.md`](COVERAGE.md)。

| 文件 | 对应源码 | 验证内容 |
| --- | --- | --- |
| `config_parse.rs` | `ostd/src/config.rs` | `parse_usize` 空串/非数字/溢出返回 default、合法数字串精确值 |
| `frame_cache.rs` | `ostd/src/mm/frame.rs` | `FrameCache` 容量/LIFO/取回、帧数 `checked_next_power_of_two` 取整、零页/未对齐释放守卫 |
| `frame_lock.rs` | `ostd/src/mm/frame_lock.rs` | `lock_for` 索引范围、池外/池尾拒绝、相邻页不同索引、溢出安全 |
| `mmio_dma.rs` | `ostd/src/dma.rs`、`ostd/src/mmio.rs` | `alloc_layout` 对齐/边界/溢出、bump 池、DMA/MMIO 访问边界与对齐判定 |
| `page_table_index.rs` | `ostd/src/mm/address_space/table.rs` | `index` 上界、PTE 偏移、4K 对齐、`RootPageNumber` 往返、叶子路径层级 |
| `user_copy.rs` | `ostd/src/mm/address_space/table.rs` | 用户地址范围检查、逐页 chunk 切分与边界 |
| `cow_pte.rs` | `ostd/src/mm/address_space/table.rs` | PTE 权限/COW 元数据不变量、fork/mark_cow/resolve_cow |
| `sync_lock.rs` | `ostd/src/sync.rs` | `RwLock` 读/写状态机、guard 释放、Mutex |
| `vfs_path.rs` | `kernel/src/fs/vfs.rs` | `normalize` 段栈、`.`/`..`/空段处理与根处不下溢 |
| `overlay_fs.rs` | `kernel/src/fs/fs_impls/overlay.rs` | whiteout 优先级、unlink/remove_dir/rename/create 可见性、基础路径映射分支 |
| `fd_table.rs` | `kernel/src/fs/fd.rs` | `FdTable` `alloc`/`alloc_from`/`set`/`close`/`fork_clone`、满表与共享描述抽象 |
| `fd_desc.rs` | `kernel/src/fs/fd.rs` | offset saturating、lseek、detached 切片读写、CloseEvents、detach、rename 前缀、write_pipe 唤醒/request_resched 条件 |
| `process_state.rs` | `kernel/src/task/process.rs` | 信号掩码/动作、ITIMER_REAL、exit/signal wait status、sigwait 完成清理、WaitingSignal 中断、resched/唤醒调度决策 |
| `vma.rs` | `kernel/src/task/process.rs` | VMA 覆盖/重叠、`gaps_in`、range 切分与 lazy page 权限 |
| `net_state.rs` | `kernel/src/net/mod.rs` | token/port 分配、SockAddr any/loopback/is_any、IPv4/IPv6 映射 |
| `virtio_queue.rs` | `virtio/src/queue.rs`、`virtio/src/state.rs` | 环槽位/偏移边界、begin/finish/classify、Poisoned 终止 |
| `virtio_blk.rs` | `virtio/src/blk.rs` | 扇区请求校验、请求缓冲布局与描述符边界 |
| `virtio_net.rs` | `virtio/src/net.rs` | 特性协商、MAC 解码、NetQueue poison 状态机、包缓冲边界 |

## 运行与源码同步

```sh
./verified/check.sh                     # 校验 manifest + 全部 .rs 证明
make verus                              # 等价入口
./verified/sync_master.sh               # 合并 master 后校验（make verus-sync）
verus --crate-type lib --no-cheating verified/frame_lock.rs
```

- `check.sh` 先校验 `source_manifest.txt` 中每个被建模源文件的 SHA-256；任一映射文件变化即报 `STALE` 并以非零退出，不静默验证陈旧模型。
- `update_manifest.sh` 仅在源码变更已评审、对应证明已同步更新且重新验证后使用，刷新 manifest 哈希。
- `sync_master.sh` / `make verus-sync`：要求工作区干净；拒绝在 `master`/`main` 或 detached HEAD 上执行；优先使用本地 `master`，否则使用 `origin/master`（设置 `VERUS_SYNC_FETCH=1` 时先执行 `git fetch origin master`）；若目标分支已是 HEAD 祖先则 no-op，否则 `git merge --no-edit` 并在冲突时明确失败（保留 `git merge --abort` 提示）；合并后运行 `./verified/check.sh`。实验分支代码不会被合并回 master。
- `source_manifest.txt` 记录被证明模型引用的 `ostd/`、`kernel/`、`virtio/`、`vendor/` 源文件哈希；修改这些源文件后需按上述流程复核证明并更新 manifest。
- `check.sh` 在调用 Verus 前扫描禁止的信任/作弊记号，并使用 `--no-cheating` 验证每个文件；任一文件失败则非零退出。

## 信任边界与假设

- 证明只针对独立模型，不链接、不替换内核源码；`verified/` 与内核实现之间是人工映射关系。
- 常量与算法按当前源码转录；源码变更后必须同步更新模型与证明（由 manifest 守卫提示）。
- 使用已安装的 Verus 0.2026.12.20，信任 Verus 工具自身及其 `vstd` 标准库。
- `--no-cheating` 与 `check.sh` 的关键字扫描禁止 `assume`/`admit`/`external_body`/公理等跳过证明手段；证明中不含额外未验证假设。
- 目标平台为 64 位（riscv64/loongarch64）。Verus 默认 `usize` 位宽不足 64，地址/偏移模型使用 `u64` 表示 64 位目标；小范围索引/计数使用 `usize` 时加范围约束。
- 未建模或属于 TCB 的内容（unsafe 硬件访问、volatile 页表/DMA/MMIO、锁原子序与并发、allocator、ext4-view 外部实现、ELF 装载、syscall ABI、QEMU 启动路径等）逐项列在 [`COVERAGE.md`](COVERAGE.md) 中。

## 模型-源码差距摘要

- `fd_table.rs`：`try_reserve` 内存分配失败抽象为 `can_reserve` 参数；不建模真实分配器/容量、`Mutex` 与 `Arc` 引用计数；共享描述部分使用 `Map` 抽象。
- 源码基准已同步到当前合并后的 master（`kernel/src/fs/fd.rs` 的 `write_pipe` 重调度与 `kernel/src/task/process.rs` 的 KernelCompat 信号等待/退出状态/调度改动）。
- `fd_desc.rs`：不建模 `Mutex`/`Arc` 并发、实际用户态拷入拷出与 VFS 内容；rename 租户路径用组件序列抽象前缀规则；`write_pipe` 仅建模成功写入后的唤醒/`request_resched` 条件。
- `frame_lock.rs`：不建模 `FRAME_LOCKS` 数组存储、锁对象与原子 `Acquire`/`Release` 序；`self_check` 的运行时锁测试不在证明范围。
- `page_table_index.rs` / `cow_pte.rs` / `user_copy.rs`：不建模 PTE 标志位具体编码、volatile 页表读写、真实帧复制、TLB flush、以及 per-page-table 锁并发。
- `process_state.rs`：不建模 `TASK_MANAGER` 锁、进程表、trap frame 修改与信号处理函数调用；定时器模型忠实反映源码 `set_real_timer(..., None)` 不改动现有 `alarm_*` 字段；`complete_sigwait_locked` 的 `trailing_zeros()+1` 最低置位选择抽象为模型参数，`sigtimedwait_current` 超时与 `finish_syscall` 完整控制流只建模核心决策函数。
- `vma.rs`：用按 `start` 排序的 `Vec` 抽象 BTreeMap；验证单次查询/切分与 `gaps_in` 结构，不建模 resident 集合和实际映射调用。
- `overlay_fs.rs`：按源码证明 whiteout 始终优先且无清除路径（对已 whiteout 路径 create/rename 后仍不可见）；不建模 ext4/内存 VFS 内容与锁。
- `net_state.rs`：不建模 socket 队列内容、阻塞唤醒与 TCP/UDP 状态机；端口 20000 次轮询模型验证范围与回退，不验证具体避开占用端口的完备性。
- `virtio_queue.rs` / `virtio_blk.rs` / `virtio_net.rs`：不建模 DMA buffer 读写、fence/MMIO 内存序、设备并发更新 used ring、transport 初始化状态协商与完整 submit/wait_used 路径。
- `mmio_dma.rs`：DMA/MMIO 模型验证布局与边界判定算术，不建模裸指针 volatile 访问、池静态存储地址和单线程约束。
- `sync_lock.rs`：只验证原子状态转移的线性化语义，不建模 CAS 重试循环、公平性、内存序和 UnsafeCell 数据访问。
