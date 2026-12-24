TARGET_riscv64 := riscv64gc-unknown-none-elf
TARGET_loongarch64 := loongarch64-unknown-none

CARGO ?= cargo
QEMU_riscv64 ?= qemu-system-riscv64
QEMU_loongarch64 ?= qemu-system-loongarch64
USER_CC ?= riscv64-linux-gnu-gcc
USER_ELF := target/user-hello
USER_ROOT := target/user-root
USER_IMG := target/user-smoke-rv.img
BASIC_DIR := testsuite/basic/user/build/riscv64
BASIC_ROOT := target/basic-root
BASIC_IMG := target/basic-smoke-rv.img

ARCH ?= riscv64
OFFICIAL_ARCH ?= $(ARCH)
ifeq ($(OFFICIAL_ARCH),riscv64)
OFFICIAL_KERNEL := kernel-rv
OFFICIAL_QEMU := $(QEMU_riscv64)
OFFICIAL_BASIC_DIR := testsuite/basic/user/build/riscv64
OFFICIAL_ROOT := target/official-rv-root
OFFICIAL_IMG := target/official-rv.img
OFFICIAL_MACHINE := -machine virt
OFFICIAL_BIOS := -bios default
OFFICIAL_BLK := -device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0
OFFICIAL_NET := -device virtio-net-device,netdev=net0 -netdev user,id=net0
else ifeq ($(OFFICIAL_ARCH),loongarch64)
OFFICIAL_KERNEL := kernel-la
OFFICIAL_QEMU := $(QEMU_loongarch64)
OFFICIAL_BASIC_DIR := testsuite/basic/user/build/loongarch64
OFFICIAL_ROOT := target/official-la-root
OFFICIAL_IMG := target/official-la.img
OFFICIAL_MACHINE :=
OFFICIAL_BIOS :=
OFFICIAL_BLK := -device virtio-blk-pci,drive=x0,bus=virtio-mmio-bus.0
OFFICIAL_NET := -device virtio-net-pci,netdev=net0 -netdev user,id=net0,hostfwd=tcp::5555-:5555,hostfwd=udp::5555-:5555
else
$(error OFFICIAL_ARCH must be riscv64 or loongarch64)
endif

BLOCK_TEST_IMG_rv := target/block-test-rv.img
BLOCK_TEST_IMG_la := target/block-test-la.img
BLOCK_SMOKE_IMG_rv := target/block-smoke-rv.img
BLOCK_SMOKE_IMG_la := target/block-smoke-la.img

VENDOR_DIR := $(CURDIR)/vendor
CARGO_VENDOR_ARGS := --config 'source.crates-io.replace-with="vendored-sources"' \
	--config 'source.vendored-sources.directory="$(VENDOR_DIR)"'

.PHONY: all build kernel-rv kernel-la vendor-restore \
	run-riscv64 run-loongarch64 \
	check-block check-block-rv check-block-la smoke-block smoke-block-rv smoke-block-la \
	user-smoke basic-smoke official-test clean

all: kernel-rv kernel-la

build: all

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

# Correctness test tier (default development test): blank raw disk, read/write/error paths.
check-block: check-block-rv check-block-la

check-block-rv: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_riscv64) -p sparkle-tests --bin sparkle-test-kernel
	truncate -s 1M $(BLOCK_TEST_IMG_rv)
	@out=$$(timeout 30 $(QEMU_riscv64) -machine virt -bios default -nographic -m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off \
		-kernel target/$(TARGET_riscv64)/release/sparkle-test-kernel \
		-drive file=$(BLOCK_TEST_IMG_rv),if=none,format=raw,id=x0 \
		-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 2>&1); echo "$$out"; echo "$$out" | grep -q "page allocator: OK"; echo "$$out" | grep -q "block correctness: OK"

check-block-la: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_loongarch64) -p sparkle-tests --bin sparkle-test-kernel
	truncate -s 1M $(BLOCK_TEST_IMG_la)
	@out=$$(timeout 30 $(QEMU_loongarch64) -machine virt -nographic -m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off \
		-kernel target/$(TARGET_loongarch64)/release/sparkle-test-kernel \
		-drive file=$(BLOCK_TEST_IMG_la),if=none,format=raw,id=x0 \
		-device virtio-blk-pci,drive=x0 2>&1); echo "$$out"; echo "$$out" | grep -q "page allocator: OK"; echo "$$out" | grep -q "block correctness: OK"

# Smoke test tier (milestone check): EXT4 image, mount, list root, read a known file.
EXT4_ROOT := target/ext4-root

smoke-block: smoke-block-rv smoke-block-la

smoke-block-rv: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_riscv64) -p sparkle-tests --bin sparkle-test-kernel
	rm -rf $(EXT4_ROOT) && mkdir -p $(EXT4_ROOT)/basic
	printf 'sparkle-ext4-ok\n' > $(EXT4_ROOT)/basic/hello.txt
	truncate -s 16M $(BLOCK_SMOKE_IMG_rv)
	mkfs.ext4 -q -F -d $(EXT4_ROOT) $(BLOCK_SMOKE_IMG_rv)
	@out=$$(timeout 30 $(QEMU_riscv64) -machine virt -bios default -nographic -m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off \
		-kernel target/$(TARGET_riscv64)/release/sparkle-test-kernel \
		-drive file=$(BLOCK_SMOKE_IMG_rv),if=none,format=raw,id=x0 \
		-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 2>&1); echo "$$out"; echo "$$out" | grep -q "page allocator: OK"; echo "$$out" | grep -q "ext4 mount: OK"; echo "$$out" | grep -q "ext4 read: OK"

