use crate::syscall::syscall_api;

const EBADF: isize = -9;
const EFAULT: isize = -14;
const EINVAL: isize = -22;
#[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
const ENOENT: isize = -2;
#[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
const ENOTDIR: isize = -20;
#[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
const EEXIST: isize = -17;
#[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
const ERANGE: isize = -34;
#[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
const ENOSYS: isize = -38;
#[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
const ENOMEM: isize = -12;

#[syscall_api]
mod handlers {
    #[allow(unused_imports)]
    use super::*;
    use crate::syscall::{SyscallArgs, SyscallResult};

    #[syscall(GetCwd, 17)]
    pub fn sys_getcwd(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            super::getcwd_impl(args)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(Dup, 23)]
    pub fn sys_dup(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            super::dup_impl(args)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(Dup3, 24)]
    pub fn sys_dup3(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            super::dup3_impl(args)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(MkdirAt, 34)]
    pub fn sys_mkdirat(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            super::mkdirat_impl(args)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(UnlinkAt, 35)]
    pub fn sys_unlinkat(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            super::unlinkat_impl(args)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(Umount2, 39)]
    pub fn sys_umount2(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            super::umount2_impl(args)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(Mount, 40)]
    pub fn sys_mount(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            super::mount_impl(args)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(Chdir, 49)]
    pub fn sys_chdir(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            super::chdir_impl(args)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(OpenAt, 56)]
    pub fn sys_openat(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            super::openat_impl(args)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(Close, 57)]
    pub fn sys_close(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            super::close_impl(args)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(Pipe2, 59)]
    pub fn sys_pipe2(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            super::pipe2_impl(args)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(GetDents64, 61)]
    pub fn sys_getdents64(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            super::getdents64_impl(args)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(Read, 63)]
    pub fn sys_read(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            super::read_impl(args)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(Write, 64)]
    pub fn sys_write(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            super::write_impl(args)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let fd = args.args[0];
            let addr = args.args[1];
            let len = args.args[2];
            if fd != 1 && fd != 2 {
                return EBADF;
            }
            if len == 0 {
                return 0;
            }
            let Ok(result) = isize::try_from(len) else {
                return EINVAL;
            };
            let mut buf = [0u8; 256];
            let mut done = 0usize;
            while done < len {
                let chunk = core::cmp::min(len - done, buf.len());
                let Some(va) = addr.checked_add(done) else {
                    return EFAULT;
                };
                if !ostd::mm::copy_from_user(va, &mut buf[..chunk]) {
                    return EFAULT;
                }
                ostd::hal::console_write_bytes(&buf[..chunk]);
                done += chunk;
            }
            result
        }
    }

    #[syscall(Fstat, 80)]
    pub fn sys_fstat(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            super::fstat_impl(args)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }
}

pub use handlers::*;

#[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
mod basic_impl {
    use super::*;
    use crate::fs::vfs::{normalize, with_vfs};
    use crate::syscall::{SyscallArgs, SyscallResult, read_user_cstring};
    use crate::task::process::{FdKind, with_current_process};
    use alloc::string::{String, ToString};
    use alloc::vec;
    use alloc::vec::Vec;

    const AT_FDCWD: isize = -100;
    const O_ACCMODE: usize = 3;
    const O_WRONLY: usize = 1;
    const O_CREATE: usize = 0x40;
    const O_DIRECTORY: usize = 0x10000;

    fn resolve_at(dirfd: isize, path: &str) -> Option<String> {
        let base = if dirfd == AT_FDCWD || path.starts_with('/') {
            with_current_process(|proc| proc.cwd.clone())?
        } else {
            let fd = usize::try_from(dirfd).ok()?;
            with_current_process(|proc| match proc.get_fd(fd) {
                Some(FdKind::Dir { path }) => Some(path.clone()),
                _ => None,
            })??
        };
        Some(normalize(&base, path))
    }

    fn copy_to_user(addr: usize, data: &[u8]) -> bool {
        ostd::mm::copy_to_user(addr, data)
    }

    fn copy_from_user(addr: usize, data: &mut [u8]) -> bool {
        ostd::mm::copy_from_user(addr, data)
    }

