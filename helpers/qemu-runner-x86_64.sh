#!/bin/sh
# Name: provisional.
#
# QEMU runner for the compositor behavior tests on x86_64: boot the ELF directly through QEMU's
# PVH loader on q35, with VT-d, one virtio-gpu-pci and nothing else. QEMU runs as a child so TERM
# and HUP reach it, and isa-debug-exit's status 3 (the guest's success value 1) becomes 0.

ELF="$1"
shift

if [ -n "${NIFE_INITIAL_RAMDISK:-}" ] && [ ! -f "$NIFE_INITIAL_RAMDISK" ]; then
    echo "qemu-runner-x86_64: NIFE_INITIAL_RAMDISK=$NIFE_INITIAL_RAMDISK does not exist" >&2
    exit 1
fi

set --
if [ -n "${NIFE_INITIAL_RAMDISK:-}" ]; then
    set -- "$@" -initrd "$NIFE_INITIAL_RAMDISK"
fi
if [ -n "${NIFE_GPU_MON:-}" ]; then
    set -- "$@" -monitor "unix:$NIFE_GPU_MON,server,nowait"
fi

set +e
exec 3<&0
qemu-system-x86_64 \
    -machine q35 \
    -cpu max \
    -smp 2 \
    -m 256M \
    -display none \
    -serial stdio \
    -nic none \
    -no-reboot \
    -device isa-debug-exit,iobase=0xf4,iosize=0x04 \
    -device intel-iommu \
    -vga none \
    -device virtio-gpu-pci,disable-legacy=on,iommu_platform=on \
    -kernel "$ELF" \
    "$@" \
    <&3 3<&- &
QEMU=$!
exec 3<&-
trap 'kill -TERM "$QEMU" 2>/dev/null' TERM HUP
wait "$QEMU"
STATUS=$?
if [ "$STATUS" -gt 128 ]; then
    wait "$QEMU" 2>/dev/null
    STATUS=$?
fi
trap - TERM HUP
if [ "$STATUS" -eq 3 ]; then
    exit 0
fi
exit "$STATUS"