smoke-block-la: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_loongarch64) -p sparkle-tests --bin sparkle-test-kernel
	rm -rf $(EXT4_ROOT) && mkdir -p $(EXT4_ROOT)/basic
	printf 'sparkle-ext4-ok\n' > $(EXT4_ROOT)/basic/hello.txt
	truncate -s 16M $(BLOCK_SMOKE_IMG_la)
	mkfs.ext4 -q -F -d $(EXT4_ROOT) $(BLOCK_SMOKE_IMG_la)
	@out=$$(timeout 30 $(QEMU_loongarch64) -machine virt -nographic -m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off \
		-kernel target/$(TARGET_loongarch64)/release/sparkle-test-kernel \
		-drive file=$(BLOCK_SMOKE_IMG_la),if=none,format=raw,id=x0 \
		-device virtio-blk-pci,drive=x0 2>&1); echo "$$out"; echo "$$out" | grep -q "page allocator: OK"; echo "$$out" | grep -q "ext4 mount: OK"; echo "$$out" | grep -q "ext4 read: OK"

user-smoke: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_riscv64) -p sparkle-kernel
	rm -rf $(USER_ROOT)
	mkdir -p $(USER_ROOT)/basic
	$(USER_CC) -march=rv64gc -mabi=lp64d -nostdlib -static -no-pie -Wl,-Ttext=0x1000 -Wl,-e,_start -o $(USER_ELF) tests/user/hello.S
	cp $(USER_ELF) $(USER_ROOT)/basic/hello
	truncate -s 16M $(USER_IMG)
	mkfs.ext4 -q -F -d $(USER_ROOT) $(USER_IMG)
	@out=$$(timeout 30 $(QEMU_riscv64) -machine virt -bios default -nographic -m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off \
		-kernel target/$(TARGET_riscv64)/release/sparkle-kernel \
		-drive file=$(USER_IMG),if=none,format=raw,id=x0 \
		-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 2>&1); status=$$?; echo "$$out"; \
		test $$status -eq 0 && echo "$$out" | grep -q "user start" && echo "$$out" | grep -q "user write: OK"

basic-smoke: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_riscv64) -p sparkle-kernel
	rm -rf $(BASIC_ROOT)
	mkdir -p $(BASIC_ROOT)/basic
	cp -r $(BASIC_DIR)/. $(BASIC_ROOT)/basic/
	truncate -s 32M $(BASIC_IMG)
	mkfs.ext4 -q -F -d $(BASIC_ROOT) $(BASIC_IMG)
	@out=$$(timeout 60 $(QEMU_riscv64) -machine virt -bios default -nographic -m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off \
		-kernel target/$(TARGET_riscv64)/release/sparkle-kernel \
		-drive file=$(BASIC_IMG),if=none,format=raw,id=x0 \
		-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 2>&1); status=$$?; echo "$$out"; \
		test $$status -eq 0 && \
		echo "$$out" | grep -q "#### OS COMP TEST GROUP START basic ####" && \
		echo "$$out" | grep -q "#### OS COMP TEST GROUP END basic ####" && \
		echo "$$out" | grep -q "getpid success." && \
		test $$(echo "$$out" | grep -c '^Testing ') -eq 32

# Official layout and QEMU command line from the contest instructions.
official-test: all
	rm -rf $(OFFICIAL_ROOT)
	mkdir -p $(OFFICIAL_ROOT)/basic
	cp -r $(OFFICIAL_BASIC_DIR)/. $(OFFICIAL_ROOT)/basic/
	printf '%s\n' \
		'./busybox echo "#### OS COMP TEST GROUP START basic ####"' \
		'cd ./basic' \
		'./run-all.sh' \
		'cd ..' \
		'./busybox echo "#### OS COMP TEST GROUP END basic ####"' \
		> $(OFFICIAL_ROOT)/basic_testcode.sh
	truncate -s 32M $(OFFICIAL_IMG)
	mkfs.ext4 -q -F -d $(OFFICIAL_ROOT) $(OFFICIAL_IMG)
	@out=$$(timeout 60 $(OFFICIAL_QEMU) $(OFFICIAL_MACHINE) -kernel $(OFFICIAL_KERNEL) -m 256M -nographic -smp 1 $(OFFICIAL_BIOS) \
		-drive file=$(OFFICIAL_IMG),if=none,format=raw,id=x0 \
		$(OFFICIAL_BLK) -no-reboot \
		$(OFFICIAL_NET) \
		-icount shift=3,align=off,sleep=off -rtc base=utc,clock=vm 2>&1); status=$$?; echo "$$out"; \
		test $$status -eq 0 && \
		echo "$$out" | grep -q "#### OS COMP TEST GROUP START basic ####" && \
		echo "$$out" | grep -q "#### OS COMP TEST GROUP END basic ####" && \
		echo "$$out" | grep -q "getpid success." && \
		test $$(echo "$$out" | grep -c '^Testing ') -eq 32

clean:
	$(CARGO) clean
	rm -f kernel-rv kernel-la
