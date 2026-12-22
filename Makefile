TARGET_riscv64 := riscv64gc-unknown-none-elf
TARGET_loongarch64 := loongarch64-unknown-none

CARGO ?= cargo
QEMU_riscv64 ?= qemu-system-riscv64
QEMU_loongarch64 ?= qemu-system-loongarch64

.PHONY: all build kernel-rv kernel-la verify run-riscv64 run-loongarch64 clean

all: kernel-rv kernel-la

build: all

kernel-rv:
	$(CARGO) build --release --target $(TARGET_riscv64) -p sparkle-kernel
	cp target/$(TARGET_riscv64)/release/sparkle-kernel kernel-rv

kernel-la:
	$(CARGO) build --release --target $(TARGET_loongarch64) -p sparkle-kernel
	cp target/$(TARGET_loongarch64)/release/sparkle-kernel kernel-la

run-riscv64: kernel-rv
	$(QEMU_riscv64) -machine virt -nographic -bios default -kernel kernel-rv

run-loongarch64: kernel-la
	$(QEMU_loongarch64) -machine virt -nographic -kernel kernel-la

verify:
	cd verified && cargo verus verify

clean:
	$(CARGO) clean
	rm -f kernel-rv kernel-la
