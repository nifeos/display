//! The scanout check: prove the compositor's pixels reached the DEVICE, not only the guest's buffer.
//!
//! The in-guest test proves the framebuffer byte for byte, but the suite runs `-display none` and
//! nothing inside the guest can read QEMU's host-side surface, so a wrong pixel format or scanout
//! rectangle would pass it. QEMU's monitor `screendump FILE` writes a PPM of the scanout even
//! headless, so the runners take a monitor socket (`NIFE_GPU_MON`) and this polls, dumps and
//! compares **while the ordinary test run happens**, with no second boot and no synchronization
//! with the guest. Fail-safe: a picture that never reaches the scanout, or a test that stops
//! running, leaves no dump matching, and that is reported.

use std::path::{Path, PathBuf};
use std::process::Command;

use driver_process_contract::display;

/// Does this PPM hold the screen the compositor composed?
///
/// The check is against `compositor::expected_screen_pixel` with every window of the scene
/// committed, the picture the kernel test predicted and the capture client digested. **This is the
/// check a guest-side digest cannot replace.** Three witnesses inside the guest agree about the
/// framebuffer; only the host can see what the device is actually scanning out, so a wrong pixel
/// format, a wrong scanout rectangle, or a compositor that wrote its picture somewhere other than
/// the scanout would pass all three and fail here.
fn scanout_holds_the_composed_screen(ppm: &[u8]) -> Result<(), String> {
    scanout_matches(ppm, |x, y| {
        compositor::expected_screen_pixel(compositor::SCENE.len(), x, y)
    })
}

/// Compare a `screendump` PPM against a per-pixel definition of what should be on the screen.
///
/// The geometry must match too: a scanout of the wrong size is a `SET_SCANOUT` bug, not a near miss.
///
/// Returns `Err(reason)` rather than a bool so a mismatch says which pixel and what it should have
/// been, since "the screen is wrong" is otherwise the least actionable failure in graphics.
fn scanout_matches(ppm: &[u8], want_pixel: impl Fn(u32, u32) -> u32) -> Result<(), String> {
    // P6 header: "P6\n<w> <h>\n<maxval>\n", then w*h*3 bytes, RGB per pixel.
    let text = String::from_utf8_lossy(&ppm[..ppm.len().min(64)]).to_string();
    let mut fields = text.split_ascii_whitespace();
    if fields.next() != Some("P6") {
        return Err("not a P6 PPM".into());
    }
    let w: u32 = fields
        .next()
        .and_then(|f| f.parse().ok())
        .ok_or("no width")?;
    let h: u32 = fields
        .next()
        .and_then(|f| f.parse().ok())
        .ok_or("no height")?;
    let maxval = fields.next().ok_or("no maxval")?;
    if maxval != "255" {
        return Err(format!("maxval {maxval}, expected 255"));
    }
    if (w, h) != (display::WIDTH, display::HEIGHT) {
        return Err(format!(
            "scanout is {w}x{h}, the surface is {}x{}",
            display::WIDTH,
            display::HEIGHT
        ));
    }
    // The pixel data starts after the fourth whitespace-terminated field. Find it by walking the
    // header rather than assuming a byte offset, because QEMU is free to format the header its way.
    let mut seen = 0;
    let mut i = 0;
    while i < ppm.len() && seen < 4 {
        if ppm[i].is_ascii_whitespace() {
            seen += 1;
            while seen < 4 && i + 1 < ppm.len() && ppm[i + 1].is_ascii_whitespace() {
                i += 1;
            }
        }
        i += 1;
    }
    let pixels = &ppm[i..];
    let want_len = (w * h * 3) as usize;
    if pixels.len() < want_len {
        // A dump caught mid-write. Not a failure, just not usable yet.
        return Err(format!(
            "short by {} bytes (QEMU may still be writing)",
            want_len - pixels.len()
        ));
    }
    for y in 0..h {
        for x in 0..w {
            let o = ((y * w + x) * 3) as usize;
            let want = want_pixel(x, y);
            let (r, g, b) = (
                ((want >> 16) & 0xff) as u8,
                ((want >> 8) & 0xff) as u8,
                (want & 0xff) as u8,
            );
            if (pixels[o], pixels[o + 1], pixels[o + 2]) != (r, g, b) {
                return Err(format!(
                    "pixel ({x},{y}) is rgb({},{},{}), it should be rgb({r},{g},{b})",
                    pixels[o],
                    pixels[o + 1],
                    pixels[o + 2],
                ));
            }
        }
    }
    Ok(())
}

