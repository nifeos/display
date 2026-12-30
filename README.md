# display

[![check](https://github.com/nifeos/display/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/nifeos/display/actions/workflows/ci.yml?query=branch%3Amain)
[![proofs](https://github.com/nifeos/display/actions/workflows/proofs.yml/badge.svg?branch=main)](https://github.com/nifeos/display/actions/workflows/proofs.yml?query=branch%3Amain)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](https://github.com/nifeos/display#license)
[![minimum Rust version](https://img.shields.io/badge/rust-1.95%2B-blue.svg)](https://github.com/nifeos/display/blob/main/crates/compositor/Cargo.toml)

The display programs: a compositor that multiplexes one screen among mutually distrusting clients,
and the display and keyboard drivers. `crates/compositor` holds the compositor contract's
arithmetic, `compositor_program` holds the program that serves it, and `crates/compositor/fuzz`
holds the compositor's fuzz workspace. `compositor_behavior_tests` holds the compositor's behavior
tests, and `xtask` builds and runs them under QEMU. The behavior tests run with
`cargo xtask test --arch <arch>`.

The packages are dual licensed `MIT OR Apache-2.0` and publish nothing.
