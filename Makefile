TARGET_riscv64 := riscv64gc-unknown-none-elf
TARGET_loongarch64 := loongarch64-unknown-none

CARGO ?= cargo
GDB ?= gdb-multiarch
GDB_PORT ?= 1234
DEBUG_EXTRA ?=
FRAME_POOL_MB ?= 256
HEAP_MB ?= 48
FRAME_CACHE_PAGES ?= 256
DMA_POOL_KB ?= 64
export SPARKLE_FRAME_POOL_MB := $(FRAME_POOL_MB)
export SPARKLE_HEAP_MB := $(HEAP_MB)
export SPARKLE_FRAME_CACHE_PAGES := $(FRAME_CACHE_PAGES)
export SPARKLE_DMA_POOL_KB := $(DMA_POOL_KB)
QEMU_riscv64 ?= qemu-system-riscv64
QEMU_loongarch64 ?= qemu-system-loongarch64
USER_CC ?= riscv64-linux-gnu-gcc
comma := ,
USER_CC_la ?= $(shell command -v loongarch64-linux-gnu-gcc 2>/dev/null || command -v loongarch64-linux-musl-gcc 2>/dev/null)
USER_LD_la ?= $(if $(findstring musl,$(USER_CC_la)),-fuse-ld=lld -Wl$(comma)--image-base=0,)
USER_ELF := target/user-hello
USER_ROOT := target/user-root
USER_IMG := target/user-smoke-rv.img
USER_ELF_la := target/user-hello-la
USER_ROOT_la := target/user-la-root
USER_IMG_la := target/user-smoke-la.img
TESTSUITE_REPO ?= $(abspath $(CURDIR)/../testsuits-pre2025)
BASIC_USER_DIR := $(TESTSUITE_REPO)/basic/user
BASIC_DIR := $(BASIC_USER_DIR)/build/riscv64
RELEASE_DIR ?= $(abspath $(CURDIR)/../release-pre-20250615)
BASIC_ROOT := target/basic-root
BASIC_IMG := target/basic-smoke-rv.img

ARCH ?= riscv64
OFFICIAL_ARCH ?= $(ARCH)
ifeq ($(OFFICIAL_ARCH),riscv64)
OFFICIAL_KERNEL := kernel-rv
OFFICIAL_QEMU := $(QEMU_riscv64)
OFFICIAL_BASIC_DIR := $(BASIC_USER_DIR)/build/riscv64
OFFICIAL_ROOT := target/official-rv-root
OFFICIAL_IMG := target/official-rv.img
OFFICIAL_RELEASE_IMG ?= $(RELEASE_DIR)/sdcard-rv.img
OFFICIAL_MACHINE := -machine virt
OFFICIAL_BIOS := -bios default
OFFICIAL_BLK := -device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0
OFFICIAL_NET := -device virtio-net-device,netdev=net0 -netdev user,id=net0
OFFICIAL_X1 :=
ifneq ($(wildcard disk.img),)
OFFICIAL_X1 := -drive file=disk.img,if=none,format=raw,id=x1 -device virtio-blk-device,drive=x1,bus=virtio-mmio-bus.1
endif
else ifeq ($(OFFICIAL_ARCH),loongarch64)
OFFICIAL_KERNEL := kernel-la
OFFICIAL_QEMU := $(QEMU_loongarch64)
OFFICIAL_BASIC_DIR := $(BASIC_USER_DIR)/build/loongarch64
OFFICIAL_ROOT := target/official-la-root
OFFICIAL_IMG := target/official-la.img
OFFICIAL_RELEASE_IMG ?= $(RELEASE_DIR)/sdcard-la.img
OFFICIAL_MACHINE :=
OFFICIAL_BIOS :=
ifeq ($(shell $(QEMU_loongarch64) -device help 2>/dev/null | grep -c '"virtio-mmio'),0)
OFFICIAL_BLK := -device virtio-blk-pci,drive=x0
else
OFFICIAL_BLK := -device virtio-blk-pci,drive=x0,bus=virtio-mmio-bus.0
endif
OFFICIAL_NET := -device virtio-net-pci,netdev=net0 -netdev user,id=net0,hostfwd=tcp::5555-:5555,hostfwd=udp::5555-:5555
OFFICIAL_X1 :=
ifneq ($(wildcard disk-la.img),)
ifeq ($(shell $(QEMU_loongarch64) -device help 2>/dev/null | grep -c '"virtio-mmio'),0)
OFFICIAL_X1 := -drive file=disk-la.img,if=none,format=raw,id=x1 -device virtio-blk-pci,drive=x1
else
OFFICIAL_X1 := -drive file=disk-la.img,if=none,format=raw,id=x1 -device virtio-blk-pci,drive=x1,bus=virtio-mmio-bus.1
endif
endif
else
$(error OFFICIAL_ARCH must be riscv64 or loongarch64)
endif