/// **One connection to QEMU's human monitor, which waits for each command's answer.**
///
/// QEMU's monitor socket serves one client with a listen backlog of one, so a second connection
/// made before the first is accepted can be refused. QEMU prints its `(qemu) ` prompt only after a
/// command finishes, `screendump` included, so waiting for it makes each command synchronous and
/// leaves nothing waiting in the backlog.
struct Monitor {
    stream: std::os::unix::net::UnixStream,
}

/// What QEMU's human monitor prints when it is ready for the next command.
const MONITOR_PROMPT: &[u8] = b"(qemu) ";

/// How long one command may take before the connection is treated as dead. A screendump on an
/// idle host answers in milliseconds; this is the bound for a host so loaded that the poll has
/// stopped meaning anything, not a margin anything is expected to approach.
const MONITOR_ANSWER_WITHIN: std::time::Duration = std::time::Duration::from_secs(10);

impl Monitor {
    /// Connect and wait for the greeting's prompt. Fails while the socket is not there yet.
    fn connect(sock: &str) -> std::io::Result<Self> {
        let stream = std::os::unix::net::UnixStream::connect(sock)?;
        stream.set_read_timeout(Some(MONITOR_ANSWER_WITHIN))?;
        stream.set_write_timeout(Some(MONITOR_ANSWER_WITHIN))?;
        let mut monitor = Self { stream };
        monitor.until_prompt()?;
        Ok(monitor)
    }

    /// Run one command and return what it printed, once QEMU has finished it.
    fn command(&mut self, line: &str) -> std::io::Result<String> {
        use std::io::Write;
        self.stream.write_all(format!("{line}\n").as_bytes())?;
        let reply = self.until_prompt()?;
        Ok(monitor_output(&reply))
    }

    /// Dump the scanout into `out`. On `Ok` the file is whole. The old file is removed first, so a
    /// dump that failed can never leave the previous picture behind to be graded as this one.
    fn screendump(&mut self, out: &Path) -> std::io::Result<()> {
        let _ = std::fs::remove_file(out);
        let said = self.command(&format!("screendump {}", out.display()))?;
        if said.is_empty() {
            Ok(())
        } else {
            Err(std::io::Error::other(format!(
                "QEMU refused the screendump: {said}"
            )))
        }
    }

    /// Read until the monitor's prompt. One command is in flight at a time, so nothing follows it.
    fn until_prompt(&mut self) -> std::io::Result<Vec<u8>> {
        use std::io::Read;
        let mut reply = Vec::new();
        let mut chunk = [0u8; 4096];
        while !reply.ends_with(MONITOR_PROMPT) {
            let n = self.stream.read(&mut chunk)?;
            if n == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            reply.extend_from_slice(&chunk[..n]);
        }
        Ok(reply)
    }
}

/// What a command printed, from the bytes the monitor sent between our line and the next prompt.
///
/// The monitor's line editor echoes what we typed, redrawn once per character with terminal escapes,
/// and ends the echo with the first `\r\n`; everything after that, up to the prompt, is the
/// command's own output. A successful `screendump` prints nothing.
fn monitor_output(reply: &[u8]) -> String {
    let text = String::from_utf8_lossy(reply);
    let body = text
        .strip_suffix(std::str::from_utf8(MONITOR_PROMPT).unwrap_or_default())
        .unwrap_or(&text);
    body.split_once("\r\n")
        .map(|(_echo, output)| output.trim_end().to_string())
        .unwrap_or_default()
}

/// The version of the emulator a leg runs, as the red report prints it: `"11.1.2"`, or `"version
/// unreadable"` when the binary cannot be asked.
fn qemu_version(arch: &str) -> String {
    Command::new(format!("qemu-system-{arch}"))
        .arg("--version")
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|text| parse_qemu_version(&text).map(str::to_string))
        .unwrap_or_else(|| "version unreadable".to_string())
}

/// The version field of a `--version` first line: whatever follows the word `version`.
fn parse_qemu_version(version_output: &str) -> Option<&str> {
    let mut fields = version_output.lines().next()?.split_whitespace();
    while let Some(field) = fields.next() {
        if field == "version" {
            return fields.next();
        }
    }
    None
}

/// **The host-side referee for one booted suite**: watches the device's own scanout for the
/// composed picture while the suite runs.
pub(crate) struct ScanoutReferee {
    /// The leg's name: the architecture.
    arch: String,
    sock: String,
    shot: PathBuf,
    composed_shot: PathBuf,
    composed: Option<String>,
    last_composed: Option<String>,
    /// Held across polls rather than reopened for each command. `None` until QEMU is listening,
    /// and again after any error, so the next poll reconnects.
    monitor: Option<Monitor>,
    /// Dumps taken and read, and graded against the composed picture. A red report prints them, so
    /// it says how hard the referee looked rather than leaving that to a rerun.
    dumps: u32,
    graded: u32,
    /// The last thing that went wrong talking to the monitor, for a report with no dumps at all.
    monitor_error: Option<String>,
}

