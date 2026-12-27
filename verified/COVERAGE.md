# verified 覆盖矩阵

本表把 `ostd/`、`kernel/`、`virtio/` 的主要源文件/函数映射到具体证明文件，或明确列出未建模原因（TCB/信任边界/接口/外部依赖）。模型均以仓库当前源码为准，源码变化由 `source_manifest.txt` 哈希守卫检查。

## 证明文件与验证函数/定理

| 证明文件 | 覆盖源码 | 已验证内容 |
| --- | --- | --- |
| `config_parse.rs` | `ostd/src/config.rs` | `parse_usize` 的 64 位模型：空串/非数字/十进制溢出返回默认值；合法数字串返回精确前缀值 |
| `frame_cache.rs` | `ostd/src/mm/frame.rs` | `FrameCache::take/put/take_phys` 栈式容量与 LIFO 往返、满缓存拒绝；`alloc` 零页拒绝与 `checked_next_power_of_two` 取整；`free_pages` 零页/未对齐守卫 |
| `frame_lock.rs` | `ostd/src/mm/frame_lock.rs` | `init` 计数上界、`lock_for` 索引范围与 `< FRAME_LOCK_COUNT`、低于 base/池尾拒绝、相邻页不同索引、池范围溢出检查（模型常量取 Makefile 默认 `FRAME_POOL_MB=256`；hal 未设置环境变量时回退 128） |
| `mmio_dma.rs` | `ostd/src/dma.rs`、`ostd/src/mmio.rs` | `alloc_layout` 对齐/边界/溢出、bump 池单调不重叠；`check`/`check_aligned` 与 `offset + size <= len` 等价；MMIO 对齐检查 |
| `page_table_index.rs` | `ostd/src/mm/address_space/table.rs`、`vendor/ax-memory-addr/src/lib.rs` | `index(raw, level)` `< 512`（level 0..3）、PTE 偏移 `entry*8` 不越页、4K 对齐工具、`RootPageNumber` 往返、叶子路径层级合法 |
| `user_copy.rs` | `ostd/src/mm/address_space/table.rs` | `with_user_read/write` 范围检查 `checked_add`/`USER_VA_LIMIT`、逐页 chunk 切分边界与推进 |
| `cow_pte.rs` | `ostd/src/mm/address_space/table.rs` | PTE/COW/`shared` 元数据不变量：`map_user_page`/`map_shared_page`/`update_entry_perm`/`mark_cow`/`resolve_cow`；COW 页禁止 PTE 写位，共享页 fork 保持非 COW 可写，只有 resolve 恢复 COW 写权限并置 dirty |
| `sync_lock.rs` | `ostd/src/sync.rs` | `RwLock` 读者/写者状态机：`try_read` 计数与上界、`try_write` 独占、读/写 guard drop；`Mutex` try/unlock；合法状态保持 |
| `vfs_path.rs` | `kernel/src/fs/vfs.rs` | `normalize` 段栈模型：cwd 仅过滤空段、path 空段/`.` 忽略、`..` 弹栈且根处不下溢、普通段追加、输出非空且以 `/` 开头；`TimeSpec::now` 微秒拆分与纳秒范围 |
| `overlay_fs.rs` | `kernel/src/fs/fs_impls/overlay.rs` | whiteout 优先级、`exists`/`is_dir`、`unlink` 移交数据及基础层读取失败语义、`remove_dir`/`rename`/`create` 可见性与状态转移、`map_base_path` 分支顺序与后缀保留（含 `ld-musl-*` -> `/musl/lib/libc.so`）、`path_inode` 掩码规则、`set_times` 拒绝/物化/失败语义 |
| `fd_table.rs` | `kernel/src/fs/fd.rs` | `FdSlot{object,cloexec}`、`alloc_slot(min,limit)` rlimit 上界、`alloc`/`alloc_from`/`set`/`close`/`fork_clone`：结果 `< MAX_FDS`、旧槽位保持、最低空洞、满表 `EMFILE`、连续分配 `0..1023`、fork 槽位独立、`set_cloexec`/`cloexec`、`take_cloexec` 清空 cloexec 槽位并保留其他 |
| `fd_desc.rs` | `kernel/src/fs/fd.rs` | `advance` saturating；`lseek` SET/CUR/END 与溢出/负值/非法 whence；`read_slice_at`/`write_slice_at` 边界与增长；`CloseEvents` 记录/追加/清空；detach nlink 下溢保护与目标切换；rename 组件前缀替换；`set_times` detached/path 分支；nonblock 空读/写动作；`write_pipe` 成功写入后唤醒读端并 `request_resched`；`write_console` 触发 `suppress_resched` |
| `process_state.rs` | `kernel/src/task/process.rs` | `sig_bit`、`set_sigprocmask` 清除 KILL/STOP、`set_sigaction` 拒绝与 `SIG_IGN` 清 pending、`set/get_real_timer` remaining/saturating、`exit_wait_status`/`signal_wait_status`、`complete_sigwait_locked` 匹配清理（含清 `sigsuspend_active`）与结果、`write_siginfo` 布局、`WaitingSignal` 中断、`finish_syscall` `suppress_resched`/`wake_grace`/唤醒决策、`dequeue_runnable` `usize::MAX` 哨兵与 `handle_timer_interrupt` 兜底重入队、`sigsuspend_current` 掩码保存/恢复与 `deliver_pending_locked` 恢复语义、`wait4`/退出/强杀 `pid <= 0` 匹配、`clone_process` 父先入队、`rearm_timer` 仅可投递信号臂化 tick、`request_resched`/`suppress_resched`、`default_rlimits`/`prlimit_current`、robust futex 匹配/owner-died/WAITERS/128 步遍历上限 |
| `vma.rs` | `kernel/src/task/process.rs` | `vma_perm` 覆盖查询、`overlaps` 等价、`gaps_in` 空洞边界/排序/不相交、`remove_vmas_range`/`set_vma_perms` 单 VMA 切分、`map_lazy_page` 权限规则、`overlaps_kernel_identity`、`next_mmap_addr` 与 `allocate_mmap_addr` 跳过 identity/VMA 重叠/用户上限、brk/mmap 20 MiB 单次分配上限 |
| `shm.rs` | `kernel/src/task/process.rs` | `shmget` 页取整/零大小/20 MiB 上限、按 key 复用与 `IPC_CREAT` 分支、`shmctl` 仅 `IPC_RMID` 合法 |
| `net_state.rs` | `kernel/src/net/mod.rs` | `is_token` 范围、`alloc_token` 回绕、`alloc_port` 端口范围与 20000 次轮询、`SockAddr` any/loopback/is_any、`v4_from_v6`/`converted` 地址映射 |
| `virtio_queue.rs` | `virtio/src/queue.rs`、`virtio/src/state.rs` | `ring_slot`/desc/avail/used 偏移边界、`begin`/`finish`/`classify_used`、timeout/协议违规 poison 且 Poisoned 终止 |
| `virtio_blk.rs` | `virtio/src/blk.rs` | `validate_request` 零长度/对齐/最大长度/容量/加法溢出、请求 header/data/status 缓冲布局不重叠且不越界、描述符数量 `< QUEUE_SIZE` |
| `virtio_net.rs` | `virtio/src/net.rs` | `negotiate_features` 现代 VERSION_1 要求与特性掩码、`decode_mac` 小端字节、`NetQueueState` poison/post/take_pending/next_used、RX/TX 包缓冲边界 |

