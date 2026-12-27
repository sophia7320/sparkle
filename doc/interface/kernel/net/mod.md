# `kernel::net`

源文件：`net/mod.rs`、`net/api.rs`。模块实现纯内存 loopback IPv4/IPv6 TCP/UDP 网络状态；不访问真实网卡，也不使用 `driver::VirtioNet`。

## 常量与类型

```rust
pub const AF_INET: u16 = 2;
pub const AF_INET6: u16 = 10;
pub const WAKE_ID: usize = 0x3000_0000; // futex 唤醒地址标记
pub const TCP_RX_LIMIT: usize = 256 * 1024;
pub const UDP_RX_LIMIT: usize = 16;
pub const UDP_MAX_PAYLOAD: usize = 65536;
pub const DEFAULT_SOCKBUF: i32 = 212_992;

const TOKEN_BASE: usize = 0x4000_0000;      // 私有
const TOKEN_COUNT: usize = 0x0400_0000;     // 私有

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proto { Tcp, Udp }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SockAddr {
    pub family: u16,
    pub port: u16,       // 主机字节序端口
    pub addr: [u8; 16],  // IPv4 放前 4 字节，其余清零；IPv6 全 16 字节
}

impl SockAddr {
    pub fn any(family: u16) -> Self;
    pub fn loopback(family: u16, port: u16) -> Self;
    pub fn is_any(&self) -> bool;
    pub fn converted(self, family: u16) -> Self;
}

pub struct Datagram {
    pub data: Vec<u8>,
    pub src: SockAddr,
}

#[derive(Clone, Copy)]
pub struct SocketOpts {
    pub reuseaddr: bool,
    pub v6only: bool,
    pub nonblock: bool,
    pub flags: usize, // 初始 2 | 0x8000
    pub sndbuf: i32,
    pub rcvbuf: i32,
    pub nodelay: bool,
}

pub struct Socket {
    pub proto: Proto,
    pub domain: u16,
    pub local: SockAddr,
    pub remote: Option<SockAddr>,
    pub bound: bool,
    pub listening: bool,
    pub pending: VecDeque<usize>, // 已完成连接/待 accept 的对端 token
    pub peer: Option<usize>,      // TCP 连接对端 token
    pub connected: bool,
    pub read_closed: bool,
    pub write_closed: bool,
    pub rx: VecDeque<u8>,         // TCP 接收字节流
    pub dgrams: VecDeque<Datagram>, // UDP 接收数据报
    pub opts: SocketOpts,
}

pub struct NetState {
    next_token: usize, // 私有
    next_port: u16,    // 私有，初始 40000
    pub sockets: BTreeMap<usize, Socket>,
    pub select_deadlines: BTreeMap<usize, Option<u64>>, // 当前无读写路径
    pub wait_args: BTreeMap<usize, usize>,              // 当前无读写路径
}
```

- `SockAddr::any(family)`：`port=0, addr=[0;16]`；`loopback(family,port)`：IPv4 为 `127.0.0.1`（前 4 字节，其余 0），IPv6 为 `::ffff:127.0.0.1`（bytes[10..12]=`0xff,0xff`，bytes[12..16]=`[127,0,0,1]`）。
- `SockAddr::is_any`：判断 `addr` 16 字节全 0（不检查 port/family）。
- `SockAddr::converted(family)`：同族原样返回；IPv4→IPv6 映射为 `::ffff:a.b.c.d`；IPv6→IPv4 使用私有 `v4_from_v6`：`::ffff:a.b.c.d` 取末 4 字节，`::1` 映射 `127.0.0.1`，其他回退全 0；端口不变。
- `Socket::new(proto, domain)`（公开方法）：`local = SockAddr::any(domain)`、`remote=None`、`bound/listening/connected/read_closed/write_closed=false`、`pending/rx/dgrams` 为空、`peer=None`、`opts = SocketOpts::new()`（`reuseaddr=false,v6only=false,nonblock=false,flags=2|0x8000,sndbuf=rcvbuf=DEFAULT_SOCKBUF,nodelay=false`）。
- `NetState::new()` 私有：`next_token=0,next_port=40000`，三张表为空；`select_deadlines`/`wait_args` 仅保留字段与初始化，当前无代码读写；全局状态 `static NET: spin::Lazy<Mutex<NetState>>`（私有）。

## 公开函数

```rust
pub fn is_token(value: usize) -> bool;       // 0x4000_0000..0x4400_0000
pub fn with_net<R>(f: impl FnOnce(&mut NetState) -> R) -> R;
pub fn wake_net();
pub fn prune_dead(state: &mut NetState);
```

- `NetState::alloc_token(&mut self) -> usize`：返回 `TOKEN_BASE + next_token`，`next_token = (next_token + 1) % TOKEN_COUNT`；token 范围 `0x4000_0000..0x4400_0000`（`is_token` 判定）。net socket 以 `FileObject::Socket(token)`（`fs/fd.rs`）关联该 token。
- `NetState::alloc_port(&mut self) -> u16`：从 `next_port`（初始 `40000`，到 `60000` 回绕 `40000`）最多扫描 20000 个端口，跳过任意满足 `proto==Udp && bound && local.port==port && process::has_pipe_writer(token)` 的已占用端口；无可用端口回退 `40000`。
- `with_net(f)`：锁定全局 `NET` 互斥锁并对 `NetState` 执行闭包；闭包内禁止重入 `with_net`、阻塞或休眠。闭包内可调用 `has_pipe_writer`、`fd::alloc_current`、`futex_wake` 等任务/fd 操作，形成 `NET -> TASK_MANAGER -> FdTable`；当前 `net` 闭包不调用 `VFS`（见顶层 README 锁顺序）。
- `wake_net()`：调用 `crate::task::process::futex_wake(UserAddr::from_usize(WAKE_ID), usize::MAX)` 唤醒等待网络重试 futex 地址的任务，并调用 `crate::task::process::wake_poll_waiters()` 将全部 `WaitingPoll` 任务置为 `Runnable` 并入队；两者均获取 `TASK_MANAGER` 锁，`wake_net` 必须在未持有任务锁时调用（`prune_dead` 在 `NET` 锁内调用时形成 `NET -> TASK_MANAGER`）。`process::notify_pipe_event`、`fs::fd::CloseEvents::wake` 及网络收发事件均调用 `wake_net()`。
- `prune_dead(state)`：收集所有 socket 的 `pending` 队列中出现的 token；对 `sockets` 中不在 `pending` 且 `!process::has_pipe_writer(token)` 的 token，删除对应 `Socket`（`has_pipe_writer` 经 `FdTable::has_writer` 匹配 `FileObject::Socket(token)`/`SocketPair`/`PipeWrite`）；若有删除则调用 `wake_net()`。用于回收无进程持有且无监听者挂起的 socket。
- 零成本说明：所有网络状态集中在单张 `BTreeMap` 锁内；TCP/UDP 数据在 `VecDeque` 中自有存储，发送/接收路径不保留设备 DMA 缓冲。`NetState` 为 `BTreeMap`/`VecDeque` 具体类型，无动态 trait 对象。