impl ScanoutReferee {
    /// Clear last run's evidence and compute the monitor socket's path.
    ///
    /// **In /tmp on purpose**: a unix socket path must fit in 104 bytes, and a worktree checkout
    /// plus `target/` gets close enough to that limit to break on someone else's machine. The PPM
    /// it dumps goes under `target/`, where path length is free.
    pub(crate) fn new(arch: &str, root: &Path) -> Self {
        let sock = format!("/tmp/display-gpu-{arch}-{}.sock", std::process::id());
        let shot = root.join(format!("target/gpu-scanout-{arch}.ppm"));
        let composed_shot = root.join(format!("target/gpu-compose-{arch}.ppm"));
        let _ = std::fs::remove_file(&sock);
        let _ = std::fs::remove_file(&shot);
        let _ = std::fs::remove_file(&composed_shot);
        Self {
            arch: arch.to_string(),
            sock,
            shot,
            composed_shot,
            composed: None,
            last_composed: None,
            monitor: None,
            dumps: 0,
            graded: 0,
            monitor_error: None,
        }
    }

    /// The unix socket the runner should give QEMU's monitor as `NIFE_GPU_MON`.
    pub(crate) fn socket(&self) -> &str {
        &self.sock
    }

    /// One pass: take a screendump and see whether it is the picture we are waiting for. Call it
    /// on a 100 ms cadence for as long as the suite is running.
    pub(crate) fn poll(&mut self) {
        if self.composed.is_some() {
            return;
        }
        if self.monitor.is_none() {
            self.monitor = Monitor::connect(&self.sock).ok();
        }
        let Some(monitor) = self.monitor.as_mut() else {
            return;
        };
        match monitor.screendump(&self.shot) {
            Ok(()) => {}
            Err(e) => {
                self.monitor_error = Some(e.to_string());
                self.monitor = None;
                return;
            }
        }
        if let Ok(bytes) = std::fs::read(&self.shot) {
            self.dumps += 1;
            self.graded += 1;
            // The picture is transient (the next test on the same device replaces it), so the dump
            // that matched is copied aside: `shot` is overwritten on every poll.
            match scanout_holds_the_composed_screen(&bytes) {
                Ok(()) => {
                    let _ = std::fs::write(&self.composed_shot, &bytes);
                    self.composed = Some(format!("{}", self.composed_shot.display()));
                }
                Err(reason) => self.last_composed = Some(reason),
            }
        }
    }

    /// Say what reached the device's scanout and whether the composed picture did, and remove the
    /// socket. `filtered` is whether the run was under `--test`, whose verdict the caller drops.
    pub(crate) fn report(self, filtered: bool) -> bool {
        let _ = std::fs::remove_file(&self.sock);
        let arch = &self.arch;
        let qemu = qemu_version(arch);
        match &self.composed {
            Some(path) => {
                eprintln!(
                    "scanout check ({arch}): the compositor's {} windows reached the DEVICE's \
                     scanout, verified pixel for pixel against compositor::expected_screen_pixel \
                     ({path})",
                    compositor::SCENE.len(),
                );
                true
            }
            None => {
                let verdict = if filtered {
                    "ADVISORY under --test"
                } else {
                    "FAILED"
                };
                let last = self.why_unmatched();
                eprintln!(
                    "scanout check ({arch}) {verdict} (QEMU {qemu}): QEMU's scanout was never seen \
                     to hold the composed screen. Last mismatch: {last}\n  This check does not \
                     know whether the compositor test ran; the transcript above says. A \
                     compositor's output is exactly what a guest-side digest cannot confirm; this \
                     is the check that can."
                );
                false
            }
        }
    }

    /// The "Last mismatch" a red report prints.
    fn why_unmatched(&self) -> String {
        if self.dumps == 0 {
            let said = self.monitor_error.as_deref().map_or(String::new(), |e| {
                format!("; the monitor's last error: {e}")
            });
            return format!("no screendump was ever taken (did QEMU get a monitor?){said}");
        }
        match &self.last_composed {
            Some(last) => format!(
                "{last} (the last of {} dumps graded against it)",
                self.graded
            ),
            None => format!(
                "{} dumps graded against it, and no mismatch recorded",
                self.graded
            ),
        }
    }
}