## 按源码模块的覆盖状态

| 源码路径/模块 | 状态 | 证明或未建模原因 |
| --- | --- | --- |
| `ostd/src/config.rs` | 已验证 | `config_parse.rs`（`parse_usize`） |
| `ostd/src/dma.rs` | 已验证（纯逻辑） | `mmio_dma.rs`；volatile 裸指针读写与非安全分配器属于 TCB |
| `ostd/src/mmio.rs` | 已验证（边界/对齐） | `mmio_dma.rs`；volatile 硬件访问属于 TCB |
| `ostd/src/sync.rs` | 已验证（状态机） | `sync_lock.rs`；CAS 重试、内存序与 `UnsafeCell` 数据访问未建模 |
| `ostd/src/mm/frame.rs` | 已验证（缓存/取整） | `frame_cache.rs`；buddy allocator 实际分配与物理页清零未建模 |
| `ostd/src/mm/frame_lock.rs` | 已验证 | `frame_lock.rs`；锁对象与原子读写序未建模 |
| `ostd/src/mm/mod.rs` | 已验证（守卫/常量） | `frame_cache.rs` 的 `free_pages` 守卫；`FRAMES`/`LockedFrameAllocator` 属于外部依赖/TCB |
| `ostd/src/mm/address_space/table.rs` | 已验证（索引/范围/COW 元数据） | `page_table_index.rs`、`user_copy.rs`、`cow_pte.rs`；实际页表内存访问、锁、TLB flush 与帧复制未建模 |
| `ostd/src/mm/address_space/mod.rs`、`paging.rs` | 接口/未建模 | 仅类型重导出与 `PagingArch` 接口声明；实现由 HAL 提供 |
| `ostd/src/hal/mod.rs`、`hal/{riscv64,loongarch64}/paging.rs` | 部分引用 | 默认 `FRAME_POOL_MB`/`PAGE_SIZE`/`LEVELS` 被模型引用；页表项位操作/虚拟内存映射未建模（架构细节属于 HAL/TCB） |
| `ostd/src/hal/{riscv64,loongarch64,host,...}` 其余模块 | TCB/未建模 | 启动汇编、trap 入口、中断、信号帧、串口、关机等特权/硬件绑定，不提供可独立验证的纯逻辑接口 |
| `ostd/src/alloc.rs`、`ostd/src/lib.rs`、`ostd/src/task/mod.rs` | TCB/未建模 | 全局分配器封装、crate 入口、用户态进入与 trap frame 传递依赖 unsafe/硬件 |
| `kernel/src/fs/vfs.rs` | 已验证（`normalize`） | `vfs_path.rs`；`Vfs` trait 全局挂载与锁未建模 |
| `kernel/src/fs/fd.rs` | 已验证（fd 表/描述符/事件） | `fd_table.rs`、`fd_desc.rs`；`Mutex`/`Arc` 并发、VFS 实际 I/O 与用户拷贝未建模 |
| `kernel/src/fs/fs_impls/overlay.rs` | 已验证（合并视图/whiteout/映射分支） | `overlay_fs.rs`；ext4 读取、内存 VFS 内容、锁和分配未建模 |
| `kernel/src/fs/fs_impls/mem.rs`、`root.rs`、`procfs.rs`、`devfs.rs`、`ext4.rs` | 未建模（内容存储/路由/外部 ext4-view） | 仅共享路径拆分/路由模式；实际目录树、inode 分配和外部 ext4 解析不在纯逻辑证明范围（ext4-view 为 vendored 外部实现） |
| `kernel/src/fs/api.rs`、`fs/mod.rs` | 系统调用接线/TCB | 参数 ABI 转发与全局锁获取；具体 fd/path 逻辑由上述模块模型覆盖 |
| `kernel/src/task/process.rs` | 部分已验证（VMA/信号/定时器/阻塞状态） | `vma.rs`、`process_state.rs`；完整调度队列、futex/pipe 等待、ELF 装载、地址空间实际映射、TaskManager 锁与进程生命周期未建模 |
| `kernel/src/task/elf.rs`、`init.rs`、`task/mod.rs`、`task/api.rs` | 未建模/TCB | ELF64 解析/装载、init 进程创建、调度与 syscall 转发；依赖用户内存/trap/启动路径 |
| `kernel/src/net/mod.rs` | 已验证（token/port/SockAddr） | `net_state.rs`；socket 队列读写、阻塞唤醒锁与循环 TCP/UDP 状态机未建模 |
| `kernel/src/net/api.rs` | 部分辅助逻辑未建模/TCB | syscall 参数解析、iov/msghdr 用户拷贝、socket 队列收发与阻塞策略；地址转换规则由 `net_state.rs` 覆盖 |
| `kernel/src/trap.rs`、`syscall/mod.rs`、`syscall/api.rs`、`syscall-macros/` | TCB/未建模 | 中断/系统调用入口、寄存器 ABI、宏注册分派与错误码转换；各子系统 handler 逻辑在其模型文件中覆盖 |
| `kernel/src/driver/**`、`kernel/src/hal/**`、`kernel/src/sync/**`、`kernel/src/mm/**`、`kernel/src/lib.rs`、`main.rs`、`logging.rs`、`panic.rs` | TCB/接线/未建模 | 硬件寄存器、PCI/MMIO、全局分配器初始化、日志输出、panic 关机与 crate 接线 |
| `virtio/src/queue.rs`、`virtio/src/state.rs` | 已验证 | `virtio_queue.rs` |
| `virtio/src/blk.rs` | 已验证（请求校验/布局） | `virtio_blk.rs`；设备 reset/状态协商/DMA 读写与传输层实现未建模 |
| `virtio/src/net.rs` | 已验证（特性/MAC/队列状态/包边界） | `virtio_net.rs`；DMA fence、设备并发 used ring 可见性与 transport 未建模 |
| `virtio/src/transport.rs`、`virtio/src/lib.rs` | 接口/TCB | trait 与常量声明、模块导出；具体传输实现位于 `kernel/src/driver` |
| `console/`、`tests/`、`syscall-macros/` | 范围外/未建模 | 控制台格式化、测试框架与过程宏实现；不属于内核纯逻辑安全不变量 |
| `vendor/**` | 外部实现 | 除 `ax-memory-addr` 对齐工具（`page_table_index.rs` 引用）外均为 vendored 第三方实现/分配器，不展开证明 |

