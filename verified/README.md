# verified — 实验性 Verus 证明套件

本目录是独立的 Verus 形式化验证层，只验证内核纯逻辑与安全不变量的抽象模型；不参与正常内核构建（`make all` 不依赖本目录、`make verus` 或 `make verus-sync`）。证明文件与内核源码不共享实现，模型随源码变化通过 `source_manifest.txt` 哈希守卫检查。

## 证明索引

完整源码模块覆盖矩阵、逐函数映射和未建模/TCB 说明见 [`COVERAGE.md`](COVERAGE.md)。

| 文件 | 对应源码 | 验证内容 |
| --- | --- | --- |
| `config_parse.rs` | `ostd/src/config.rs` | `parse_usize` 空串/非数字/溢出返回 default、合法数字串精确值 |
| `frame_cache.rs` | `ostd/src/mm/frame.rs` | `FrameCache` 容量/LIFO/取回、帧数 `checked_next_power_of_two` 取整、零页/未对齐释放守卫 |
| `frame_lock.rs` | `ostd/src/mm/frame_lock.rs` | `lock_for` 索引范围、池外/池尾拒绝、相邻页不同索引、溢出安全（模型常量取 Makefile 默认 `FRAME_POOL_MB=256`） |
| `mmio_dma.rs` | `ostd/src/dma.rs`、`ostd/src/mmio.rs` | `alloc_layout` 对齐/边界/溢出、bump 池、DMA/MMIO 访问边界与对齐判定 |
| `page_table_index.rs` | `ostd/src/mm/address_space/table.rs` | `index` 上界、PTE 偏移、4K 对齐、`RootPageNumber` 往返、叶子路径层级 |
| `user_copy.rs` | `ostd/src/mm/address_space/table.rs` | 用户地址范围检查、逐页 chunk 切分与边界 |
| `cow_pte.rs` | `ostd/src/mm/address_space/table.rs` | PTE 权限/COW/`shared` 元数据不变量、fork/mark_cow/resolve_cow、共享页 fork 保持非 COW 可写 |
| `sync_lock.rs` | `ostd/src/sync.rs` | `RwLock` 读/写状态机、guard 释放、Mutex |
| `vfs_path.rs` | `kernel/src/fs/vfs.rs` | `normalize` 段栈、`.`/`..`/空段处理与根处不下溢；`TimeSpec::now` 微秒拆分 |
| `overlay_fs.rs` | `kernel/src/fs/fs_impls/overlay.rs` | whiteout 优先级、`unlink` 移交数据/基础层读取失败语义、remove_dir/rename/create 可见性、基础路径映射分支（含 `ld-musl-*` -> libc.so）、`path_inode` 掩码、`set_times` 拒绝/物化语义 |
| `fd_table.rs` | `kernel/src/fs/fd.rs` | `FdSlot`/cloexec、`alloc_slot` rlimit 上界、`set`/`close`/`fork_clone`、`set_cloexec`/`take_cloexec`、满表与共享描述抽象 |
| `fd_desc.rs` | `kernel/src/fs/fd.rs` | offset saturating、lseek、切片读写、CloseEvents、detach、rename 前缀、`set_times` detached/path 分支、nonblock 空管道动作、`write_pipe` 唤醒/`request_resched`、console `suppress_resched` |
| `process_state.rs` | `kernel/src/task/process.rs` | 信号掩码/动作、ITIMER_REAL、wait status、sigwait 完成清理、siginfo 布局、WaitingSignal 中断、`suppress_resched`/`wake_grace`/唤醒调度决策、需要调度时必入队、dequeue 哨兵与定时兜底调度、`rt_sigsuspend` 掩码保存/恢复、`wait4` pid<=0 匹配、clone 父先入队、`rearm_timer` tick 条件、default/prlimit rlimit、robust futex 匹配/owner-died/遍历上限、`get_robust_list` pid/空地址/写回 |
| `vma.rs` | `kernel/src/task/process.rs` | VMA 覆盖/重叠、`gaps_in`、range 切分、lazy page 权限、`overlaps_kernel_identity`、`next_mmap_addr` 与 `allocate_mmap_addr` 跳过/上限、brk/mmap 20 MiB 单次分配上限 |
| `shm.rs` | `kernel/src/task/process.rs` | SysV `shmget` 页取整/零大小/20 MiB 上限、按 key 复用/CREATE 语义、`shmctl` 仅 `IPC_RMID` 合法 |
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

