// Minimal freestanding user-space init that discovers and runs on-disk tests.

typedef unsigned long usize;
typedef long isize;
typedef unsigned char u8;
typedef unsigned short u16;

#define SYS_read 63
#define SYS_write 64
#define SYS_openat 56
#define SYS_close 57
#define SYS_chdir 49
#define SYS_getdents64 61
#define SYS_exit 93
#define SYS_clone 220
#define SYS_execve 221
#define SYS_wait4 260

#define AT_FDCWD (-100)
#define O_RDONLY 0
#define O_DIRECTORY 0x10000

#define MAX_GROUPS 64
#define MAX_CASES 64
#define NAME_LEN 64
#define PATH_LEN 256
#define FILE_BUF 8192
#define DIR_BUF 4096

static char groups[MAX_GROUPS][NAME_LEN];
static int group_count;
static char cases[MAX_CASES][NAME_LEN];
static int case_count;

static char file_buf[FILE_BUF];
static char dir_buf[DIR_BUF];
static char sub_buf[DIR_BUF];
static char path_buf[PATH_LEN];
static char line_buf[PATH_LEN];

static inline long syscall6(long num, long a0, long a1, long a2, long a3,
                            long a4, long a5) {
#if defined(__riscv)
  register long r_a0 __asm__("a0") = a0;
  register long r_a1 __asm__("a1") = a1;
  register long r_a2 __asm__("a2") = a2;
  register long r_a3 __asm__("a3") = a3;
  register long r_a4 __asm__("a4") = a4;
  register long r_a5 __asm__("a5") = a5;
  register long r_a7 __asm__("a7") = num;
  __asm__ volatile("ecall"
                   : "+r"(r_a0)
                   : "r"(r_a1), "r"(r_a2), "r"(r_a3), "r"(r_a4), "r"(r_a5),
                     "r"(r_a7)
                   : "memory");
  return r_a0;
#elif defined(__loongarch__)
  register long r_a0 __asm__("$a0") = a0;
  register long r_a1 __asm__("$a1") = a1;
  register long r_a2 __asm__("$a2") = a2;
  register long r_a3 __asm__("$a3") = a3;
  register long r_a4 __asm__("$a4") = a4;
  register long r_a5 __asm__("$a5") = a5;
  register long r_a7 __asm__("$a7") = num;
  __asm__ volatile("syscall 0"
                   : "+r"(r_a0)
                   : "r"(r_a1), "r"(r_a2), "r"(r_a3), "r"(r_a4), "r"(r_a5),
                     "r"(r_a7)
                   : "$t0", "$t1", "$t2", "$t3", "$t4", "$t5", "$t6", "$t7",
                     "$t8", "memory");
  return r_a0;
#else
  (void)num;
  (void)a0;
  (void)a1;
  (void)a2;
  (void)a3;
  (void)a4;
  (void)a5;
  return -1;
#endif
}

static long sys_read(int fd, void *buf, usize len) {
  return syscall6(SYS_read, fd, (long)buf, (long)len, 0, 0, 0);
}

static long sys_write(int fd, const void *buf, usize len) {
  return syscall6(SYS_write, fd, (long)buf, (long)len, 0, 0, 0);
}

static long sys_openat(const char *path, long flags) {
  return syscall6(SYS_openat, AT_FDCWD, (long)path, flags, 0, 0, 0);
}

static long sys_close(int fd) { return syscall6(SYS_close, fd, 0, 0, 0, 0, 0); }

static long sys_chdir(const char *path) {
  return syscall6(SYS_chdir, (long)path, 0, 0, 0, 0, 0);
}

static long sys_getdents64(int fd, void *buf, long len) {
  return syscall6(SYS_getdents64, fd, (long)buf, len, 0, 0, 0);
}

static long sys_clone(void) { return syscall6(SYS_clone, 0, 0, 0, 0, 0, 0); }

static long sys_execve(const char *path, char *const argv[]) {
  return syscall6(SYS_execve, (long)path, (long)argv, 0, 0, 0, 0);
}

static long sys_wait4(long pid) {
  return syscall6(SYS_wait4, pid, 0, 0, 0, 0, 0);
}

static void __attribute__((noreturn)) sys_exit(int code) {
  syscall6(SYS_exit, code, 0, 0, 0, 0, 0);
  for (;;) {
  }
}

void *memset(void *dst, int value, usize len) {
  volatile u8 *p = (volatile u8 *)dst;
  for (usize i = 0; i < len; i++) {
    p[i] = (u8)value;
  }
  return dst;
}

