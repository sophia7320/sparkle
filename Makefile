TARGET_riscv64 := riscv64gc-unknown-none-elf
TARGET_loongarch64 := loongarch64-unknown-none

QEMU_riscv64 := qemu-system-riscv64 -machine virt -nographic -bios default \
	-kernel target/$(TARGET_riscv64)/release/sparkle-kernel
QEMU_loongarch64 := qemu-system-loongarch64 -machine virt -nographic \
	-kernel target/$(TARGET_loongarch64)/release/sparkle-kernel

.PHONY: all build build-riscv64 build-loongarch64 run-riscv64 run-loongarch64 verify clean

all: build

build: build-riscv64 build-loongarch64

build-riscv64:
	cargo build --release --target $(TARGET_riscv64) -p sparkle-kernel

build-loongarch64:
	cargo build --release --target $(TARGET_loongarch64) -p sparkle-kernel

run-riscv64: build-riscv64
	$(QEMU_riscv64)

run-loongarch64: build-loongarch64
	$(QEMU_loongarch64)

verify:
	cargo verus verify -p sparkle-verified

clean:
	cargo clean