OFFICIAL_SUITE ?= glibc
GROUP ?=
OFFICIAL_GROUP ?= $(GROUP)
OFFICIAL_BASIC_GROUPS ?= $(if $(OFFICIAL_GROUP),$(OFFICIAL_GROUP),basic busybox lua)
OFFICIAL_IMG_SOURCE ?= $(if $(wildcard $(OFFICIAL_RELEASE_IMG) $(OFFICIAL_RELEASE_IMG).xz),release,rootfs)
OFFICIAL_MEM ?= 1G
OFFICIAL_SMP ?= 1
OFFICIAL_ICOUNT ?= shift=1,align=off,sleep=off
OFFICIAL_TIMEOUT ?= 0
# 0 disables the external timeout so a failed test must shut down naturally.
OFFICIAL_TIMEOUT_CMD := $(if $(filter 0,$(OFFICIAL_TIMEOUT)),,timeout --foreground $(OFFICIAL_TIMEOUT))
OFFICIAL_IMG_SIZE ?= 128M
OFFICIAL_LOG := target/official-$(OFFICIAL_ARCH).log
ifeq ($(OFFICIAL_ARCH),riscv64)
OFFICIAL_ROOT_SRC ?= $(if $(wildcard $(TESTSUITE_REPO)/sdcard/riscv/*),$(TESTSUITE_REPO)/sdcard/riscv,testsuite/root)
else
OFFICIAL_ROOT_SRC ?= $(if $(wildcard $(TESTSUITE_REPO)/sdcard/loongarch/*),$(TESTSUITE_REPO)/sdcard/loongarch,testsuite/root-$(OFFICIAL_ARCH))
endif
OFFICIAL_TEST_RUNNER ?= $(BASIC_USER_DIR)/src/oscomp/test_runner.py

# Full official suite: every group present in the on-disk root image.
ifeq ($(OFFICIAL_ARCH),loongarch64)
OFFICIAL_FULL_SRC ?= $(if $(wildcard $(TESTSUITE_REPO)/sdcard/loongarch/*),$(TESTSUITE_REPO)/sdcard/loongarch,testsuite/root-loongarch64)
else
OFFICIAL_FULL_SRC ?= $(if $(wildcard $(TESTSUITE_REPO)/sdcard/riscv/*),$(TESTSUITE_REPO)/sdcard/riscv,testsuite/root)
endif
OFFICIAL_FULL_ROOT := target/official-full-$(OFFICIAL_ARCH)-root
OFFICIAL_FULL_IMG := target/official-full-$(OFFICIAL_ARCH).img
OFFICIAL_FULL_LOG := target/official-full-$(OFFICIAL_ARCH).log
OFFICIAL_FULL_TIMEOUT ?= 0
# 0 disables the external timeout so the guest must shut down naturally.
OFFICIAL_FULL_TIMEOUT_CMD := $(if $(filter 0,$(OFFICIAL_FULL_TIMEOUT)),,timeout --foreground $(OFFICIAL_FULL_TIMEOUT))
# Comma/space-separated GROUP=SECONDS overrides for official-full-parallel; 0 disables a group timeout.
OFFICIAL_FULL_GROUP_TIMEOUTS ?=
OFFICIAL_FULL_EXCLUDE ?= ltp
JOBS ?= 4
OFFICIAL_FULL_PORT_BASE ?= 5600
ifeq ($(OFFICIAL_IMG_SOURCE),release)
else
ifeq ($(OFFICIAL_ARCH),loongarch64)
official-image: basic-la-build
else
official-image: basic-rv-build
endif
endif

BLOCK_TEST_IMG_rv := target/block-test-rv.img
BLOCK_TEST_IMG_la := target/block-test-la.img
BLOCK_SMOKE_IMG_rv := target/block-smoke-rv.img
BLOCK_SMOKE_IMG_la := target/block-smoke-la.img

VENDOR_DIR := $(CURDIR)/vendor
CARGO_VENDOR_ARGS := --config 'source.crates-io.replace-with="vendored-sources"' \
	--config 'source.vendored-sources.directory="$(VENDOR_DIR)"'

.PHONY: all build verus verus-sync kernel-rv kernel-la vendor-restore \
	run-riscv64 run-loongarch64 \
	debug-riscv64 debug-loongarch64 gdb-riscv64 gdb-loongarch64 \
	check-block check-block-rv check-block-la smoke-block smoke-block-rv smoke-block-la \
	user-smoke user-smoke-la basic-smoke official-test official-image official-full official-full-run official-full-parallel official-full-image basic-la-build basic-rv-build clean

all: kernel-rv kernel-la

build: all

# Experimental formal-verification suite; optional, not part of `all`/`build`.
verus:
	./verified/check.sh

verus-sync:
	./verified/sync_master.sh

# Judge clones strip hidden files; restore hidden vendor metadata from the non-hidden tar.
vendor-restore:
	@tar -xf vendor-hidden.tar -C vendor

kernel-rv: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_riscv64) -p sparkle-kernel
	cp target/$(TARGET_riscv64)/release/sparkle-kernel kernel-rv

kernel-la: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_loongarch64) -p sparkle-kernel
	cp target/$(TARGET_loongarch64)/release/sparkle-kernel kernel-la

run-riscv64: kernel-rv
	$(QEMU_riscv64) -machine virt -nographic -bios default -kernel kernel-rv

run-loongarch64: kernel-la
	$(QEMU_loongarch64) -machine virt -nographic -kernel kernel-la

debug-riscv64: kernel-rv
	$(QEMU_riscv64) -machine virt -nographic -bios default -kernel kernel-rv \
		-S -gdb tcp::$(GDB_PORT) $(DEBUG_EXTRA)

debug-loongarch64: kernel-la
	$(QEMU_loongarch64) -machine virt -nographic -kernel kernel-la \
		-S -gdb tcp::$(GDB_PORT) $(DEBUG_EXTRA)

gdb-riscv64:
	$(GDB) target/$(TARGET_riscv64)/release/sparkle-kernel \
		-ex 'target remote :$(GDB_PORT)'

gdb-loongarch64:
	$(GDB) target/$(TARGET_loongarch64)/release/sparkle-kernel \
		-ex 'target remote :$(GDB_PORT)'

# Correctness test tier (default development test): blank raw disk, read/write/error paths.
check-block: check-block-rv check-block-la

check-block-rv: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_riscv64) -p sparkle-tests --bin sparkle-test-kernel
	truncate -s 1M $(BLOCK_TEST_IMG_rv)
	@out=$$(timeout --foreground 30 $(QEMU_riscv64) -machine virt -bios default -nographic -m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off \
		-kernel target/$(TARGET_riscv64)/release/sparkle-test-kernel \
		-drive file=$(BLOCK_TEST_IMG_rv),if=none,format=raw,id=x0 \
		-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 </dev/null 2>&1); echo "$$out"; echo "$$out" | grep -q "page allocator: OK"; echo "$$out" | grep -q "block correctness: OK"

check-block-la: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_loongarch64) -p sparkle-tests --bin sparkle-test-kernel
	truncate -s 1M $(BLOCK_TEST_IMG_la)
	@out=$$(timeout --foreground 30 $(QEMU_loongarch64) -machine virt -nographic -m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off \
		-kernel target/$(TARGET_loongarch64)/release/sparkle-test-kernel \
		-drive file=$(BLOCK_TEST_IMG_la),if=none,format=raw,id=x0 \
		-device virtio-blk-pci,drive=x0 </dev/null 2>&1); echo "$$out"; echo "$$out" | grep -q "page allocator: OK"; echo "$$out" | grep -q "block correctness: OK"

# Smoke test tier (milestone check): EXT4 image, mount, list root, read a known file.
EXT4_ROOT := target/ext4-root

smoke-block: smoke-block-rv smoke-block-la

smoke-block-rv: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_riscv64) -p sparkle-tests --bin sparkle-test-kernel
	rm -rf $(EXT4_ROOT) && mkdir -p $(EXT4_ROOT)/basic
	printf 'sparkle-ext4-ok\n' > $(EXT4_ROOT)/basic/hello.txt
	truncate -s 16M $(BLOCK_SMOKE_IMG_rv)
	mkfs.ext4 -q -F -d $(EXT4_ROOT) $(BLOCK_SMOKE_IMG_rv)
	@out=$$(timeout --foreground 30 $(QEMU_riscv64) -machine virt -bios default -nographic -m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off \
		-kernel target/$(TARGET_riscv64)/release/sparkle-test-kernel \
		-drive file=$(BLOCK_SMOKE_IMG_rv),if=none,format=raw,id=x0 \
		-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 </dev/null 2>&1); echo "$$out"; echo "$$out" | grep -q "page allocator: OK"; echo "$$out" | grep -q "ext4 mount: OK"; echo "$$out" | grep -q "ext4 read: OK"

smoke-block-la: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_loongarch64) -p sparkle-tests --bin sparkle-test-kernel
	rm -rf $(EXT4_ROOT) && mkdir -p $(EXT4_ROOT)/basic
	printf 'sparkle-ext4-ok\n' > $(EXT4_ROOT)/basic/hello.txt
	truncate -s 16M $(BLOCK_SMOKE_IMG_la)
	mkfs.ext4 -q -F -d $(EXT4_ROOT) $(BLOCK_SMOKE_IMG_la)
	@out=$$(timeout --foreground 30 $(QEMU_loongarch64) -machine virt -nographic -m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off \
		-kernel target/$(TARGET_loongarch64)/release/sparkle-test-kernel \
		-drive file=$(BLOCK_SMOKE_IMG_la),if=none,format=raw,id=x0 \
		-device virtio-blk-pci,drive=x0 </dev/null 2>&1); echo "$$out"; echo "$$out" | grep -q "page allocator: OK"; echo "$$out" | grep -q "ext4 mount: OK"; echo "$$out" | grep -q "ext4 read: OK"

user-smoke: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_riscv64) -p sparkle-kernel
	rm -rf $(USER_ROOT)
	mkdir -p $(USER_ROOT)/basic
	$(USER_CC) -march=rv64gc -mabi=lp64d -nostdlib -static -no-pie -Wl,-Ttext=0x1000 -Wl,-e,_start -o $(USER_ELF) tests/user/hello.S
	cp $(USER_ELF) $(USER_ROOT)/basic/hello
	truncate -s 16M $(USER_IMG)
	mkfs.ext4 -q -F -d $(USER_ROOT) $(USER_IMG)
	@out=$$(timeout --foreground 30 $(QEMU_riscv64) -machine virt -bios default -nographic -m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off \
		-kernel target/$(TARGET_riscv64)/release/sparkle-kernel \
		-drive file=$(USER_IMG),if=none,format=raw,id=x0 \
		-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 </dev/null 2>&1); status=$$?; echo "$$out"; \
		test $$status -eq 0 && echo "$$out" | grep -q "user start" && echo "$$out" | grep -q "user write: OK"

user-smoke-la: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_loongarch64) -p sparkle-kernel
	rm -rf $(USER_ROOT_la)
	mkdir -p $(USER_ROOT_la)/basic
	$(USER_CC_la) -march=loongarch64 -mabi=lp64d -fno-pic -fno-pie -mno-relax -nostdlib -static -ffreestanding -fno-builtin -fno-stack-protector -O2 $(USER_LD_la) -Wl,-Ttext=0x1000 -Wl,-e,_start -o $(USER_ELF_la) tests/user/hello.S
	cp $(USER_ELF_la) $(USER_ROOT_la)/basic/hello
	truncate -s 16M $(USER_IMG_la)
	mkfs.ext4 -q -F -d $(USER_ROOT_la) $(USER_IMG_la)
	@out=$$(timeout --foreground 30 $(QEMU_loongarch64) -machine virt -nographic -m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off \
		-kernel target/$(TARGET_loongarch64)/release/sparkle-kernel \
		-drive file=$(USER_IMG_la),if=none,format=raw,id=x0 \
		-device virtio-blk-pci,drive=x0 </dev/null 2>&1); status=$$?; echo "$$out"; \
		test $$status -eq 0 && echo "$$out" | grep -q "user start" && echo "$$out" | grep -q "user write: OK"

basic-smoke: vendor-restore basic-rv-build
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_riscv64) -p sparkle-kernel
	rm -rf $(BASIC_ROOT)
	mkdir -p $(BASIC_ROOT)/basic
	cp -r $(BASIC_DIR)/. $(BASIC_ROOT)/basic/
	truncate -s 32M $(BASIC_IMG)
	mkfs.ext4 -q -F -d $(BASIC_ROOT) $(BASIC_IMG)
	@out=$$(timeout --foreground 60 $(QEMU_riscv64) -machine virt -bios default -nographic -m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off \
		-kernel target/$(TARGET_riscv64)/release/sparkle-kernel \
		-drive file=$(BASIC_IMG),if=none,format=raw,id=x0 \
		-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 </dev/null 2>&1); status=$$?; echo "$$out"; \
		test $$status -eq 0 && \
		echo "$$out" | grep -q "#### OS COMP TEST GROUP START basic ####" && \
		echo "$$out" | grep -q "#### OS COMP TEST GROUP END basic ####" && \
		echo "$$out" | grep -q "getpid success." && \
		test $$(echo "$$out" | grep -c '^Testing ') -eq 32

# Official test disk layout and exact QEMU command line from the contest instructions.
# Release mode extracts the selected suite from the matching pre-2025 SD card image into a
# small ext4 image with the root wrappers and /bin applets needed by the kernel init.
# Rootfs mode keeps the old layout; testsuite/root is copied as-is or basic-only fallback.
ifeq ($(OFFICIAL_IMG_SOURCE),release)
official-image:
	@if [ ! -f "$(OFFICIAL_RELEASE_IMG)" ] && [ -f "$(OFFICIAL_RELEASE_IMG).xz" ]; then xz -dk "$(OFFICIAL_RELEASE_IMG).xz"; fi
	@test -f "$(OFFICIAL_RELEASE_IMG)" || { echo "missing release image: $(OFFICIAL_RELEASE_IMG)" >&2; exit 1; }
	rm -rf $(OFFICIAL_ROOT)
	mkdir -p $(OFFICIAL_ROOT)/$(OFFICIAL_SUITE) $(OFFICIAL_ROOT)/bin
	for f in $$(debugfs -R "ls -p /$(OFFICIAL_SUITE)" "$(OFFICIAL_RELEASE_IMG)" 2>/dev/null | grep '/100' | cut -d/ -f6); do \
		debugfs -R "dump /$(OFFICIAL_SUITE)/$$f $(OFFICIAL_ROOT)/$(OFFICIAL_SUITE)/$$f" "$(OFFICIAL_RELEASE_IMG)" >/dev/null 2>&1 || true; \
	done
	for f in $$(debugfs -R "ls -p /$(OFFICIAL_SUITE)" "$(OFFICIAL_RELEASE_IMG)" 2>/dev/null | grep '/1007' | cut -d/ -f6); do \
		chmod +x $(OFFICIAL_ROOT)/$(OFFICIAL_SUITE)/$$f 2>/dev/null || true; \
	done
	for s in run-static.sh run-dynamic.sh; do \
		[ -f "$(OFFICIAL_ROOT)/$(OFFICIAL_SUITE)/$$s" ] || continue; \
		grep -q '^#!' "$(OFFICIAL_ROOT)/$(OFFICIAL_SUITE)/$$s" || sed -i '1i #!/bin/sh' "$(OFFICIAL_ROOT)/$(OFFICIAL_SUITE)/$$s"; \
	done
	if echo " $(OFFICIAL_BASIC_GROUPS) " | grep -q " basic "; then \
		debugfs -R "rdump /$(OFFICIAL_SUITE)/basic $(OFFICIAL_ROOT)/$(OFFICIAL_SUITE)" "$(OFFICIAL_RELEASE_IMG)" >/dev/null; \
	fi
	debugfs -R "rdump /$(OFFICIAL_SUITE)/lib $(OFFICIAL_ROOT)/$(OFFICIAL_SUITE)" "$(OFFICIAL_RELEASE_IMG)" >/dev/null
	if [ -f "$(TESTSUITE_REPO)/scripts/unixbench/sort.src" ]; then \
		cp "$(TESTSUITE_REPO)/scripts/unixbench/sort.src" "$(OFFICIAL_ROOT)/$(OFFICIAL_SUITE)/sort.src"; \
	fi
	if [ "$(OFFICIAL_SUITE)" = "musl" ]; then \
		mkdir -p $(OFFICIAL_ROOT)/glibc; \
		debugfs -R "rdump /glibc/lib $(OFFICIAL_ROOT)/glibc" "$(OFFICIAL_RELEASE_IMG)" >/dev/null; \
	fi
	ln -s /$(OFFICIAL_SUITE)/lib $(OFFICIAL_ROOT)/lib
	ln -s /$(OFFICIAL_SUITE)/lib $(OFFICIAL_ROOT)/lib64
	chmod +x $(OFFICIAL_ROOT)/$(OFFICIAL_SUITE)/busybox
	ln -s /$(OFFICIAL_SUITE)/busybox $(OFFICIAL_ROOT)/busybox
	for a in busybox sh sleep ls; do ln -s /$(OFFICIAL_SUITE)/busybox $(OFFICIAL_ROOT)/bin/$$a; done
	mkdir -p $(OFFICIAL_ROOT)/etc; \
	printf 'ip 0 IP\nicmp 1 ICMP\ntcp 6 TCP\nudp 17 UDP\nipv6 41 IPv6\nicmpv6 58 ICMPv6\n' > $(OFFICIAL_ROOT)/etc/protocols; \
	if [ -f "$(OFFICIAL_ROOT)/$(OFFICIAL_SUITE)/hello" ]; then \
		printf '#!/bin/sh\nexec /%s/lmbench_all hello "$$@"\n' "$(OFFICIAL_SUITE)" > $(OFFICIAL_ROOT)/$(OFFICIAL_SUITE)/hello; \
	fi
	for g in $(OFFICIAL_BASIC_GROUPS); do \
		printf 'cd /%s\n./busybox sh ./%s_testcode.sh\n' "$(OFFICIAL_SUITE)" $$g > $(OFFICIAL_ROOT)/$$g-$(OFFICIAL_SUITE)_testcode.sh; \
	done
	truncate -s $(OFFICIAL_IMG_SIZE) $(OFFICIAL_IMG)
	mkfs.ext4 -q -F -d $(OFFICIAL_ROOT) $(OFFICIAL_IMG)
else
official-image:
	rm -rf $(OFFICIAL_ROOT)
	mkdir -p $(OFFICIAL_ROOT)
	if [ -d "$(OFFICIAL_ROOT_SRC)" ]; then \
		cp -a "$(OFFICIAL_ROOT_SRC)/." $(OFFICIAL_ROOT)/; \
	else \
		mkdir -p $(OFFICIAL_ROOT)/basic; \
		cp -r $(OFFICIAL_BASIC_DIR)/. $(OFFICIAL_ROOT)/basic/; \
		printf '%s\n' \
			'./busybox echo "#### OS COMP TEST GROUP START basic ####"' \
			'cd ./basic' \
			'./run-all.sh' \
			'cd ..' \
			'./busybox echo "#### OS COMP TEST GROUP END basic ####"' \
			> $(OFFICIAL_ROOT)/basic_testcode.sh; \
	fi
	if [ -x "$(OFFICIAL_ROOT)/busybox" ]; then \
		mkdir -p $(OFFICIAL_ROOT)/bin; \
		for a in busybox sh sleep ls; do cp $(OFFICIAL_ROOT)/busybox $(OFFICIAL_ROOT)/bin/$$a; done; \
	fi
	mkdir -p $(OFFICIAL_ROOT)/etc; \
	printf 'ip 0 IP\nicmp 1 ICMP\ntcp 6 TCP\nudp 17 UDP\nipv6 41 IPv6\nicmpv6 58 ICMPv6\n' > $(OFFICIAL_ROOT)/etc/protocols; \
	if [ -f "$(OFFICIAL_ROOT)/$(OFFICIAL_SUITE)/hello" ]; then \
		printf '#!/bin/sh\nexec /%s/lmbench_all hello "$$@"\n' "$(OFFICIAL_SUITE)" > $(OFFICIAL_ROOT)/$(OFFICIAL_SUITE)/hello; \
	fi
	truncate -s $(OFFICIAL_IMG_SIZE) $(OFFICIAL_IMG)
	mkfs.ext4 -q -F -d $(OFFICIAL_ROOT) $(OFFICIAL_IMG)
endif

# Build basic test binaries from the pre-2025 test repository.
BASIC_LA_WORK := target/basic-la-work
BASIC_LA_DIR := $(BASIC_USER_DIR)/build/loongarch64
BASIC_RV_WORK := target/basic-rv-work
basic-rv-build:
	@test -d $(BASIC_USER_DIR)/src/oscomp || { echo "missing $(BASIC_USER_DIR) sources"; exit 1; }
	rm -rf $(BASIC_RV_WORK) $(BASIC_DIR)
	mkdir -p $(BASIC_RV_WORK)
	cp -r $(BASIC_USER_DIR)/include $(BASIC_USER_DIR)/lib $(BASIC_USER_DIR)/src \
		$(BASIC_USER_DIR)/CMakeLists.txt $(BASIC_USER_DIR)/Makefile $(BASIC_RV_WORK)/
	sed -i 's#-march=rv64imafdc -mabi=lp64d -mcmodel=medany#-march=rv64imafdc -mabi=lp64d -mcmodel=medany -std=gnu11 -Wno-error=int-conversion -Wno-error=incompatible-pointer-types -Wno-error=implicit-function-declaration#' \
		$(BASIC_RV_WORK)/CMakeLists.txt
	sed -i 's#target_link_options($${NAME} PRIVATE -Ttext $${ENTRY})#target_link_options($${NAME} PRIVATE -static -no-pie -Ttext $${ENTRY})#' \
		$(BASIC_RV_WORK)/CMakeLists.txt
	make -C $(BASIC_RV_WORK) ARCH=riscv64 CHAPTER=7 MODE=release binary
	mkdir -p $(dir $(BASIC_DIR))
	cp -a $(BASIC_RV_WORK)/build/riscv64 $(BASIC_DIR)

basic-la-build:
	@test -d $(BASIC_USER_DIR)/src/oscomp || { echo "missing $(BASIC_USER_DIR) sources"; exit 1; }
	rm -rf $(BASIC_LA_WORK) $(BASIC_LA_DIR)
	mkdir -p $(BASIC_LA_WORK)/obj $(BASIC_LA_DIR)/mnt
	cp -r $(BASIC_USER_DIR)/include $(BASIC_USER_DIR)/lib $(BASIC_USER_DIR)/src $(BASIC_LA_WORK)/
	{ cat $(BASIC_LA_WORK)/lib/arch/loongarch64/syscall_ids.h.in; sed -n -e 's/__NR_/SYS_/p' $(BASIC_LA_WORK)/lib/arch/loongarch64/syscall_ids.h.in; } > $(BASIC_LA_WORK)/lib/syscall_ids.h
	@set -e; CC=$(USER_CC_la); FLAGS="-march=loongarch64 -mabi=lp64d -fPIC -mno-relax -nostdinc -fno-builtin -nostdlib -fno-stack-protector -O2 -Wno-int-conversion -Wno-incompatible-pointer-types -Wno-implicit-function-declaration -Wno-deprecated-non-prototype -Wno-return-type -I$(BASIC_LA_WORK)/include -I$(BASIC_LA_WORK)/lib/arch/loongarch64 -I$(BASIC_LA_WORK)/lib"; 	for f in $(BASIC_LA_WORK)/lib/*.c; do $$CC $$FLAGS -c "$$f" -o "$(BASIC_LA_WORK)/obj/$$(basename "$$f" .c).o"; done; 	$$CC $$FLAGS -c $(BASIC_LA_WORK)/lib/arch/loongarch64/crt.S -o $(BASIC_LA_WORK)/obj/crt.o; 	$$CC $$FLAGS -c $(BASIC_LA_WORK)/lib/arch/loongarch64/clone.s -o $(BASIC_LA_WORK)/obj/clone.o; 	ar rcs $(BASIC_LA_WORK)/libulib.a $(BASIC_LA_WORK)/obj/*.o; 	LDFLAGS="-static -fuse-ld=lld -Wl,--image-base=0 -Wl,-Ttext=0x1000 -Wl,-e,_start -Wl,-T,$(BASIC_LA_WORK)/lib/arch/loongarch64/user.ld"; 	for t in $$(sed -n '/^tests="/,/^"/p' $(BASIC_LA_WORK)/src/oscomp/run-all.sh | grep -v '^tests=' | tr -d '"' ) test_echo; do 		$$CC $$FLAGS $$LDFLAGS $(BASIC_LA_WORK)/src/oscomp/$$t.c $(BASIC_LA_WORK)/libulib.a -o $(BASIC_LA_DIR)/$$t; 	done; 	cp $(BASIC_LA_WORK)/src/oscomp/run-all.sh $(BASIC_LA_WORK)/src/oscomp/text.txt $(BASIC_LA_DIR)/

official-test: all official-image
	@rm -f $(OFFICIAL_LOG).status; \
	( $(OFFICIAL_TIMEOUT_CMD) $(OFFICIAL_QEMU) $(OFFICIAL_MACHINE) -kernel $(OFFICIAL_KERNEL) -m $(OFFICIAL_MEM) -nographic -smp $(OFFICIAL_SMP) $(OFFICIAL_BIOS) \
		-drive file=$(OFFICIAL_IMG),if=none,format=raw,id=x0 \
		$(OFFICIAL_BLK) -no-reboot \
		$(OFFICIAL_NET) \
		-icount $(OFFICIAL_ICOUNT) -rtc base=utc,clock=vm \
		$(OFFICIAL_X1) </dev/null 2>&1; echo $$? > $(OFFICIAL_LOG).status ) | tee $(OFFICIAL_LOG); \
	status=$$(cat $(OFFICIAL_LOG).status); rm -f $(OFFICIAL_LOG).status; \
	test $$status -eq 0
	@python3 -c 'import glob,os,re,sys; s=open(sys.argv[1]).read(); st=re.findall(r"#### OS COMP TEST GROUP START (\S+) ####", s); en=re.findall(r"#### OS COMP TEST GROUP END (\S+) ####", s); exp=[os.path.basename(p)[:-len("_testcode.sh")] for p in glob.glob(os.path.join(sys.argv[2], "*_testcode.sh"))]; assert st, "no test groups executed"; assert st == en, f"group markers mismatch: {st} vs {en}"; missing=[g for g in exp if g not in st]; assert not missing, f"missing groups: {missing} (ran {st})"; print("official groups:", ", ".join(st))' $(OFFICIAL_LOG) $(OFFICIAL_ROOT)
	@if grep -q "GROUP START basic" $(OFFICIAL_LOG); then \
		python3 $(OFFICIAL_TEST_RUNNER) $(OFFICIAL_LOG) | tee $(OFFICIAL_LOG).json; \
		python3 -c 'import json,sys; r=json.load(open(sys.argv[1])); bad=[x["name"] for x in r if x["passed"] != x["all"]]; sys.exit(1 if bad else 0)' $(OFFICIAL_LOG).json; \
	fi
	@if grep -Eq "testcase .* fail|^FAIL |[[:space:]]FAIL .*\[status|sigtimedwait failed|Invalid argument|end: fail|kernel panic|cannot open shared object file|Memory allocation failed|can't execute|Exec format error|unable to become a daemon" $(OFFICIAL_LOG); then echo "test failures detected" >&2; exit 1; fi

ifeq ($(OFFICIAL_IMG_SOURCE),release)
official-full-image:
	@if [ ! -f "$(OFFICIAL_RELEASE_IMG)" ] && [ -f "$(OFFICIAL_RELEASE_IMG).xz" ]; then xz -dk "$(OFFICIAL_RELEASE_IMG).xz"; fi
	@test -f "$(OFFICIAL_RELEASE_IMG)" || { echo "missing release image: $(OFFICIAL_RELEASE_IMG)" >&2; exit 1; }
	rm -rf $(OFFICIAL_FULL_ROOT)
	mkdir -p $(OFFICIAL_FULL_ROOT)/$(OFFICIAL_SUITE) $(OFFICIAL_FULL_ROOT)/bin
	for f in $$(debugfs -R "ls -p /$(OFFICIAL_SUITE)" "$(OFFICIAL_RELEASE_IMG)" 2>/dev/null | grep '/100' | cut -d/ -f6); do \
		debugfs -R "dump /$(OFFICIAL_SUITE)/$$f $(OFFICIAL_FULL_ROOT)/$(OFFICIAL_SUITE)/$$f" "$(OFFICIAL_RELEASE_IMG)" >/dev/null; \
	done
	for f in $$(debugfs -R "ls -p /$(OFFICIAL_SUITE)" "$(OFFICIAL_RELEASE_IMG)" 2>/dev/null | grep '/1007' | cut -d/ -f6); do \
		chmod +x $(OFFICIAL_FULL_ROOT)/$(OFFICIAL_SUITE)/$$f 2>/dev/null || true; \
	done
	for s in run-static.sh run-dynamic.sh; do \
		[ -f "$(OFFICIAL_FULL_ROOT)/$(OFFICIAL_SUITE)/$$s" ] || continue; \
		grep -q '^#!' "$(OFFICIAL_FULL_ROOT)/$(OFFICIAL_SUITE)/$$s" || sed -i '1i #!/bin/sh' "$(OFFICIAL_FULL_ROOT)/$(OFFICIAL_SUITE)/$$s"; \
	done
	debugfs -R "rdump /$(OFFICIAL_SUITE)/basic $(OFFICIAL_FULL_ROOT)/$(OFFICIAL_SUITE)" "$(OFFICIAL_RELEASE_IMG)" >/dev/null
	debugfs -R "rdump /$(OFFICIAL_SUITE)/lib $(OFFICIAL_FULL_ROOT)/$(OFFICIAL_SUITE)" "$(OFFICIAL_RELEASE_IMG)" >/dev/null
	if [ -f "$(TESTSUITE_REPO)/scripts/unixbench/sort.src" ]; then \
		cp "$(TESTSUITE_REPO)/scripts/unixbench/sort.src" "$(OFFICIAL_FULL_ROOT)/$(OFFICIAL_SUITE)/sort.src"; \
	fi
	if [ "$(OFFICIAL_SUITE)" = "musl" ]; then \
		mkdir -p $(OFFICIAL_FULL_ROOT)/glibc; \
		debugfs -R "rdump /glibc/lib $(OFFICIAL_FULL_ROOT)/glibc" "$(OFFICIAL_RELEASE_IMG)" >/dev/null; \
	fi
	ln -s /$(OFFICIAL_SUITE)/lib $(OFFICIAL_FULL_ROOT)/lib
	ln -s /$(OFFICIAL_SUITE)/lib $(OFFICIAL_FULL_ROOT)/lib64
	chmod +x $(OFFICIAL_FULL_ROOT)/$(OFFICIAL_SUITE)/busybox
	ln -s /$(OFFICIAL_SUITE)/busybox $(OFFICIAL_FULL_ROOT)/busybox
	for a in busybox sh sleep ls; do ln -s /$(OFFICIAL_SUITE)/busybox $(OFFICIAL_FULL_ROOT)/bin/$$a; done
	mkdir -p $(OFFICIAL_FULL_ROOT)/etc; \
	printf 'ip 0 IP\nicmp 1 ICMP\ntcp 6 TCP\nudp 17 UDP\nipv6 41 IPv6\nicmpv6 58 ICMPv6\n' > $(OFFICIAL_FULL_ROOT)/etc/protocols; \
	if [ -f "$(OFFICIAL_FULL_ROOT)/$(OFFICIAL_SUITE)/hello" ]; then \
		printf '#!/bin/sh\nexec /%s/lmbench_all hello "$$@"\n' "$(OFFICIAL_SUITE)" > $(OFFICIAL_FULL_ROOT)/$(OFFICIAL_SUITE)/hello; \
	fi
	for s in $(OFFICIAL_FULL_ROOT)/$(OFFICIAL_SUITE)/*_testcode.sh; do \
		g=$$(basename "$$s" _testcode.sh); \
		if [ -n "$(OFFICIAL_GROUP)" ] && [ "$$g" != "$(OFFICIAL_GROUP)" ]; then continue; fi; \
		case " $(OFFICIAL_FULL_EXCLUDE) " in *" $$g "*) continue;; esac; \
		printf 'cd /%s\n./busybox sh ./%s_testcode.sh\n' "$(OFFICIAL_SUITE)" "$$g" > $(OFFICIAL_FULL_ROOT)/$$g-$(OFFICIAL_SUITE)_testcode.sh; \
	done
	truncate -s $(OFFICIAL_IMG_SIZE) $(OFFICIAL_FULL_IMG)
	mkfs.ext4 -q -F -d $(OFFICIAL_FULL_ROOT) $(OFFICIAL_FULL_IMG)
else
official-full-image:
	@test -d "$(OFFICIAL_FULL_SRC)" || { echo "missing $(OFFICIAL_FULL_SRC)"; exit 1; }
	rm -rf $(OFFICIAL_FULL_ROOT)
	mkdir -p $(OFFICIAL_FULL_ROOT)
	cp -a "$(OFFICIAL_FULL_SRC)/." $(OFFICIAL_FULL_ROOT)/
	if [ -x "$(OFFICIAL_FULL_ROOT)/busybox" ]; then \
		mkdir -p $(OFFICIAL_FULL_ROOT)/bin; \
		for a in busybox sh sleep ls; do cp $(OFFICIAL_FULL_ROOT)/busybox $(OFFICIAL_FULL_ROOT)/bin/$$a; done; \
	fi
	mkdir -p $(OFFICIAL_FULL_ROOT)/etc; \
	printf 'ip 0 IP\nicmp 1 ICMP\ntcp 6 TCP\nudp 17 UDP\nipv6 41 IPv6\nicmpv6 58 ICMPv6\n' > $(OFFICIAL_FULL_ROOT)/etc/protocols; \
	if [ -f "$(OFFICIAL_FULL_ROOT)/$(OFFICIAL_SUITE)/hello" ]; then \
		printf '#!/bin/sh\nexec /%s/lmbench_all hello "$$@"\n' "$(OFFICIAL_SUITE)" > $(OFFICIAL_FULL_ROOT)/$(OFFICIAL_SUITE)/hello; \
	fi
	truncate -s $(OFFICIAL_IMG_SIZE) $(OFFICIAL_FULL_IMG)
	mkfs.ext4 -q -F -d $(OFFICIAL_FULL_ROOT) $(OFFICIAL_FULL_IMG)
endif

official-full: all official-full-image official-full-run

official-full-run:
	@rm -f $(OFFICIAL_FULL_LOG).status; \
	( $(OFFICIAL_FULL_TIMEOUT_CMD) $(OFFICIAL_QEMU) $(OFFICIAL_MACHINE) -kernel $(OFFICIAL_KERNEL) -m $(OFFICIAL_MEM) -nographic -smp $(OFFICIAL_SMP) $(OFFICIAL_BIOS) \
		-drive file=$(OFFICIAL_FULL_IMG),if=none,format=raw,id=x0 \
		$(OFFICIAL_BLK) -no-reboot \
		$(OFFICIAL_NET) \
		-icount $(OFFICIAL_ICOUNT) -rtc base=utc,clock=vm \
		$(OFFICIAL_X1) </dev/null 2>&1; echo $$? > $(OFFICIAL_FULL_LOG).status ) | tee $(OFFICIAL_FULL_LOG); \
	status=$$(cat $(OFFICIAL_FULL_LOG).status); rm -f $(OFFICIAL_FULL_LOG).status; \
	if [ $$status -eq 0 ]; then echo "official-full-run: natural exit (status 0)"; \
	elif [ $$status -eq 124 ]; then echo "official-full-run: timeout (status 124)" >&2; \
	else echo "official-full-run: qemu exited with status $$status" >&2; fi; \
	test $$status -eq 0
	@python3 -c 'import glob,os,re,sys; log=open(sys.argv[1]).read(); st=re.findall(r"#### OS COMP TEST GROUP START (\S+) ####", log); en=re.findall(r"#### OS COMP TEST GROUP END (\S+) ####", log); exp=[os.path.basename(p)[:-len("_testcode.sh")] for p in glob.glob(os.path.join(sys.argv[2], "*_testcode.sh"))]; assert st, "no test groups executed"; assert st == en, f"group markers mismatch: {st} vs {en}"; missing=[g for g in exp if g not in st]; assert not missing, f"missing groups: {missing} (ran {st})"; print("official-full groups:", ", ".join(st))' $(OFFICIAL_FULL_LOG) $(OFFICIAL_FULL_ROOT)
	@if grep -q "GROUP START basic" $(OFFICIAL_FULL_LOG); then \
		awk '/#### OS COMP TEST GROUP START basic/{p=1} /#### OS COMP TEST GROUP END basic/{print; exit} p' $(OFFICIAL_FULL_LOG) > $(OFFICIAL_FULL_LOG).basic; \
		python3 $(OFFICIAL_TEST_RUNNER) $(OFFICIAL_FULL_LOG).basic | tee $(OFFICIAL_FULL_LOG).json; \
		python3 -c 'import json,sys; r=json.load(open(sys.argv[1])); bad=[x["name"] for x in r if x["passed"] != x["all"]]; sys.exit(1 if bad else 0)' $(OFFICIAL_FULL_LOG).json; \
	fi
	@if grep -Eq "kernel panic|cannot open shared object file|testcase .* fail|^FAIL |[[:space:]]FAIL .*\[status|sigtimedwait failed|Invalid argument|end: fail|Memory allocation failed|can't execute|Exec format error|unable to become a daemon" $(OFFICIAL_FULL_LOG); then echo "test failures detected" >&2; exit 1; fi

official-full-parallel:
	@python3 scripts/run_official_full_parallel.py \
		--arch "$(OFFICIAL_ARCH)" \
		--jobs "$(JOBS)" \
		--suite "$(OFFICIAL_SUITE)" \
		--release-img "$(OFFICIAL_RELEASE_IMG)" \
		--exclude "$(OFFICIAL_FULL_EXCLUDE)" \
		--timeout "$(OFFICIAL_FULL_TIMEOUT)" \
		--group-timeouts "$(OFFICIAL_FULL_GROUP_TIMEOUTS)" \
		--port-base "$(OFFICIAL_FULL_PORT_BASE)" \
		--groups "$(OFFICIAL_GROUP)"

clean:
	$(CARGO) clean
	rm -rf $(BASIC_LA_WORK) $(BASIC_RV_WORK)
	rm -f kernel-rv kernel-la