void *memcpy(void *dst, const void *src, usize len) {
  volatile u8 *d = (volatile u8 *)dst;
  const volatile u8 *s = (const volatile u8 *)src;
  for (usize i = 0; i < len; i++) {
    d[i] = s[i];
  }
  return dst;
}

static usize slen(const char *s) {
  usize n = 0;
  while (s[n]) {
    n++;
  }
  return n;
}

static int memcmp(const void *a, const void *b, usize len);

static int starts_with(const char *s, const char *prefix) {
  while (*prefix) {
    if (*s++ != *prefix++) {
      return 0;
    }
  }
  return 1;
}

static int ends_with(const char *s, const char *suffix) {
  usize sl = slen(s);
  usize xl = slen(suffix);
  if (xl > sl) {
    return 0;
  }
  return slen(s + sl - xl) == xl && memcmp(s + sl - xl, suffix, xl) == 0;
}

static int memcmp(const void *a, const void *b, usize len) {
  const u8 *x = (const u8 *)a;
  const u8 *y = (const u8 *)b;
  for (usize i = 0; i < len; i++) {
    if (x[i] != y[i]) {
      return (int)x[i] - (int)y[i];
    }
  }
  return 0;
}

static void copy_str(char *dst, usize cap, const char *src) {
  usize i = 0;
  while (src[i] && i + 1 < cap) {
    dst[i] = src[i];
    i++;
  }
  dst[i] = 0;
}

static void append_str(char **cursor, const char *src) {
  while (*src) {
    *(*cursor)++ = *src++;
  }
}

static void append_char(char **cursor, char c) { *(*cursor)++ = c; }

static void flush_line(char *start, char *end) {
  *end = 0;
  sys_write(1, start, (usize)(end - start));
}

static void puts(const char *s) { sys_write(1, s, slen(s)); }

static void puts_line(const char *a, const char *b, const char *c) {
  char *p = line_buf;
  append_str(&p, a);
  append_str(&p, b);
  append_str(&p, c);
  append_char(&p, '\n');
  flush_line(line_buf, p);
}

static const char *join_path(const char *group, const char *name) {
  char *p = path_buf;
  append_str(&p, "/");
  append_str(&p, group);
  if (name) {
    append_str(&p, "/");
    append_str(&p, name);
  }
  *p = 0;
  return path_buf;
}

static long read_file(const char *path, char *buf, long cap) {
  long fd = sys_openat(path, O_RDONLY);
  if (fd < 0) {
    return -1;
  }
  long total = 0;
  while (total < cap - 1) {
    long n = sys_read(fd, buf + total, (usize)(cap - 1 - total));
    if (n <= 0) {
      break;
    }
    total += n;
  }
  sys_close(fd);
  buf[total] = 0;
  return total;
}

static const char *find_str(const char *haystack, const char *needle) {
  usize nlen = slen(needle);
  for (usize i = 0; haystack[i]; i++) {
    usize j = 0;
    while (j < nlen && haystack[i + j] == needle[j]) {
      j++;
    }
    if (j == nlen) {
      return haystack + i;
    }
  }
  return 0;
}

static int file_exists(const char *path) {
  long fd = sys_openat(path, O_RDONLY);
  if (fd < 0) {
    return 0;
  }
  sys_close(fd);
  return 1;
}

static int is_dir_path(const char *path) {
  long fd = sys_openat(path, O_RDONLY | O_DIRECTORY);
  if (fd < 0) {
    return 0;
  }
  sys_close(fd);
  return 1;
}

static int is_elf(const char *path) {
  u8 magic[4] = {0, 0, 0, 0};
  long fd = sys_openat(path, O_RDONLY);
  if (fd < 0) {
    return 0;
  }
  long n = sys_read(fd, magic, 4);
  sys_close(fd);
  return n == 4 && magic[0] == 0x7f && magic[1] == 'E' && magic[2] == 'L' &&
         magic[3] == 'F';
}

static int parse_run_all(const char *group) {
  const char *path = join_path(group, "run-all.sh");
  if (read_file(path, file_buf, FILE_BUF) <= 0) {
    return 0;
  }
  const char *marker = "tests=\"";
  const char *p = find_str(file_buf, marker);
  if (!p) {
    return 0;
  }
  p += slen(marker);
  case_count = 0;
  while (*p && *p != '"' && case_count < MAX_CASES) {
    while (*p == ' ' || *p == '\t' || *p == '\n' || *p == '\r') {
      p++;
    }
    if (!*p || *p == '"') {
      break;
    }
    int i = 0;
    while (*p && *p != ' ' && *p != '\t' && *p != '\n' && *p != '\r' &&
           *p != '"' && i + 1 < NAME_LEN) {
      cases[case_count][i++] = *p++;
    }
    cases[case_count][i] = 0;
    if (i > 0) {
      case_count++;
    }
  }
  return case_count;
}

