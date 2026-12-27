# `sparkle-syscall-macros`

源码：`syscall-macros/src/lib.rs`、`syscall-macros/Cargo.toml`。

过程宏 crate（`proc-macro = true`）：通过属性宏声明系统调用处理模块并在编译期生成 syscall 枚举与 `match` 分派。

## 属性宏

```rust
#[proc_macro_attribute]
pub fn syscall_api(_attr: TokenStream, item: TokenStream) -> TokenStream;

#[proc_macro_attribute]
pub fn syscall(_attr: TokenStream, _item: TokenStream) -> TokenStream;
```

### `#[syscall_api]`

- 标注内联模块（`pub mod api { ... }` 等）；必须为带花括号的内联模块，否则编译期报错（`"#[syscall_api] requires an inline module"`）。属性参数当前忽略（`_attr` 未解析）。
- 扫描模块内全部 `Item::Fn`；对其属性中的 `#[syscall(Name, Num)]` 解析并移除该属性，保留其它属性。
- 解析规则（`parse_syscall_attr`）：
  - 语法严格为 `#[syscall(Name, Num)]`；`Name` 为路径，取最后一段标识符；`Num` 为 `u16` 整数字面量。多余 token 或格式错误编译期报错（`"expected \`#[syscall(Name, Num)]\`"`）；缺名称报 `"missing syscall name"`。
  - 同一函数上重复 `#[syscall]` 报 `"duplicate #[syscall] attribute"`。
  - 同一模块内名称重复报 `"duplicate syscall name \`<name>\`"`，编号重复报 `"duplicate syscall number <num> (already used by \`<prev>\`)"`。
- 生成的模块内容在原有项之后追加：

```rust
// 有处理函数时：
#[repr(u16)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Syscall {
    Name = Num,
    // ...
}

// 无处理函数时：
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Syscall {}

#[allow(dead_code)]
pub fn dispatch(
    num: u16,
    args: &crate::syscall::SyscallArgs,
) -> Option<crate::syscall::SyscallResult> {
    let _ = args;
    match num {
        Num => Some(handler(args)),
        // ...
        _ => None,
    }
}
```

- 每个处理函数按 `handler(args)` 直接调用（传 `&SyscallArgs`），要求其返回类型与 `crate::syscall::SyscallResult` 兼容、参数类型为 `&crate::syscall::SyscallArgs`；类型不匹配由 Rust 编译器报错，宏本身不校验函数签名。
- 生成代码依赖调用方 crate 中存在的 `crate::syscall::SyscallArgs` 与 `crate::syscall::SyscallResult` 类型别名。
- 当前语法仅支持单一编号 `#[syscall(Name, Num)]`，不支持按架构区分编号或 `ctx` 参数；两个架构使用同一编号（Linux asm-generic）。

### `#[syscall]`

- 仅在 `#[syscall_api]` 模块内作为处理函数标记被识别并移除。
- 独立使用时生成编译错误：`"#[syscall] must be used inside a #[syscall_api] module"`。

## 依赖

`proc-macro2 = 1.0.107`、`quote = 1.0.47`、`syn = 2.0.119`（`full` 特性）。

## 零成本与安全

- 分派完全展开为编译期 `match`，无静态表、无链接段、无运行时注册/字符串比较、无额外分配。
- 生成代码为安全 Rust；编号与名称唯一性在编译期检查，避免运行期冲突。
- 信任边界：生成的 `dispatch` 以 `u16` 编号匹配；未知编号返回 `None`，由内核中央分派层映射为 `ENOSYS`。
