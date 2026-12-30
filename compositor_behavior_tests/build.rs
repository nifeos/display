//! Link the test image with the pinned kernel's linker script for the target architecture.
//!
//! The kernel package's directory arrives in `NIFE_KERNEL_DIR`, set by `xtask`: the kernel is a
//! git dependency, so this crate cannot find its linker script on its own.

fn main() {
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").expect("cargo sets CARGO_CFG_TARGET_ARCH");
    let link_script = match arch.as_str() {
        "aarch64" => "link-aarch64.ld",
        "riscv64" => "link-riscv64.ld",
        "x86_64" => "link-x86_64.ld",
        other => panic!(
            "compositor_behavior_tests has no linker script for target arch {other}: only \
             aarch64, riscv64 and x86_64 are supported"
        ),
    };
    let kernel_dir = std::env::var("NIFE_KERNEL_DIR").unwrap_or_else(|_| {
        panic!(
            "NIFE_KERNEL_DIR is unset: run `cargo xtask test --arch <arch>` so the pinned \
             kernel's package directory is given to this build"
        )
    });
    let script = std::path::Path::new(&kernel_dir).join(link_script);
    println!("cargo::rerun-if-env-changed=NIFE_KERNEL_DIR");
    println!("cargo::rerun-if-changed={}", script.display());
    println!("cargo::rustc-link-arg=-T{}", script.display());
}