static void scan_group_dir(const char *group) {
  const char *dir = join_path(group, 0);
  long fd = sys_openat(dir, O_RDONLY | O_DIRECTORY);
  if (fd < 0) {
    case_count = 0;
    return;
  }
  case_count = 0;
  long n;
  while ((n = sys_getdents64(fd, dir_buf, DIR_BUF)) > 0) {
    long pos = 0;
    while (pos < n && case_count < MAX_CASES) {
      unsigned short reclen =
          (u8)dir_buf[pos + 16] | ((u16)(u8)dir_buf[pos + 17] << 8);
      if (reclen == 0) {
        break;
      }
      u8 dtype = (u8)dir_buf[pos + 18];
      const char *name = dir_buf + pos + 19;
      if (dtype != 4 && !starts_with(name, "test_") &&
          !ends_with(name, ".sh") && !ends_with(name, ".txt")) {
        copy_str(cases[case_count], NAME_LEN, name);
        const char *path = join_path(group, name);
        if (is_elf(path)) {
          case_count++;
        }
      }
      pos += reclen;
    }
  }
  sys_close(fd);
}

static void run_case(const char *group, const char *name) {
  const char *path = join_path(group, name);
  char saved_path[PATH_LEN];
  copy_str(saved_path, PATH_LEN, path);
  puts_line("Testing ", name, " :");
  long pid = sys_clone();
  if (pid == 0) {
    char *argv[2];
    argv[0] = saved_path;
    argv[1] = 0;
    sys_execve(saved_path, argv);
    sys_exit(1);
  }
  if (pid > 0) {
    sys_wait4(pid);
  }
}

static void parent_dir(const char *path, char *out, usize cap) {
  int last = -1;
  for (int i = 0; path[i]; i++) {
    if (path[i] == '/') {
      last = i;
    }
  }
  if (last <= 0) {
    copy_str(out, cap, "/");
    return;
  }
  usize n = (usize)last;
  if (n >= cap) {
    n = cap - 1;
  }
  memcpy(out, path, n);
  out[n] = 0;
}

static void group_label(const char *group, char *out, usize cap) {
  int slash = -1;
  for (int i = 0; group[i]; i++) {
    if (group[i] == '/') {
      slash = i;
    }
  }
  if (slash < 0) {
    copy_str(out, cap, group);
    return;
  }
  char *p = out;
  append_str(&p, group + slash + 1);
  append_char(&p, '-');
  for (int i = 0; i < slash && p - out < (int)cap - 1; i++) {
    *p++ = group[i];
  }
  *p = 0;
}

static void run_group(const char *group) {
  const char *dir = join_path(group, 0);
  char group_dir[PATH_LEN];
  copy_str(group_dir, PATH_LEN, dir);
  char script_path[PATH_LEN];
  copy_str(script_path, PATH_LEN, "/");
  copy_str(script_path + 1, PATH_LEN - 1, group);
  usize script_len = slen(script_path);
  copy_str(script_path + script_len, PATH_LEN - script_len, "_testcode.sh");
  char script_parent[PATH_LEN];
  parent_dir(script_path, script_parent, PATH_LEN);
  char busybox_path[PATH_LEN];
  if (script_parent[0] == '/' && script_parent[1] == 0) {
    copy_str(busybox_path, PATH_LEN, "/busybox");
  } else {
    char *p = busybox_path;
    append_str(&p, script_parent);
    append_str(&p, "/busybox");
    *p = 0;
  }
  if (!file_exists(busybox_path)) {
    copy_str(busybox_path, PATH_LEN, "/busybox");
  }

  if (!is_dir_path(group_dir) && file_exists(script_path) &&
      file_exists(busybox_path)) {
    long pid = sys_clone();
    if (pid == 0) {
      sys_chdir(script_parent);
      char *argv[4];
      argv[0] = busybox_path;
      argv[1] = "sh";
      argv[2] = script_path;
      argv[3] = 0;
      if (sys_execve(busybox_path, argv) < 0) {
        puts("init: exec busybox failed\n");
      }
      sys_exit(1);
    }
    if (pid > 0) {
      sys_wait4(pid);
    }
    return;
  }

  char label[NAME_LEN * 2];
  group_label(group, label, sizeof(label));
  puts_line("#### OS COMP TEST GROUP START ", label, " ####");
  if (parse_run_all(group) == 0) {
    scan_group_dir(group);
  }
  sys_chdir(group_dir);
  for (int i = 0; i < case_count; i++) {
    run_case(group, cases[i]);
  }
  sys_chdir("/");
  puts_line("#### OS COMP TEST GROUP END ", label, " ####");
}

