# verified — 实验性 Verus 证明套件

本目录是独立的 Verus 形式化验证层，只验证内核纯逻辑与安全不变量的抽象模型；不参与正常内核构建（`make all` 不依赖本目录或 `make verus`）。证明文件与内核源码不共享实现，模型需要与源码同步维护。

## 证明索引

| 文件 | 对应源码 | 验证内容 |
| --- | --- | --- |
| `frame_lock.rs` | `ostd/src/mm/frame_lock.rs` | 帧锁表与 `lock_for` 的索引/范围安全：池内帧索引 `< FRAME_LOCK_COUNT`、低于 `base` 与池尾 `end` 返回 `None`、相邻页映射不同锁索引、池范围溢出检查拒绝回绕 |
| `page_table_index.rs` | `ostd/src/mm/address_space/table.rs`、`vendor/ax-memory-addr/src/lib.rs` | `index(raw, level)` 结果 `< 512`、PTE 偏移 `entry*8` 不越页、`align_down_4k`/`align_offset_4k` 性质、`RootPageNumber` 物理页号往返、叶子路径所有层级（`LEVELS <= 4`）索引合法 |
| `fd_table.rs` | `kernel/src/fs/fd.rs` | `FdTable` 的 `alloc`/`alloc_from`/`set`/`close` 抽象执行模型：成功 fd `< MAX_FDS`、已有槽位保持不变、`alloc` 最低空洞语义、满表返回 `EMFILE`、连续分配 `0..MAX_FDS-1`、`fork_clone` 槽位独立、`dup`/`fork`/`CLONE_FILES` 描述共享抽象模型 |
| `virtio_queue.rs` | `virtio/src/queue.rs`、`virtio/src/state.rs` | `ring_slot` 槽位 `< 16`、描述符/avail/used 环偏移不越界、`begin`/`finish`/`classify_used` 状态机、超时/协议违规进入 `Poisoned` 且 `Poisoned` 终止（`begin` 拒绝、`finish` 保持） |

## 运行

```sh
./verified/check.sh                     # 验证本目录全部 .rs 文件
make verus                              # 等价入口（可选目标）
verus --crate-type lib --no-cheating verified/frame_lock.rs
```

`check.sh` 在调用 Verus 前扫描禁止的信任/作弊记号，并使用 `--no-cheating` 验证每个文件；任一文件失败则非零退出。

## 信任边界与假设

- 证明只针对独立模型，不链接、不替换内核源码；`verified/` 与内核实现之间是人工映射关系。
- 所有常量与算法均按当前源码（基于 `cc8dcd6`）抄录；源码变更后必须同步更新模型与证明。
- 使用已安装的 Verus 0.2026.12.20，信任 Verus 工具自身及其 `vstd` 标准库。
- `--no-cheating` 与 `check.sh` 的关键字扫描禁止 `assume`/`admit`/`external_body`/公理等跳过证明手段；证明中不含额外未验证假设。
- 目标平台为 64 位（riscv64/loongarch64）。Verus 默认 `usize` 位宽小于 64，`page_table_index.rs` 使用 `u64` 建模地址与索引（39 位移位合法），`virtio_queue.rs` 使用 `u64` 建模偏移；`frame_lock.rs`/`fd_table.rs` 使用 `usize`，并在前置条件中约束不发生溢出，实际目标平台满足 64 位无溢出条件。
- `frame_lock.rs` 中 `FRAME_POOL_MB = 128`、`PAGE_SIZE = 4096` 对应默认构建配置（`Makefile` 的 `FRAME_POOL_MB ?= 128`）；`FRAME_LOCK_COUNT = 32768`。
- `fd_table.rs` 中 `try_reserve` 的内存分配失败抽象为 `can_reserve` 参数（`false` 对应 `ENOMEM`），不建模真实分配器/容量；`Vec` 槽位复用真实 `Vec` 规格，但描述共享部分（`fork`/`dup`/`CLONE_FILES`）使用 `Map` 抽象模型，不复现 `Arc` 引用计数与锁同步。

## 按文件列出的已验证项与模型-源码差距

### `frame_lock.rs`

已验证函数/定理：