- `fd_table.rs`：`try_reserve` 内存分配失败抽象为 `can_reserve` 参数；不建模真实分配器/容量、`Mutex` 与 `Arc` 引用计数；共享描述部分使用 `Map` 抽象；`take_cloexec` 契约验证 cloexec 槽位清空与非 cloexec 保留，不强制返回集合的顺序。
- 源码基准已同步到合并后的 master `0755f06c5f`（含 rlimits、robust futex、`suppress_resched`、时间戳/`set_times`、`O_CLOEXEC`/`FdSlot`、musl loader 映射、nonblock pipe、mmap/brk 20 MiB 上限、`allocate_mmap_addr`、`rt_sigsuspend`、`wait4` pid0、`wake_grace`、dequeue 哨兵与定时兜底调度、SysV 共享内存、`shared` PTE 元数据与 `map_shared_frame`、`get_robust_list`、需求分页用户栈、`O_TMPFILE`/unlink 数据移交等改动）。
- `vfs_path.rs`：新增 `TimeSpec::now` 拆分模型；`FileMeta` 时间戳字段与 `Vfs::set_times` trait 默认返回 false 不由 `normalize` 模型覆盖。
- `fd_desc.rs`：不建模 `Mutex`/`Arc` 并发、实际用户态拷入拷出与 VFS 内容；rename 租户路径用组件序列抽象前缀规则；`write_pipe` 建模成功写入后的唤醒/`request_resched` 条件；`SocketPair` 新增 atomic flags 字段对 `CloseEvents` 无行为影响，故未纳入事件模型；`write_console` 的 `suppress_resched` 以纯函数模型覆盖。
- `frame_lock.rs`：不建模 `FRAME_LOCKS` 数组存储、锁对象与原子 `Acquire`/`Release` 序；`self_check` 的运行时锁测试不在证明范围；模型常量按 Makefile 默认 `FRAME_POOL_MB=256` 取值，hal 在未设置 `SPARKLE_FRAME_POOL_MB` 时回退 128 MiB。
- `page_table_index.rs` / `cow_pte.rs` / `user_copy.rs`：不建模 PTE 标志位具体编码、volatile 页表读写、真实帧复制、TLB flush、以及 per-page-table 锁并发。
- `process_state.rs`：不建模 `TASK_MANAGER` 锁、进程表、trap frame 修改与信号处理函数调用；`set_sigaction` 对同 `tgid` 多线程的安装抽象为单进程状态；定时器模型忠实反映 `set_real_timer(..., None)` 不改动现有 `alarm_*` 字段；`complete_sigwait_locked` 的 `trailing_zeros()+1` 最低置位选择抽象为模型参数，`sig_codes`/`sig_pids` 索引读取抽象为所选 code/pid 参数；siginfo 写入布局与 `suppress_resched`/`wake_grace`/`has_other_runnable` 决策、dequeue 哨兵与兜底调度（完整 `handle_timer_interrupt` 循环和队列存储未建模）、`rt_sigsuspend` 掩码保存/恢复（源码在已有可投递信号返回 EINTR 时仍保留新掩码与 `sigsuspend_active=true`）、`wait4` `pid<=0` 一律匹配任意子进程（不区分进程组）、clone 父先入队、`rearm_timer` 仅可投递信号臂化 tick、default/prlimit rlimit、robust futex 位判定/写回/128 步上限均以纯模型验证，完整 `finish_syscall` 循环与 `wake_robust_list` 用户内存读取仍属抽象边界。
- `vma.rs`：用按 `start` 排序的 `Vec` 抽象 BTreeMap；验证单次查询/切分与 `gaps_in` 结构，不建模 resident/shm_regions 集合和实际映射调用；`next_mmap_addr`/`allocate_mmap_addr` 模型抽象掉页对齐与 checked_add 溢出细节，仅验证内核 identity 跳过、VMA 重叠跳过和用户上限；`unmap_mapped_pages` 回滚未建模。
- `overlay_fs.rs`：按源码证明 whiteout 始终优先且无清除路径（对已 whiteout 路径 create/rename 后仍不可见）；`unlink` 模型抽象移交的 `(data, FileMeta)` 与基础层读取成功条件；`set_times` 模型抽象 ext4/内存 VFS 实际写入与 materialize 子步骤；不建模 ext4/内存 VFS 内容与锁。
- `shm.rs`：不建模真实帧分配失败回滚、`SHM_TABLE` 锁、段 ID 生成器与用户地址映射；仅验证 `shmget` 大小取整/上限、key 查找与 `shmctl` 命令约束。
- `net_state.rs`：不建模 socket 队列内容、阻塞唤醒与 TCP/UDP 状态机；端口 20000 次轮询模型验证范围与回退，不验证具体避开占用端口的完备性。
- `virtio_queue.rs` / `virtio_blk.rs` / `virtio_net.rs`：不建模 DMA buffer 读写、fence/MMIO 内存序、设备并发更新 used ring、transport 初始化状态协商与完整 submit/wait_used 路径。
- `mmio_dma.rs`：DMA/MMIO 模型验证布局与边界判定算术，不建模裸指针 volatile 访问、池静态存储地址和单线程约束。
- `sync_lock.rs`：只验证原子状态转移的线性化语义，不建模 CAS 重试循环、公平性、内存序和 UnsafeCell 数据访问。
