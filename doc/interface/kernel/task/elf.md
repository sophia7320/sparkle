# `kernel::task::elf`

源文件：`task/elf.rs`（私有模块，内部接口有效范围为 `sparkle_kernel` crate）。

## 公开项（crate 内）

```rust
pub struct LoadedElf {
    pub space: AddressSpace,
    pub entry: UserAddr,      // 实际入口：有 PT_INTERP 时为解释器入口，否则主程序入口
    pub main_entry: UserAddr, // 主程序 e_entry（ET_DYN 加 PIE_BASE）
    pub base: UserAddr,       // 解释器装载基址（无解释器时为 0）
    pub brk_start: UserAddr,  // 主程序 PT_LOAD 最高页末（页对齐）
    pub phdr: UserAddr,       // 主程序程序头表地址
    pub phentsize: u16,
    pub phnum: u16,
}

pub fn is_elf(bytes: &[u8]) -> bool;
pub fn load_elf(
    elf: &[u8],
    read_file: &mut impl FnMut(&str) -> Option<Vec<u8>>,
) -> Option<LoadedElf>;
pub fn setup_user_stack(loaded: &mut LoadedElf, argv: &[&str]) -> Option<UserAddr>;
```

- `is_elf`：`bytes.starts_with(&[0x7f, b'E', b'L', b'F'])`。
- 私有常量：`ELFCLASS64=2`、`ELFDATA2LSB=1`、`ET_EXEC=2`、`ET_DYN=3`、`PT_LOAD=1`、`PT_INTERP=3`、`PT_PHDR=6`、`PF_X=1`、`PF_W=2`、`PF_R=4`、`PIE_BASE=0x0010_0000`、`INTERP_BASE=0x2000_0000`；`pub(crate) const USER_STACK_EAGER_PAGES = 16`（初始栈帧只需映射栈顶 16 页，其余栈页由 `SharedSpace` 的懒分配 VMA 按需映射）。

## `load_elf`

流程：

1. 读取 `e_type`（偏移 16，`u16` LE）；`main_bias = if ET_EXEC { 0 } else { PIE_BASE }`。
2. 创建新 `AddressSpace::new()?`；调用私有 `load_image(&mut space, elf, main_bias)?` 得到主程序 `ImageInfo`。
3. 若主程序存在 `PT_INTERP`（解释器路径非空且以 `/` 开头，由 `read_file(interp_path)?` 读取解释器 ELF）：按解释器 `e_type == ET_DYN` 选择 `interp_bias = INTERP_BASE`，否则 0；调用 `load_image(&mut space, &interp_bytes, interp_bias)?`；`entry = interp.entry`，`base = UserAddr::from_usize(interp_bias)`。无解释器时 `entry = main.entry`、`base = UserAddr::default()`（0）。
4. 映射用户栈顶部：`stack_start = USER_STACK_TOP - USER_STACK_PAGES * PAGE_SIZE`（两架构 `USER_STACK_PAGES=256`，栈区虚拟范围为 1 MiB）；仅对顶部 `USER_STACK_EAGER_PAGES=16` 页（64 KiB）逐页 `map_user_page(UserAddr, UserPerm::READ | UserPerm::WRITE)`，失败返回 `None`；其余栈页由 `SharedSpace::new` 登记为 `LazyVma` 并在首次访问/内核用户拷贝时按需映射零页。
5. **`rt_sigreturn` trampoline 映射**：若 `SIGRETURN_TRAMPOLINE_BYTES` 非空：
   - `page = SIGRETURN_TRAMPOLINE_VA.align_down_4k()`；
   - `space.map_user_page(page, UserPerm::READ | UserPerm::WRITE)` 失败返回 `None`；
   - `space.write_user(page, SIGRETURN_TRAMPOLINE_BYTES)` 失败返回 `None`；
   - `space.set_user_page_perm(page, UserPerm::READ | UserPerm::EXEC)` 失败返回 `None`。
   这样每个新地址空间都包含位于 `SIGRETURN_TRAMPOLINE_VA`（两架构当前均为 `0x0000_003f_ffff_f000`）的可执行 trampoline 页，内容为 HAL 的 `SIGRETURN_TRAMPOLINE_BYTES`（riscv64/loongarch64 指令序列不同）。
6. 返回 `LoadedElf { space, entry, main_entry: main.entry, base, brk_start: main.brk_end, phdr: main.phdr, phentsize: main.phentsize, phnum: main.phnum }`。

私有 `load_image(space: &mut AddressSpace, elf: &[u8], bias: usize) -> Option<ImageInfo>`：