static void add_group(const char *prefix, const char *name) {
  const char *suffix = "_testcode.sh";
  if (group_count >= MAX_GROUPS || !ends_with(name, suffix)) {
    return;
  }
  usize nlen = slen(name) - slen(suffix);
  if (nlen == 0) {
    return;
  }
  char *p = groups[group_count];
  if (prefix && prefix[0]) {
    append_str(&p, prefix);
    append_char(&p, '/');
  }
  for (usize i = 0; i < nlen && (p - groups[group_count]) < (int)NAME_LEN - 1;
       i++) {
    *p++ = name[i];
  }
  *p = 0;
  group_count++;
}

static void scan_group_names(const char *dir_path, const char *prefix,
                             char *buf) {
  long fd = sys_openat(dir_path, O_RDONLY | O_DIRECTORY);
  if (fd < 0) {
    return;
  }
  long n;
  while ((n = sys_getdents64(fd, buf, DIR_BUF)) > 0) {
    long pos = 0;
    while (pos < n && group_count < MAX_GROUPS) {
      unsigned short reclen = (u8)buf[pos + 16] | ((u16)(u8)buf[pos + 17] << 8);
      if (reclen == 0) {
        break;
      }
      u8 dtype = (u8)buf[pos + 18];
      const char *name = buf + pos + 19;
      if (dtype != 4) {
        add_group(prefix, name);
      }
      pos += reclen;
    }
  }
  sys_close(fd);
}

static int group_priority(const char *group) {
  const char *base = group;
  for (const char *p = group; *p; p++) {
    if (*p == '/') {
      base = p + 1;
    }
  }
  static const char *const order[] = {
      "basic",   "busybox", "lua",      "libcbench", "cyclictest", "iperf",
      "netperf", "lmbench", "libctest", "iozone",    "unixbench",  "ltp",
  };
  for (usize i = 0; i < sizeof(order) / sizeof(order[0]); i++) {
    const char *token = order[i];
    usize n = 0;
    while (token[n] && base[n] == token[n]) {
      n++;
    }
    if (token[n] == 0 && (base[n] == 0 || base[n] == '-' || base[n] == '_')) {
      return (int)i;
    }
  }
  return (int)(sizeof(order) / sizeof(order[0]));
}

static void sort_groups(void) {
  for (int i = 1; i < group_count; i++) {
    char key[NAME_LEN];
    copy_str(key, NAME_LEN, groups[i]);
    int key_priority = group_priority(key);
    int j = i - 1;
    while (j >= 0 && group_priority(groups[j]) > key_priority) {
      copy_str(groups[j + 1], NAME_LEN, groups[j]);
      j--;
    }
    copy_str(groups[j + 1], NAME_LEN, key);
  }
}

static void discover_groups(void) {
  group_count = 0;
  scan_group_names("/", 0, dir_buf);

  if (group_count == 0) {
    long fd = sys_openat("/", O_RDONLY | O_DIRECTORY);
    if (fd >= 0) {
      long n;
      while ((n = sys_getdents64(fd, dir_buf, DIR_BUF)) > 0) {
        long pos = 0;
        while (pos < n && group_count < MAX_GROUPS) {
          unsigned short reclen =
              (u8)dir_buf[pos + 16] | ((u16)(u8)dir_buf[pos + 17] << 8);
          if (reclen == 0) {
            break;
          }
          u8 dtype = (u8)dir_buf[pos + 18];
          const char *name = dir_buf + pos + 19;
          if (dtype == 4 && name[0] != '.') {
            char sub_path[PATH_LEN];
            copy_str(sub_path, PATH_LEN, "/");
            copy_str(sub_path + 1, PATH_LEN - 1, name);
            scan_group_names(sub_path, name, sub_buf);
          }
          pos += reclen;
        }
      }
      sys_close(fd);
    }
  }
  if (group_count == 0) {
    copy_str(groups[0], NAME_LEN, "basic");
    group_count = 1;
  }
  sort_groups();
}

int init_main(void) {
  discover_groups();
  for (int i = 0; i < group_count; i++) {
    run_group(groups[i]);
  }
  return 0;
}
