//! Build orchestration for the compositor's behavior tests: a host program that builds the
//! compositor program and the pinned nife client programs, packs the initial ramdisk, and runs the
//! test image under QEMU while checking the scanout from the host.
//!
//! Name: provisional.
//!
//! # Commands
//!
//!     cargo xtask test --arch <aarch64|riscv64|x86_64> [--test <substring>]
//!
//! `--arch` picks the architecture to build and boot. `--test <substring>` selects tests by
//! substring, as `cargo test <name>` matches, and passes the substring to the kernel as
//! `NIFE_TEST_FILTER`; a filtered run does not paint the scanout, so the host-side scanout check
//! is advisory for it.
//!
//! # Why it is its own workspace
//!
//! The xtask takes `nifefs` and `driver_process_contract`, and builds the pinned nife programs.
//! Keeping it a workspace of its own keeps the root workspace and the compositor program's checks
//! from resolving those dependencies.
//!
//! # What a run does
//!
//! 1. Finds the repository root from `CARGO_MANIFEST_DIR`'s parent.
//! 2. Finds the pinned nife checkout root from `cargo metadata`'s `kernel` package, and checks
//!    that the `[patch]` replaced the git `compositor` with this tree's crate.
//! 3. Builds `compositor_program` in release mode for the target.
//! 4. Builds the nife programs the image carries (`display_terminal`, `gpu_driver` and `window`).
//! 5. Strips the four ELFs with the sysroot's `llvm-objcopy`.
//! 6. Packs them into a nifefs initial ramdisk.
//! 7. Runs `cargo test` for the behavior tests under QEMU while the scanout referee watches
//!    QEMU's monitor, and exits 0 when the child exits 0 and either the scanout matched or
//!    `--test` was given.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

mod scanout;

fn main() -> ExitCode {
    let Some(command) = std::env::args().nth(1) else {
        return usage();
    };
    if command != "test" {
        eprintln!("xtask: unknown command `{command}`");
        return usage();
    }
    let mut arch: Option<String> = None;
    let mut filter: Option<String> = None;
    let mut args = std::env::args().skip(2);
    while let Some(arg) = args.next() {
        if let Some(value) = arg.strip_prefix("--arch=") {
            arch = Some(value.to_string());
        } else if arg == "--arch" {
            let Some(value) = args.next() else {
                eprintln!("xtask: --arch needs a value");
                return usage();
            };
            arch = Some(value);
        } else if let Some(value) = arg.strip_prefix("--test=") {
            filter = Some(value.to_string());
        } else if arg == "--test" {
            let Some(value) = args.next() else {
                eprintln!("xtask: --test needs a value");
                return usage();
            };
            filter = Some(value);
        } else {
            eprintln!("xtask: unknown argument `{arg}`");
            return usage();
        }
    }
    let Some(arch) = arch else {
        eprintln!("xtask: test needs --arch <aarch64|riscv64|x86_64>");
        return usage();
    };
    let triple = match arch.as_str() {
        "aarch64" => "aarch64-unknown-none-softfloat",
        "riscv64" => "riscv64imac-unknown-none-elf",
        "x86_64" => "x86_64-unknown-none",
        other => {
            eprintln!(
                "xtask: --arch {other:?} is not an architecture (aarch64, riscv64 or x86_64)"
            );
            return ExitCode::from(2);
        }
    };
    let root = repository_root();
    if run_test(&root, &arch, triple, filter.as_deref()) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn usage() -> ExitCode {
    eprintln!("usage: cargo xtask test --arch <aarch64|riscv64|x86_64> [--test <substring>]");
    ExitCode::from(2)
}

fn repository_root() -> PathBuf {
    let manifest =
        std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR for xtask");
    Path::new(&manifest)
        .parent()
        .expect("xtask has no parent directory")
        .to_path_buf()
}

fn run_test(root: &Path, arch: &str, triple: &str, filter: Option<&str>) -> bool {
    let Some(nife_root) = pinned_nife_root(root) else {
        return false;
    };
    if !build_compositor_program(root, triple) {
        return false;
    }
    if !build_nife_programs(root, &nife_root, triple) {
        return false;
    }
    let Some(blobs) = strip_programs(root, triple) else {
        return false;
    };
    let Some(ramdisk) = pack_initial_ramdisk(root, arch, &blobs) else {
        return false;
    };

    let mut referee = scanout::ScanoutReferee::new(arch, root);
    let manifest = root.join("compositor_behavior_tests/Cargo.toml");
    let target_dir = root.join("target/compositor_behavior_tests");
    let mut command = Command::new("cargo");
    command
        .args(["test", "--manifest-path"])
        .arg(&manifest)
        .args(["--target", triple, "--target-dir"])
        .arg(&target_dir)
        .arg("--locked")
        .current_dir(root)
        .env("NIFE_INITIAL_RAMDISK", &ramdisk)
        .env("NIFE_KERNEL_DIR", nife_root.join("kernel"))
        .env("NIFE_GPU_MON", referee.socket());
    if let Some(filter) = filter {
        command.env("NIFE_TEST_FILTER", filter);
    } else {
        command.env_remove("NIFE_TEST_FILTER");
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            eprintln!("xtask: failed to run cargo test: {e}");
            return false;
        }
    };
    let child_ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) => {
                referee.poll();
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(e) => {
                eprintln!("xtask: waiting for cargo test failed: {e}");
                let _ = child.kill();
                break false;
            }
        }
    };
    let filtered = filter.is_some();
    let scanout = referee.report(filtered);
    child_ok && (filtered || scanout)
}