## 模型-源码差距与观察

- 独立模型不链接内核源码；常量与算法需随源码同步维护（`source_manifest.txt`）。
- `usize` 位宽：Verus 默认 `usize` 位宽小于 64，地址/偏移/计数模型使用 `u64` 表示 64 位目标（少量计数器使用 `usize` 并加范围约束）。
- 源码基准已同步到合并后的 master `0755f06c5f`（含 rlimits、robust futex、`suppress_resched`、时间戳/`set_times`、`O_CLOEXEC`/`FdSlot`、musl loader 映射、nonblock pipe、mmap/brk 20 MiB 上限、`allocate_mmap_addr`、`rt_sigsuspend`、`wait4` pid0、`wake_grace`、dequeue 哨兵与定时兜底调度、SysV 共享内存、`shared` PTE 元数据与 `map_shared_frame`、`get_robust_list`、需求分页用户栈、`O_TMPFILE`/unlink 数据移交等改动）。
- `fd_table.rs`：`try_reserve` 失败抽象为 `can_reserve`；`Arc` 引用计数、锁、真实分配器能力未建模；共享描述用 `Map` 抽象；`take_cloexec` 契约保证 cloexec 槽位清空、其他槽位保留以及返回项均为 cloexec，但不强制返回顺序。
- `process_state.rs`：定时器模型忠实反映源码 `set_real_timer(..., None)` 不会修改 `alarm_next_us/interval_us`（`None` 分支保持原状）；`SIGKILL`/`SIGSTOP` 拦截按源码条件建模。`set_sigaction` 对同 `tgid` 多线程的安装抽象为单进程状态。`complete_sigwait_locked` 将源码 `trailing_zeros()+1` 选出的 signo 与 `sig_codes`/`sig_pids` 读取作为模型参数，不验证最低置位选择算法与索引边界；`sigtimedwait_current` 超时分支与 `finish_syscall` 完整控制流只建模核心决策函数；`handle_timer_interrupt` 仅建模兜底入队/出队决策与哨兵，完整循环、队列存储与 `earliest_deadline_us` 未建模；`sigsuspend_current` 模型忠实反映源码在已有可投递信号返回 EINTR 时仍保留新掩码与 `sigsuspend_active=true`（待后续投递/exec/sigwait 清理）；`wait4`/唤醒将 `pid <= 0` 一律视为任意子进程（未区分进程组）；rlimits/robust futex 仅建模纯逻辑部分。
- `overlay_fs.rs`：源码中 `whiteouts` 只在 unlink/remove_dir/rename 插入、没有清除路径；模型证明了 whiteout 始终优先于 mem/base，因此对已 whiteout 路径 `create_file`/`mkdir` 成功后仍不可见（忠实反映当前源码行为）。`set_times` 模型抽象 ext4/内存 VFS 实际写入与 materialize 子步骤。
- `vma.rs`：BTreeMap 用按 `start` 排序的 `Vec` 表示；VMA 完整集合的全局不重叠不变量在操作循环层面另行维护，本文件验证单次查询/切分与 `gaps_in` 的结构性质；`next_mmap_addr` 与 `allocate_mmap_addr` 模型抽象掉页对齐与 checked_add 溢出细节，仅验证内核 identity/VMA 重叠跳过和用户上限，`unmap_mapped_pages` 回滚未建模。
- `vfs_path.rs`：`FileMeta` 时间戳字段与 `Vfs::set_times` trait 默认 false 不在 `normalize` 模型内，新增 `TimeSpec::now` 拆分模型。
- 所有证明均使用 `verus --crate-type lib --no-cheating`，不包含 `assume`/`admit`/`external_body`/公理；信任 Verus 工具与 `vstd`。
