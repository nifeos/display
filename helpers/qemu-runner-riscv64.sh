#!/bin/sh
# Name: provisional.
#
# QEMU runner for the compositor behavior tests on riscv64: boot the ELF directly on the virt
# machine with OpenSBI in -bios, one virtio-gpu-pci behind the RISC-V IOMMU and nothing else.

ELF="$1"
shift

if [ -n "${NIFE_INITIAL_RAMDISK:-}" ] && [ ! -f "$NIFE_INITIAL_RAMDISK" ]; then
    echo "qemu-runner-riscv64: NIFE_INITIAL_RAMDISK=$NIFE_INITIAL_RAMDISK does not exist" >&2
    exit 1
fi

set --
if [ -n "${NIFE_INITIAL_RAMDISK:-}" ]; then
    set -- "$@" -initrd "$NIFE_INITIAL_RAMDISK"
fi
if [ -n "${NIFE_GPU_MON:-}" ]; then
    set -- "$@" -monitor "unix:$NIFE_GPU_MON,server,nowait"
fi

exec qemu-system-riscv64 \
    -machine virt \
    -cpu rv64 \
    -smp 4 \
    -m 256M \
    -bios default \
    -display none \
    -serial stdio \
    -nic none \
    -device riscv-iommu-pci,intremap=on,g-stage=on \
    -kernel "$ELF" \
    "$@" \
    -device virtio-gpu-pci,disable-legacy=on,iommu_platform=on,addr=0x11.0