- `valid_pool_limit`：`limit <= FRAME_LOCK_COUNT` 判定。
- `lock_index`：`lock_for` 索引抽取；成功返回 `index < limit < FRAME_LOCK_COUNT`，失败对应 `raw < base` 或 `(raw - base) / PAGE_SIZE >= limit`。
- `frame_addr`：`base + index * PAGE_SIZE` 在无溢出前提下保持页对齐。
- `checked_pool_end`、`checked_below`：`self_check` 的池尾/下界溢出安全运算。
- `verify_pool_frame`：池内任意帧映射到自身索引。
- `lemma_adjacent_pages_have_distinct_locks`：相邻页得到不同锁索引。
- `lemma_outside_pool_has_no_lock`：`base - PAGE_SIZE` 与池尾 `base + limit * PAGE_SIZE` 返回 `None`。
- `verify_overflowing_pool_end_is_rejected`：溢出池范围返回 `None`。

差距：不建模 `FRAME_LOCKS` 数组、`RwLock` 读写互斥、原子 `Acquire`/`Release` 序与初始化竞态；`self_check` 中对实际 `try_write`/`try_read` 的运行时检查不在证明范围内。

### `page_table_index.rs`

已验证函数/定理：

- `index`：对 `level < 4`（覆盖 riscv64 `LEVELS = 3` 与 loongarch64 `LEVELS = 4`）结果 `< 512` 且等于移位掩码表达式。
- `entry_offset`：`entry < 512` 时 `entry * 8 + 8 <= 4096` 且 8 字节对齐。
- `align_offset_4k`、`align_down_4k`：4K 对齐掩码性质与 `aligned + offset == addr`。
- `root_from_phys`、`root_phys_addr`、`verify_root_roundtrip`：页对齐物理地址的页号往返。
- `verify_leaf_path_levels`：叶子路径遍历层级（0 与 `1..LEVELS`）均满足 `index` 前置条件与上界。

差距：不建模 PTE 标志位编码、`ActivePaging` 具体层级常量、页表页真实内存读写或 `Vec`/帧分配失败；只验证索引与偏移算术。

### `fd_table.rs`

已验证函数/定理：

- `alloc`：最低空洞优先、只改为目标槽位或追加、结果 `< MAX_FDS`、旧槽位保持、满表返回 `EMFILE`、`can_reserve = false` 返回 `ENOMEM` 且不变。
- `alloc_from`：拒绝 `min >= MAX_FDS`、`min..len` 空洞优先、按需增长、结果 `< MAX_FDS` 且 `>= min`、旧槽位保持。
- `set`：`fd >= MAX_FDS` 返回 `EBADF`、按需扩容并替换、返回旧值、其他槽位不变。
- `close`：清空对应槽位并返回旧对象，其他槽位与长度不变。
- `fork_clone`：槽位内容与长度复制相等。
- `verify_fill_table_and_fork_independence`：空表连续 `alloc` 得到 `0..1023` 的全部槽位，满表后返回 `EMFILE`；子表 `close` 不影响父表，且父/子共享描述编号。
- `lemma_dup_shares_description`、`lemma_fork_clone_shares_descriptions`、`lemma_clone_files_shares_table`：共享描述的抽象 `Map` 语义。

差距：不复现 `Mutex` 锁、`Arc` 强/弱引用计数、`FileObject` 具体变体与 fd 标志；`try_reserve` 失败仅由 `can_reserve` 参数模拟，不验证真实分配器；共享描述模型是 `Map` 级抽象，不是对 `Arc<FileDescription>` 的机械精化。

### `virtio_queue.rs`

已验证函数/定理：

- `ring_slot`：`slot < 16`。
- `desc_offset`、`avail_ring_offset`、`used_entry_offset`：各自偏移公式与区域边界（描述符 `< 256`、avail `< 4096`、used `< 8192`）。
- `verify_submit_slot_offset`：`submit` 的 avail 槽位与偏移边界。
- `begin`：仅 `Idle -> InFlight`，其他状态返回 `None`。
- `finish`：仅 `InFlight + Completed -> Idle`；`Timeout`、`ProtocolViolation`、`Poisoned`、`Idle` 均转为/保持 `Poisoned`。
- `classify_used`：`Jump`/`BadId`/`Valid` 判定与源码顺序一致。
- `verify_poison_is_terminal`：`Poisoned` 拒绝 `begin` 且所有 `finish` 保持 `Poisoned`；超时/协议违规必进入 `Poisoned`。
- `verify_classify_used`：分类结果约束。

差距：不建模 `DmaBuffer` 读写、MMIO 内存序/fence、设备并发更新 used ring 的可见性，也不建模 `submit`/`wait_used` 的完整执行路径与 `avail_idx` 回绕行为。

## 静态检查与正常构建

- `./verified/check.sh`：逐个扫描并运行 `verus --crate-type lib --no-cheating <file>`。
- `make all`：不依赖 `verified/` 或 `verus`，保持原有构建行为。
- `git diff --check`：检查空白错误。
