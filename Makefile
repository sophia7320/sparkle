TARGET_riscv64 := riscv64gc-unknown-none-elf
TARGET_loongarch64 := loongarch64-unknown-none

CARGO ?= cargo
QEMU_riscv64 ?= qemu-system-riscv64
QEMU_loongarch64 ?= qemu-system-loongarch64

BLOCK_TEST_IMG_rv := target/block-test-rv.img
BLOCK_TEST_IMG_la := target/block-test-la.img
BLOCK_SMOKE_IMG_rv := target/block-smoke-rv.img
BLOCK_SMOKE_IMG_la := target/block-smoke-la.img

VENDOR_DIR := $(CURDIR)/vendor
CARGO_VENDOR_ARGS := --config 'source.crates-io.replace-with="vendored-sources"' \
	--config 'source.vendored-sources.directory="$(VENDOR_DIR)"'

.PHONY: all build kernel-rv kernel-la vendor-restore verify verify-fast verify-full \
	run-riscv64 run-loongarch64 \
	check-block check-block-rv check-block-la smoke-block smoke-block-rv smoke-block-la clean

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

# Fast path: verify workspace crates only (skip re-verifying vendored vstd).
verify: verify-fast

verify-fast: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) verus focus -p sparkle-verified -p ostd -p virtio --target $(TARGET_riscv64)

# Full path: also verify vendored vstd.
verify-full: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) verus verify -p sparkle-verified -p ostd -p virtio --target $(TARGET_riscv64)

# Correctness test tier (default development test): blank raw disk, read/write/error paths.
check-block: check-block-rv check-block-la

check-block-rv: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_riscv64) -p sparkle-kernel --features block-correctness
	truncate -s 1M $(BLOCK_TEST_IMG_rv)
	@out=$$(timeout 30 $(QEMU_riscv64) -machine virt -bios default -nographic -m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off \
		-kernel target/$(TARGET_riscv64)/release/sparkle-kernel \
		-drive file=$(BLOCK_TEST_IMG_rv),if=none,format=raw,id=x0 \
		-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 2>&1); echo "$$out"; echo "$$out" | grep -q "page allocator: OK"; echo "$$out" | grep -q "block correctness: OK"

check-block-la: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_loongarch64) -p sparkle-kernel --features block-correctness
	truncate -s 1M $(BLOCK_TEST_IMG_la)
	@out=$$(timeout 30 $(QEMU_loongarch64) -machine virt -nographic -m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off \
		-kernel target/$(TARGET_loongarch64)/release/sparkle-kernel \
		-drive file=$(BLOCK_TEST_IMG_la),if=none,format=raw,id=x0 \
		-device virtio-blk-pci,drive=x0 2>&1); echo "$$out"; echo "$$out" | grep -q "page allocator: OK"; echo "$$out" | grep -q "block correctness: OK"

# Smoke test tier (milestone check): EXT4 image, mount, list root, read a known file.
EXT4_ROOT := target/ext4-root

smoke-block: smoke-block-rv smoke-block-la

smoke-block-rv: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_riscv64) -p sparkle-kernel --features selftest
	rm -rf $(EXT4_ROOT) && mkdir -p $(EXT4_ROOT)/basic
	printf 'sparkle-ext4-ok\n' > $(EXT4_ROOT)/basic/hello.txt
	truncate -s 16M $(BLOCK_SMOKE_IMG_rv)
	mkfs.ext4 -q -F -d $(EXT4_ROOT) $(BLOCK_SMOKE_IMG_rv)
	@out=$$(timeout 30 $(QEMU_riscv64) -machine virt -bios default -nographic -m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off \
		-kernel target/$(TARGET_riscv64)/release/sparkle-kernel \
		-drive file=$(BLOCK_SMOKE_IMG_rv),if=none,format=raw,id=x0 \
		-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 2>&1); echo "$$out"; echo "$$out" | grep -q "page allocator: OK"; echo "$$out" | grep -q "ext4 mount: OK"; echo "$$out" | grep -q "ext4 read: OK"

smoke-block-la: vendor-restore
	$(CARGO) $(CARGO_VENDOR_ARGS) build --release --target $(TARGET_loongarch64) -p sparkle-kernel --features selftest
	rm -rf $(EXT4_ROOT) && mkdir -p $(EXT4_ROOT)/basic
	printf 'sparkle-ext4-ok\n' > $(EXT4_ROOT)/basic/hello.txt
	truncate -s 16M $(BLOCK_SMOKE_IMG_la)
	mkfs.ext4 -q -F -d $(EXT4_ROOT) $(BLOCK_SMOKE_IMG_la)
	@out=$$(timeout 30 $(QEMU_loongarch64) -machine virt -nographic -m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off \
		-kernel target/$(TARGET_loongarch64)/release/sparkle-kernel \
		-drive file=$(BLOCK_SMOKE_IMG_la),if=none,format=raw,id=x0 \
		-device virtio-blk-pci,drive=x0 2>&1); echo "$$out"; echo "$$out" | grep -q "page allocator: OK"; echo "$$out" | grep -q "ext4 mount: OK"; echo "$$out" | grep -q "ext4 read: OK"

clean:
	$(CARGO) clean
	rm -f kernel-rv kernel-la
