# compositor_program

[![check](https://github.com/nifeos/display/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/nifeos/display/actions/workflows/ci.yml?query=branch%3Amain)
[![proofs](https://github.com/nifeos/display/actions/workflows/proofs.yml/badge.svg?branch=main)](https://github.com/nifeos/display/actions/workflows/proofs.yml?query=branch%3Amain)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](https://github.com/nifeos/display#license)
[![minimum Rust version](https://img.shields.io/badge/rust-1.95%2B-blue.svg)](https://github.com/nifeos/display/blob/main/compositor_program/Cargo.toml)

The compositor program: one screen multiplexed among mutually distrusting clients. It holds a
doorbell every client rings, one input notification per focusable client, and the client surfaces
and control pages it reads without trusting anything in them. Its arithmetic is the `compositor`
crate.

## EXAMPLES

```sh
cargo build --bin compositor --release --target aarch64-unknown-none-softfloat
```

## Building and testing

The binary builds for the bare-metal targets. The host build compiles the program through the host
linker.

```sh
cargo build --bin compositor
cargo test
```

## BUGS

- A display driver that never answers stops the compositor, and a flush the display refuses is a
  refused `COMMIT`.
- A byte delivered to a client whose input ring is full is dropped rather than queued.
- No GPU acceleration, fonts, window management or alpha blending.

## Minimum Rust version

Rust 1.95. Check it with the toolchain pinned to that release:

```sh
rustup toolchain install 1.95 --profile minimal
cargo +1.95 build --bin compositor --target aarch64-unknown-none-softfloat
```

## License

Licensed under either of the MIT license (`LICENSE-MIT`) or the Apache License, Version 2.0
(`LICENSE-APACHE`), at your option.