- 校验 ELF magic、`e_ident[4]==ELFCLASS64`、`e_ident[5]==ELFDATA2LSB`、`e_type ∈ {ET_EXEC,ET_DYN}`、`e_machine == LOGICAL ELF_MACHINE`；
- `entry = bias + e_entry`（偏移 24，checked_add）；
- `phoff = e_phoff`（偏移 32，u64 as usize）；`phentsize`（偏移 54，u16）；`phnum`（偏移 56，u16）；要求 `phentsize >= 56 && phnum != 0`；
- 遍历 `phnum` 个程序头（每个位于 `phoff + index * phentsize`，溢出失败）：
  - `PT_INTERP`：读取 `offset = p_offset`（+8）、`filesz = p_filesz`（+32）；从 ELF 数据取范围，截到第一个 NUL；UTF-8 且非空且以 `/` 开头才记录解释器路径；否则失败；不进行段映射。
  - `PT_PHDR`：`phdr_addr = bias + p_vaddr`（+16）。
  - `PT_LOAD`：读取 `flags`（+4）、`file_offset`（+8）、`p_vaddr`（+16）、`filesz`（+32）、`memsz`（+40）；要求 `filesz <= memsz`、`file_offset + filesz <= elf.len()`；`memsz == 0` 跳过；`vaddr = bias + p_vaddr`、`seg_end = vaddr + memsz`、`page_start = vaddr & !(PAGE_SIZE-1)`、`page_end = align_up(seg_end)`；校验 `page_start < page_end && page_end <= LOGICAL USER_VA_LIMIT`；更新 `brk_end = max(brk_end, page_end)`；权限由 `PF_R/PF_W/PF_X` 转为 `UserPerm::READ/WRITE/EXEC`；对 `[page_start,page_end)` 每页先 `map_user_page(va, perm | UserPerm::WRITE)`（失败立即返回 `None`，后续页不继续映射；已建立映射不显式回滚，由调用者丢弃 `space`），并把每页最终权限合并加入 `page_perms`（同页多个段权限取并集）；映射完成后 `space.write_user(UserAddr::from_usize(vaddr), &elf[file_offset..file_offset+filesz])` 拷贝文件数据（BSS 由零页填充）；写入失败返回 `None`。
  - 其他段忽略。
- 计算 `phdr`：若出现 `PT_PHDR` 使用其地址；否则以首个 `PT_LOAD` 的 `(offset,p_vaddr)` 计算 `bias + p_vaddr + (phoff - offset)`（`saturating_sub`；无 PT_LOAD 失败）；
- 遍历 `page_perms` 调用 `space.set_user_page_perm(page, perm)` 应用最终权限（失败返回 `None`）；
- 返回 `ImageInfo { entry, brk_end, phdr, phentsize, phnum, interp }`。

约束：仅支持 ELF64 小端及单个 `PT_INTERP` 解释器；不支持多解释器、压缩段或非 `ET_EXEC`/`ET_DYN`；`brk_start` 只按主程序段计算；装载失败返回 `None`，由调用者映射错误（`execve` 对 ELF 魔数存在但加载失败返回 `EINVAL`，非 ELF 返回 `ENOEXEC`）。

## `setup_user_stack`

```rust
pub fn setup_user_stack(loaded: &mut LoadedElf, argv: &[&str], envp: &[&str]) -> Option<UserAddr>;
```

- 计算初始栈基址：`base = (USER_STACK_TOP - (0x1000 + USER_STACK_INITIAL_OFFSET)) & !0xf`（当前 `USER_STACK_INITIAL_OFFSET=16`，即 `USER_STACK_TOP - 0x1010` 对齐 16）；所有写入经 `loaded.space.write_user`，失败返回 `None`。
- 字符串区起点：`env_count = envp.len().max(1)`，`pointer_words = 41 + argv.len() + env_count`，`string_offset = (pointer_words * 8 + 15) & !15`，`string_cursor = base + max(string_offset, 0x100)`。依次写入每个 `argv` 字符串（`stack_write_string`：写入字节 + NUL，检查 `cursor + len + 1 < USER_STACK_TOP`，返回原指针并推进游标）；`execfn = argv 首项指针`，`argv` 为空时在字符串区写入 `"/init"` 作为 `execfn`。环境字符串：`envp` 为空时写一个默认 `PATH=/sbin:/usr/sbin:/bin:/usr/bin` 指针，否则按传入 `envp` 逐项写入；随后写入 `ARCH_NAME`（`ostd::hal::ARCH_NAME`）与 16 字节熵（`fill_entropy`：`current_time_us() ^ (bytes.as_mut_ptr() as usize as u64) ^ 0x9e37...` xorshift64 逐字节），记录 `platform_pointer` 与 `random_pointer`。
- 在 `base` 处构造 64 位小端字数组：
  - `argc = argv.len() as u64`；
  - 紧跟 `argv.len()` 个 `argv` 指针；
  - NULL 结束 `argv`；
  - `envp`：按输入顺序的 `envp.len()` 个指针（为空时为默认 `PATH=...` 一项），然后 NULL；
  - `auxv` 对（key,value）：`AT_PHDR(3)=loaded.phdr`、`AT_PHENT(4)=phentsize`、`AT_PHNUM(5)=phnum`、`AT_PAGESZ(6)=PAGE_SIZE`、`AT_BASE(7)=loaded.base`、`AT_FLAGS(8)=0`、`AT_ENTRY(9)=loaded.main_entry`、`AT_UID(11)=0`、`AT_EUID(12)=0`、`AT_GID(13)=0`、`AT_EGID(14)=0`、`AT_PLATFORM(15)=platform_pointer`、`AT_HWCAP(16)=0`、`AT_CLKTCK(17)=100`、`AT_SECURE(23)=0`、`AT_RANDOM(25)=random_pointer`、`AT_HWCAP2(26)=0`、`AT_EXECFN(31)=execfn`，最后 `(0,0)` 终止并补一个 0 字结束 auxv；
- 返回 `base` 作为初始 `sp`。`argv` 为空时实际写入 `execfn` 字符串但不写入 `argv` 指针；调用者（`execve`/`start_init`）通常保证至少一个 argv 项。
- 不验证 `auxv` 的 `AT_PHDR` 是否落在映射范围；初始栈帧写入顶部 16 页内；`base` 以下到栈底的其余栈页由 `SharedSpace::new` 建立懒分配 VMA，访问时零页映射，不额外保留 guard 页。