/// The repository root from `CARGO_MANIFEST_DIR`'s parent, which is where every cargo command
/// runs so display's pinned toolchain and `.cargo/config.toml` apply.
///
/// `cargo metadata` finds the pinned nife checkout the kernel crate comes from and checks that the
/// `[patch]` in `compositor_behavior_tests/Cargo.toml` replaced the git `compositor` with this
/// tree's `crates/compositor`. Returns the nife checkout root.
fn pinned_nife_root(root: &Path) -> Option<PathBuf> {
    let manifest = root.join("compositor_behavior_tests/Cargo.toml");
    let output = match Command::new("cargo")
        .args(["metadata", "--format-version", "1", "--manifest-path"])
        .arg(&manifest)
        .current_dir(root)
        .output()
    {
        Ok(output) => output,
        Err(e) => {
            eprintln!("xtask: failed to run cargo metadata: {e}");
            return None;
        }
    };
    if !output.status.success() {
        eprintln!(
            "xtask: cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        return None;
    }
    let json = match String::from_utf8(output.stdout) {
        Ok(json) => json,
        Err(_) => {
            eprintln!("xtask: cargo metadata wrote non-UTF-8 output");
            return None;
        }
    };
    let Some(packages) = field_raw(&json, "packages") else {
        eprintln!("xtask: cargo metadata has no packages array");
        return None;
    };
    let mut kernel: Option<PathBuf> = None;
    let mut compositors: Vec<Option<String>> = Vec::new();
    for object in array_objects(packages) {
        let Some(name) = string_field(object, "name") else {
            continue;
        };
        if name == "kernel" {
            let source = string_field(object, "source").unwrap_or_default();
            if !source.contains("https://github.com/nifeos/nife") {
                eprintln!(
                    "xtask: the `kernel` package is not from https://github.com/nifeos/nife \
                     (source: {source:?})"
                );
                return None;
            }
            let Some(manifest_path) = string_field(object, "manifest_path") else {
                eprintln!("xtask: the `kernel` package has no manifest_path");
                return None;
            };
            kernel = Path::new(&manifest_path)
                .parent()
                .and_then(Path::parent)
                .map(Path::to_path_buf);
        } else if name == "compositor" {
            compositors.push(string_field(object, "source"));
        }
    }
    if compositors.len() > 1 {
        eprintln!(
            "xtask: cargo metadata resolves {} `compositor` packages; the [patch] should leave \
             one",
            compositors.len()
        );
        return None;
    }
    match compositors.first() {
        Some(Some(source)) if source.starts_with("git+") => {
            eprintln!(
                "xtask: `compositor` still comes from a git source ({source}); the [patch] did not \
                 take"
            );
            return None;
        }
        Some(_) => {}
        None => {
            eprintln!("xtask: cargo metadata has no `compositor` package");
            return None;
        }
    }
    match kernel {
        Some(nife_root) => Some(nife_root),
        None => {
            eprintln!(
                "xtask: cargo metadata has no `kernel` package from https://github.com/nifeos/nife"
            );
            None
        }
    }
}

fn build_compositor_program(root: &Path, triple: &str) -> bool {
    let manifest = root.join("compositor_program/Cargo.toml");
    let target_dir = root.join("target/compositor_program");
    let status = Command::new("cargo")
        .args(["build", "--manifest-path"])
        .arg(&manifest)
        .args(["--release", "--locked", "--target", triple, "--target-dir"])
        .arg(&target_dir)
        .current_dir(root)
        .status();
    match status {
        Ok(status) if status.success() => true,
        Ok(status) => {
            eprintln!("xtask: building the compositor program failed ({status})");
            false
        }
        Err(e) => {
            eprintln!("xtask: failed to run cargo build for compositor_program: {e}");
            false
        }
    }
}

fn build_nife_programs(root: &Path, nife_root: &Path, triple: &str) -> bool {
    let manifest = nife_root.join("Cargo.toml");
    let target_dir = root.join("target/nife-programs");
    let status = Command::new("cargo")
        .args(["build", "--locked", "--manifest-path"])
        .arg(&manifest)
        .args(["--target", triple, "--target-dir"])
        .arg(&target_dir)
        .args([
            "--package",
            "components",
            "--bin",
            "display_terminal",
            "--bin",
            "gpu_driver",
            "--package",
            "fixtures",
            "--bin",
            "window",
        ])
        .current_dir(root)
        .status();
    match status {
        Ok(status) if status.success() => true,
        Ok(status) => {
            eprintln!("xtask: building the nife programs failed ({status})");
            false
        }
        Err(e) => {
            eprintln!("xtask: failed to run cargo build for the nife programs: {e}");
            false
        }
    }
}

/// Strip the four ELFs with the sysroot's `llvm-objcopy --strip-all` into
/// `<root>/target/stripped/<triple>-<name>`, and return their bytes in archive order.
fn strip_programs(root: &Path, triple: &str) -> Option<Vec<(&'static str, Vec<u8>)>> {
    let objcopy = llvm_tool(root, "llvm-objcopy")?;
    let out_dir = root.join("target/stripped");
    if let Err(e) = std::fs::create_dir_all(&out_dir) {
        eprintln!("xtask: cannot create {}: {e}", out_dir.display());
        return None;
    }
    let sources: [(&'static str, PathBuf); 4] = [
        (
            "compositor",
            root.join(format!(
                "target/compositor_program/{triple}/release/compositor"
            )),
        ),
        (
            "display_terminal",
            root.join(format!(
                "target/nife-programs/{triple}/debug/display_terminal"
            )),
        ),
        (
            "gpu_driver",
            root.join(format!("target/nife-programs/{triple}/debug/gpu_driver")),
        ),
        (
            "window",
            root.join(format!("target/nife-programs/{triple}/debug/window")),
        ),
    ];
    let mut blobs = Vec::with_capacity(sources.len());
    for (name, source) in sources {
        let dst = out_dir.join(format!("{triple}-{name}"));
        let status = Command::new(&objcopy)
            .arg("--strip-all")
            .arg(&source)
            .arg(&dst)
            .status();
        match status {
            Ok(status) if status.success() => {}
            Ok(status) => {
                eprintln!(
                    "xtask: llvm-objcopy failed on {} ({status})",
                    source.display()
                );
                return None;
            }
            Err(e) => {
                eprintln!("xtask: failed to run {objcopy}: {e}");
                return None;
            }
        }
        match std::fs::read(&dst) {
            Ok(bytes) => blobs.push((name, bytes)),
            Err(e) => {
                eprintln!("xtask: cannot read {}: {e}", dst.display());
                return None;
            }
        }
    }
    Some(blobs)
}

/// Pack the stripped programs into `<root>/target/initial-ramdisk-<arch>.img`.
fn pack_initial_ramdisk(root: &Path, arch: &str, blobs: &[(&str, Vec<u8>)]) -> Option<PathBuf> {
    let files: Vec<(&str, &[u8])> = blobs
        .iter()
        .map(|(name, bytes)| (*name, bytes.as_slice()))
        .collect();
    let mut image = vec![0u8; nifefs::image_size(&files)];
    if let Err(error) = nifefs::write_image(&files, &mut image) {
        eprintln!("xtask: packing the initial ramdisk failed: {error}");
        return None;
    }
    let path = root.join(format!("target/initial-ramdisk-{arch}.img"));
    if let Err(e) = std::fs::write(&path, &image) {
        eprintln!("xtask: cannot write {}: {e}", path.display());
        return None;
    }
    Some(path)
}

/// The path of `name` in the pinned toolchain's llvm-tools directory.
fn llvm_tool(root: &Path, name: &str) -> Option<String> {
    let sysroot = capture(root, "rustc", &["--print", "sysroot"])?;
    let verbose = capture(root, "rustc", &["-vV"])?;
    let host = verbose
        .lines()
        .find_map(|line| line.strip_prefix("host: "))?
        .trim();
    let path = format!("{}/lib/rustlib/{host}/bin/{name}", sysroot.trim());
    if Path::new(&path).exists() {
        Some(path)
    } else {
        eprintln!(
            "xtask: cannot find {name} at {path}; the llvm-tools rustup component provides it"
        );
        None
    }
}

fn capture(root: &Path, program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program)
        .args(args)
        .current_dir(root)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

/// The raw JSON value of a top-level `key` in the JSON object `object`, including its quotes for a
/// string and its brackets for an array or object.
fn field_raw<'a>(object: &'a str, want: &str) -> Option<&'a str> {
    let bytes = object.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] != b'{' {
        i += 1;
    }
    i += 1;
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'}' {
            return None;
        }
        if bytes[i] != b'"' {
            return None;
        }
        let (key, next) = json_string(object, i)?;
        i = next;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) != Some(&b':') {
            return None;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        let end = skip_value(bytes, i);
        if key == want {
            return Some(&object[start..end]);
        }
        i = end;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) == Some(&b',') {
            i += 1;
        } else if bytes.get(i) == Some(&b'}') {
            return None;
        }
    }
}