    pub fn openat_impl(args: &SyscallArgs) -> SyscallResult {
        let Some(path) = read_user_cstring(args.args[1] as usize) else {
            return EFAULT;
        };
        let flags = args.args[2] as usize;
        let Some(canonical) = resolve_at(args.args[0] as isize, &path) else {
            return ENOENT;
        };
        let access = flags & O_ACCMODE;
        let readable = access != O_WRONLY;
        let writable = access != 0;
        let result = with_vfs(|vfs| {
            if flags & O_DIRECTORY != 0 {
                if vfs.is_dir(&canonical) {
                    return Ok(FdKind::Dir { path: canonical.clone() });
                }
                if vfs.exists(&canonical) {
                    return Err(ENOTDIR);
                }
                return Err(ENOENT);
            }
            if vfs.is_dir(&canonical) {
                return Ok(FdKind::Dir { path: canonical.clone() });
            }
            if vfs.exists(&canonical) {
                return Ok(FdKind::File {
                    path: canonical.clone(),
                    offset: 0,
                    readable,
                    writable,
                });
            }
            if flags & O_CREATE != 0 {
                if vfs.create_file(&canonical) {
                    return Ok(FdKind::File {
                        path: canonical.clone(),
                        offset: 0,
                        readable,
                        writable,
                    });
                }
                return Err(ENOENT);
            }
            Err(ENOENT)
        });
        let Some(result) = result else {
            return ENOENT;
        };
        match result {
            Ok(kind) => {
                let Some(fd) = with_current_process(|proc| proc.alloc_fd(kind)) else {
                    return EBADF;
                };
                fd as isize
            }
            Err(err) => err,
        }
    }

    pub fn close_impl(args: &SyscallArgs) -> SyscallResult {
        let fd = args.args[0];
        let Some(ok) = with_current_process(|proc| proc.close_fd(fd)) else {
            return EBADF;
        };
        if ok { 0 } else { EBADF }
    }

    pub fn dup_impl(args: &SyscallArgs) -> SyscallResult {
        let old = args.args[0];
        let kind = with_current_process(|proc| proc.get_fd(old).cloned());
        let Some(Some(kind)) = kind else {
            return EBADF;
        };
        with_current_process(|proc| proc.alloc_fd(kind) as isize).unwrap_or(EBADF)
    }

    pub fn dup3_impl(args: &SyscallArgs) -> SyscallResult {
        let old = args.args[0];
        let new = args.args[1];
        let kind = with_current_process(|proc| proc.get_fd(old).cloned());
        let Some(Some(kind)) = kind else {
            return EBADF;
        };
        if let Some(ok) = with_current_process(|proc| {
            proc.fds.get(new).is_some_and(|slot| slot.is_some())
                && !proc.set_fd(new, kind.clone())
        }) {
            if ok {
                return EBADF;
            }
        }
        let Some(ok) = with_current_process(|proc| proc.set_fd(new, kind)) else {
            return EBADF;
        };
        if ok { new as isize } else { EBADF }
    }

    pub fn pipe2_impl(args: &SyscallArgs) -> SyscallResult {
        let addr = args.args[0];
        let Some(id) = with_vfs(|vfs| vfs.create_pipe()) else {
            return ENOMEM;
        };
        let pair = with_current_process(|proc| {
            let read_fd = proc.alloc_fd(FdKind::PipeRead(id));
            let write_fd = proc.alloc_fd(FdKind::PipeWrite(id));
            (read_fd, write_fd)
        });
        let Some((read_fd, write_fd)) = pair else {
            return ENOMEM;
        };
        let mut bytes = [0u8; 8];
        bytes[..4].copy_from_slice(&(read_fd as u32).to_le_bytes());
        bytes[4..].copy_from_slice(&(write_fd as u32).to_le_bytes());
        if !copy_to_user(addr, &bytes) {
            return EFAULT;
        }
        0
    }

    pub fn read_impl(args: &SyscallArgs) -> SyscallResult {
        let fd = args.args[0];
        let addr = args.args[1];
        let len = args.args[2];
        let kind = with_current_process(|proc| proc.get_fd(fd).cloned());
        let Some(Some(kind)) = kind else {
            return EBADF;
        };
        match kind {
            FdKind::Stdin => 0,
            FdKind::Stdout | FdKind::Stderr | FdKind::Dir { .. } | FdKind::PipeWrite(_) => EBADF,
            FdKind::PipeRead(id) => {
                let mut buf = vec![0u8; core::cmp::min(len, 4096)];
                let data = with_vfs(|vfs| vfs.pipe_read(id, &mut buf));
                let Some(Some(count)) = data else {
                    return EBADF;
                };
                if count == 0 {
                    return 0;
                }
                if !copy_to_user(addr, &buf[..count]) {
                    return EFAULT;
                }
                count as isize
            }
            FdKind::File {
                path,
                mut offset,
                readable,
                ..
            } => {
                if !readable {
                    return EBADF;
                }
                let mut total = 0usize;
                let mut chunk = [0u8; 1024];
                while total < len {
                    let want = core::cmp::min(len - total, chunk.len());
                    let read = with_vfs(|vfs| vfs.read_at(&path, offset + total, &mut chunk[..want]));
                    let Some(Some(count)) = read else {
                        return ENOENT;
                    };
                    if count == 0 {
                        break;
                    }
                    let Some(va) = addr.checked_add(total) else {
                        return EFAULT;
                    };
                    if !copy_to_user(va, &chunk[..count]) {
                        return EFAULT;
                    }
                    total += count;
                    if count < want {
                        break;
                    }
                }
                offset += total;
                with_current_process(|proc| {
                    if let Some(FdKind::File { offset: current, .. }) = proc.get_fd_mut(fd) {
                        *current = offset;
                    }
                });
                total as isize
            }
        }
    }

