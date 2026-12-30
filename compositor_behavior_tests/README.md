# compositor_behavior_tests

[![check](https://github.com/nifeos/display/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/nifeos/display/actions/workflows/ci.yml?query=branch%3Amain)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](https://github.com/nifeos/display#license)

The compositor's behavior tests: the eight tests that drive the compositor program and the
compositor crate together, booting the pinned nife kernel under QEMU. The image runs the
compositor program against the window, terminal and GPU-driver programs packed into an initial
ramdisk, and `xtask` checks the scanout from the host through QEMU's monitor.

The crate is its own workspace. It pins the nife kernel and its dependencies, and patches the
compositor crate to this tree's `crates/compositor`, so the kernel, the tests and the falsification
patches see one source. It runs through `cargo xtask test --arch <arch>` from the repository root
for `aarch64`, `riscv64` and `x86_64`.

## EXAMPLES

```sh
cargo xtask test --arch aarch64
```

## Building and testing

```sh
cargo xtask test --arch aarch64
cargo xtask test --arch riscv64
cargo xtask test --arch x86_64
```

## BUGS

- No job replays the six falsification patches under `falsifications/`, so one can stop applying
  unnoticed.
- The three behavior test jobs are not required checks of `main`.
