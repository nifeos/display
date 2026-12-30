//! The compositor's behavior tests: the eight tests that run the compositor program against the
//! compositor crate, booting the pinned nife kernel under QEMU.
//!
//! Name: provisional.
//!
//! # What this is
//!
//! `cargo xtask test --arch <arch>` builds this crate as a bare-metal test image linked with the
//! pinned nife kernel's `system_tests` library, packs the compositor program and its clients into
//! an initial ramdisk, and runs the image under QEMU. The kernel's boot ends by calling
//! [`system_tests_main`], which runs every `#[test_case]` here and exits through the
//! architecture's semihosting or debug-exit path.
//!
//! # Why it is its own workspace
//!
//! The crate pins the nife kernel and its dependencies, and its `[patch]` replaces the compositor
//! crate the kernel names with this tree's `crates/compositor`. Keeping it a workspace of its own
//! keeps the root workspace and the compositor program's checks from resolving nife's dependency
//! graph.
//!
//! # The host's witness
//!
//! The three-clients test paints the real virtio-gpu's scanout, which no process inside the guest
//! can read back. `xtask` connects to QEMU's monitor on `NIFE_GPU_MON`, dumps the scanout and
//! compares it pixel for pixel against `compositor::expected_screen_pixel` while the suite runs.
//!
//! # BUGS
//!
//! - No job replays the six falsification patches under `falsifications/`, so one can stop
//!   applying unnoticed.
//! - The three behavior test jobs in `.github/workflows/ci.yml` are not required checks of `main`.

#![no_std]
#![no_main]
#![allow(missing_docs)]
#![feature(custom_test_frameworks)]
#![test_runner(kernel::system_test_access::testing::runner)]
#![reexport_test_harness_main = "test_main"]

pub use kernel::system_test_access::user::*;
pub use kernel::system_test_access::*;
pub use kernel::*;

// All of it is the suite, and its crates are dev-dependencies, so it exists only under `cargo test`.
#[cfg(test)]
mod compositor_tests;

mod entry;

// The imports the test module reaches through `use super::*;`, as nife's system-test image gives
// them to its own tests.
#[allow(unused_imports)]
use crate::arch::mmu::{self, phys_to_ptr};
#[allow(unused_imports)]
use page_frames::{FRAME_BYTES, PageFrame};