    pub fn write_impl(args: &SyscallArgs) -> SyscallResult {
        let fd = args.args[0];
        let addr = args.args[1];
        let len = args.args[2];
        let kind = with_current_process(|proc| proc.get_fd(fd).cloned());
        let Some(Some(kind)) = kind else {
            return EBADF;
        };
        match kind {
            FdKind::Stdout | FdKind::Stderr => {
                let mut total = 0usize;
                let mut chunk = [0u8; 256];
                while total < len {
                    let want = core::cmp::min(len - total, chunk.len());
                    let Some(va) = addr.checked_add(total) else {
                        return EFAULT;
                    };
                    if !copy_from_user(va, &mut chunk[..want]) {
                        return EFAULT;
                    }
                    ostd::hal::console_write_bytes(&chunk[..want]);
                    total += want;
                }
                total as isize
            }
            FdKind::File {
                path,
                mut offset,
                writable,
                ..
            } => {
                if !writable {
                    return EBADF;
                }
                let mut total = 0usize;
                let mut chunk = [0u8; 512];
                while total < len {
                    let want = core::cmp::min(len - total, chunk.len());
                    let Some(va) = addr.checked_add(total) else {
                        return EFAULT;
                    };
                    if !copy_from_user(va, &mut chunk[..want]) {
                        return EFAULT;
                    }
                    let write = with_vfs(|vfs| vfs.write_at(&path, offset + total, &chunk[..want]));
                    let Some(Some(count)) = write else {
                        return ENOENT;
                    };
                    total += count;
                }
                offset += total;
                with_current_process(|proc| {
                    if let Some(FdKind::File { offset: current, .. }) = proc.get_fd_mut(fd) {
                        *current = offset;
                    }
                });
                total as isize
            }
            FdKind::PipeWrite(id) => {
                let mut total = 0usize;
                let mut chunk = [0u8; 256];
                while total < len {
                    let want = core::cmp::min(len - total, chunk.len());
                    let Some(va) = addr.checked_add(total) else {
                        return EFAULT;
                    };
                    if !copy_from_user(va, &mut chunk[..want]) {
                        return EFAULT;
                    }
                    let Some(Some(count)) = with_vfs(|vfs| vfs.pipe_write(id, &chunk[..want])) else {
                        return EBADF;
                    };
                    total += count;
                }
                total as isize
            }
            FdKind::Stdin | FdKind::Dir { .. } | FdKind::PipeRead(_) => EBADF,
        }
    }

    fn write_u64(buf: &mut [u8], offset: usize, value: u64) {
        if let Some(slot) = buf.get_mut(offset..offset + 8) {
            slot.copy_from_slice(&value.to_le_bytes());
        }
    }

    fn write_u32(buf: &mut [u8], offset: usize, value: u32) {
        if let Some(slot) = buf.get_mut(offset..offset + 4) {
            slot.copy_from_slice(&value.to_le_bytes());
        }
    }

    pub fn fstat_impl(args: &SyscallArgs) -> SyscallResult {
        let fd = args.args[0];
        let addr = args.args[1];
        let kind = with_current_process(|proc| proc.get_fd(fd).cloned());
        let Some(Some(kind)) = kind else {
            return EBADF;
        };
        let (mode, nlink, size, inode) = match kind {
            FdKind::Stdin | FdKind::Stdout | FdKind::Stderr => (0o020666u32, 1u32, 0u64, 0u64),
            FdKind::PipeRead(_) | FdKind::PipeWrite(_) => (0o010600u32, 1u32, 0u64, 0u64),
            FdKind::Dir { path } | FdKind::File { path, .. } => {
                let meta = with_vfs(|vfs| vfs.metadata(&path)).flatten();
                let Some(meta) = meta else {
                    return ENOENT;
                };
                (meta.mode, meta.nlink, meta.size, meta.inode)
            }
        };
        let mut buf = [0u8; 128];
        write_u64(&mut buf, 0, 1);
        write_u64(&mut buf, 8, inode);
        write_u32(&mut buf, 16, mode);
        write_u32(&mut buf, 20, nlink);
        write_u64(&mut buf, 48, size);
        write_u32(&mut buf, 56, 4096);
        write_u64(&mut buf, 64, (size + 511) / 512);
        if !copy_to_user(addr, &buf) {
            return EFAULT;
        }
        0
    }