/// A top-level string field of `object`, or `None` when it is null or absent.
fn string_field(object: &str, want: &str) -> Option<String> {
    let raw = field_raw(object, want)?;
    if !raw.starts_with('"') {
        return None;
    }
    json_string(raw, 0).map(|(value, _)| value)
}

/// The objects in a JSON array such as `"packages": [...]`.
fn array_objects(raw: &str) -> Vec<&str> {
    let bytes = raw.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() && bytes[i] != b'[' {
        i += 1;
    }
    i += 1;
    loop {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b']' {
            break;
        }
        let end = skip_value(bytes, i);
        out.push(&raw[i..end]);
        i = end;
    }
    out
}

/// Skip one JSON value starting at `i` and return the index just past it.
fn skip_value(bytes: &[u8], mut i: usize) -> usize {
    if i >= bytes.len() {
        return i;
    }
    match bytes[i] {
        b'"' => json_skip_string(bytes, i),
        b'{' | b'[' => {
            let mut depth = 0usize;
            while i < bytes.len() {
                match bytes[i] {
                    b'"' => {
                        i = json_skip_string(bytes, i);
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        i += 1;
                        if depth == 0 {
                            return i;
                        }
                        continue;
                    }
                    _ => {}
                }
                i += 1;
            }
            i
        }
        _ => {
            while i < bytes.len()
                && !matches!(bytes[i], b',' | b'}' | b']' | b' ' | b'\n' | b'\r' | b'\t')
            {
                i += 1;
            }
            i
        }
    }
}

/// The index just past the JSON string starting at `i`.
fn json_skip_string(bytes: &[u8], mut i: usize) -> usize {
    i += 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    i
}

/// Parse the JSON string starting at `i` (which must be a `"`) into its value and the index just
/// past it.
fn json_string(text: &str, start: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut out: Vec<u8> = Vec::new();
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => return String::from_utf8(out).ok().map(|value| (value, i + 1)),
            b'\\' => {
                i += 1;
                let c = *bytes.get(i)?;
                match c {
                    b'"' => out.push(b'"'),
                    b'\\' => out.push(b'\\'),
                    b'/' => out.push(b'/'),
                    b'b' => out.push(0x08),
                    b'f' => out.push(0x0c),
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'u' => {
                        let hex = std::str::from_utf8(bytes.get(i + 1..i + 5)?).ok()?;
                        let code = u32::from_str_radix(hex, 16).ok()?;
                        let ch = char::from_u32(code)?;
                        let mut buf = [0u8; 4];
                        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                        i += 4;
                    }
                    _ => return None,
                }
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    None
}
