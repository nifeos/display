#!/bin/sh
# Name: provisional.
#
# QEMU runner for the compositor behavior tests on aarch64: flatten the test ELF into the flat
# Image QEMU's virt machine boots, then attach one virtio-gpu-pci behind the SMMUv3 and nothing
# else.

ELF="$1"
shift

if [ -n "${NIFE_INITIAL_RAMDISK:-}" ] && [ ! -f "$NIFE_INITIAL_RAMDISK" ]; then
    echo "qemu-runner-aarch64: NIFE_INITIAL_RAMDISK=$NIFE_INITIAL_RAMDISK does not exist" >&2
    exit 1
fi

SYSROOT="$(rustc --print sysroot)"
HOST="$(rustc -vV | sed -n 's/^host: //p')"
OBJCOPY="$SYSROOT/lib/rustlib/$HOST/bin/llvm-objcopy"
if [ ! -x "$OBJCOPY" ]; then
    echo "qemu-runner-aarch64: llvm-objcopy not found at $OBJCOPY (the llvm-tools rustup component provides it)" >&2
    exit 1
fi

IMG="$ELF.img"
"$OBJCOPY" -O binary --remove-section=.eh_frame --remove-section=.eh_frame_hdr "$ELF" "$IMG"

set --
if [ -n "${NIFE_INITIAL_RAMDISK:-}" ]; then
    set -- "$@" -initrd "$NIFE_INITIAL_RAMDISK"
fi
if [ -n "${NIFE_GPU_MON:-}" ]; then
    set -- "$@" -monitor "unix:$NIFE_GPU_MON,server,nowait"
fi

exec qemu-system-aarch64 \
    -machine virt,gic-version=3,its=on,iommu=smmuv3 \
    -cpu cortex-a72 \
    -smp 4 \
    -m 256M \
    -display none \
    -serial stdio \
    -nic none \
    -semihosting \
    -kernel "$IMG" \
    "$@" \
    -device virtio-gpu-pci,disable-legacy=on,iommu_platform=on,addr=0x11.0