    pub fn getcwd_impl(args: &SyscallArgs) -> SyscallResult {
        let buf = args.args[0];
        let size = args.args[1];
        let Some(cwd) = with_current_process(|proc| proc.cwd.clone()) else {
            return EINVAL;
        };
        let bytes = cwd.as_bytes();
        if size <= bytes.len() {
            return ERANGE;
        }
        if !copy_to_user(buf, bytes) || !copy_to_user(buf + bytes.len(), &[0]) {
            return EFAULT;
        }
        buf as isize
    }

    pub fn chdir_impl(args: &SyscallArgs) -> SyscallResult {
        let Some(path) = read_user_cstring(args.args[0] as usize) else {
            return EFAULT;
        };
        let Some(canonical) = resolve_at(AT_FDCWD, &path) else {
            return ENOENT;
        };
        let is_dir = with_vfs(|vfs| vfs.is_dir(&canonical)).unwrap_or(false);
        if !is_dir {
            return ENOENT;
        }
        with_current_process(|proc| proc.cwd = canonical);
        0
    }

    pub fn mkdirat_impl(args: &SyscallArgs) -> SyscallResult {
        let Some(path) = read_user_cstring(args.args[1] as usize) else {
            return EFAULT;
        };
        let Some(canonical) = resolve_at(args.args[0] as isize, &path) else {
            return ENOENT;
        };
        let result = with_vfs(|vfs| {
            if vfs.exists(&canonical) {
                return if vfs.is_dir(&canonical) { 0 } else { EEXIST };
            }
            if vfs.mkdir(&canonical) { 0 } else { ENOENT }
        });
        result.unwrap_or(EINVAL)
    }

    pub fn unlinkat_impl(args: &SyscallArgs) -> SyscallResult {
        let Some(path) = read_user_cstring(args.args[1] as usize) else {
            return EFAULT;
        };
        let Some(canonical) = resolve_at(args.args[0] as isize, &path) else {
            return ENOENT;
        };
        let result = with_vfs(|vfs| vfs.unlink(&canonical));
        if result == Some(true) { 0 } else { ENOENT }
    }

    pub fn getdents64_impl(args: &SyscallArgs) -> SyscallResult {
        let fd = args.args[0];
        let addr = args.args[1];
        let len = args.args[2];
        let kind = with_current_process(|proc| proc.get_fd(fd).cloned());
        let Some(Some(FdKind::Dir { path })) = kind else {
            return EBADF;
        };
        let entries = with_vfs(|vfs| vfs.list_dir(&path));
        let Some(Some(entries)) = entries else {
            return ENOENT;
        };
        let mut output = Vec::new();
        let mut all = Vec::new();
        all.push((".".to_string(), true));
        all.push(("..".to_string(), true));
        all.extend(entries);
        for (index, (name, is_dir)) in all.into_iter().enumerate() {
            let name_bytes = name.as_bytes();
            let record_len = (19 + name_bytes.len() + 1 + 7) & !7;
            if output.len() + record_len > len {
                break;
            }
            let start = output.len();
            output.resize(start + record_len, 0);
            output[start..start + 8].copy_from_slice(&((index + 1) as u64).to_le_bytes());
            output[start + 8..start + 16].copy_from_slice(&0i64.to_le_bytes());
            output[start + 16..start + 18]
                .copy_from_slice(&(record_len as u16).to_le_bytes());
            output[start + 18] = if is_dir { 4 } else { 8 };
            output[start + 19..start + 19 + name_bytes.len()].copy_from_slice(name_bytes);
        }
        if !copy_to_user(addr, &output) {
            return EFAULT;
        }
        output.len() as isize
    }

    pub fn mount_impl(args: &SyscallArgs) -> SyscallResult {
        let Some(_special) = read_user_cstring(args.args[0] as usize) else {
            return EFAULT;
        };
        let Some(dir) = read_user_cstring(args.args[1] as usize) else {
            return EFAULT;
        };
        let Some(fstype) = read_user_cstring(args.args[2] as usize) else {
            return EFAULT;
        };
        let _ = fstype;
        let Some(canonical) = resolve_at(AT_FDCWD, &dir) else {
            return ENOENT;
        };
        if with_vfs(|vfs| vfs.is_dir(&canonical)).unwrap_or(false) {
            0
        } else {
            ENOENT
        }
    }

    pub fn umount2_impl(args: &SyscallArgs) -> SyscallResult {
        let Some(target) = read_user_cstring(args.args[0] as usize) else {
            return EFAULT;
        };
        let Some(canonical) = resolve_at(AT_FDCWD, &target) else {
            return ENOENT;
        };
        if with_vfs(|vfs| vfs.is_dir(&canonical)).unwrap_or(false) {
            0
        } else {
            ENOENT
        }
    }
}

#[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
use basic_impl::*;
