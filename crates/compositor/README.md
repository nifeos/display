# compositor

[![check](https://github.com/nifeos/display/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/nifeos/display/actions/workflows/ci.yml?query=branch%3Amain)
[![proofs](https://github.com/nifeos/display/actions/workflows/proofs.yml/badge.svg?branch=main)](https://github.com/nifeos/display/actions/workflows/proofs.yml?query=branch%3Amain)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](https://github.com/nifeos/display#license)
[![minimum Rust version](https://img.shields.io/badge/rust-1.95%2B-blue.svg)](https://github.com/nifeos/display/blob/main/crates/compositor/Cargo.toml)

The compositor contract's arithmetic: one screen, several mutually distrusting clients, a surface
each. It holds the scene, the clipping and damage math, the composition and the byte that moves
focus, checked on the host and shared by the compositor program, its clients and the checks that
observe them. The requests and the shared pages are `moho_abi::compositor`'s.

It holds no authorization code: every per-client fact lives in per-client memory and the reply
words carry status only. No GPU acceleration, fonts, window management or alpha blending.

## EXAMPLES

```rust
use compositor::{Rect, SCENE, damage_to_screen};

let damage = damage_to_screen(&SCENE[0], Rect::new(4, 5, 9, 7));
assert_eq!(damage, Rect::new(20, 31, 9, 7));
```

## Building and testing

```sh
cargo test
```

## BUGS

- A frame's damage is one bounding box, which costs a few extra pixels of copying and saves keeping
  a region list; that trade is right at this scale and wrong at a desktop's.
- No GPU acceleration, fonts, window management or alpha blending.

## Minimum Rust version

Rust 1.95. Check it with the toolchain pinned to that release:

```sh
rustup toolchain install 1.95 --profile minimal
cargo +1.95 test
```

## License

Licensed under either of the MIT license (`LICENSE-MIT`) or the Apache License, Version 2.0
(`LICENSE-APACHE`), at your option.
