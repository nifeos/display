use core::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use compositor::{Rect, SCENE, status};
use compositor_service::{ROLE_CAPTURE, ROLE_LIE_DAMAGE, ROLE_SMALL_DAMAGE, ROLE_VICTIM, Wiring};
use driver_process_contract::display;
use memory_address_kinds::PhysicalMemoryAddress;
use moho_abi::compositor::{self as interface, Operation, bare, control_page, refusal};
use moho_abi::graphics::{self, Dimensions, Rectangle, Request};
use moho_abi::served_versions::ServedVersions;
use moho_abi::service_error::Code;

use super::*;
use crate::arch::exceptions::USER_FAULTS;
use crate::sched;

/// What the last flush asked for, and how many there have been. Written by the display stand-in
/// below; reset by each call to [`kernel_display`]. The compositors left behind by earlier tests are
/// parked in `RECEIVE` and flush nothing, so this is not shared state in any live sense.
static LAST_FLUSH: AtomicU64 = AtomicU64::new(u64::MAX);
static FLUSH_COUNT: AtomicUsize = AtomicUsize::new(0);
/// How many of the next flushes the display stand-in refuses, and does not count in `LAST_FLUSH`
/// or `FLUSH_COUNT`. Reset to 0 by [`kernel_display`].
static REFUSE_FLUSHES: AtomicU32 = AtomicU32::new(0);

/// **A display the kernel serves itself**: the rung-one contract (`DIMENSIONS`, `FLUSH`) over frames
/// the kernel allocated, with no device behind it. Returns `(display endpoint, screen frames,
/// region)`. The version query and an undefined operation are refused as an unknown operation, and a
/// malformed request is refused with the code `Request::decode` gives.
///
/// Here the flush *is* the observation, so a compositor that repainted the screen every frame
/// fails a test rather than merely being slow. The screen and the endpoint both come out of
/// `region`, which the test reclaims last ([`retire_kernel_display`]): that revokes every
/// capability and mapping of the screen (§13 (capability revocation and untyped reclamation)), so
/// the compositor left parked loses it, and it ends the stand-in, whose receive comes back aborted.
pub(super) fn kernel_display() -> (sched::RendezvousId, PhysicalMemoryAddress, u64) {
    let frames = display::SURFACE_PAGE_FRAMES as u64;
    let region = crate::memory_region::create(frames + 1)
        .expect("no contiguous screen frames for the compositor");
    let (screen, _) =
        crate::memory_region::retype_run(region, frames).expect("no screen run in its region");
    LAST_FLUSH.store(u64::MAX, Ordering::SeqCst);
    FLUSH_COUNT.store(0, Ordering::SeqCst);
    REFUSE_FLUSHES.store(0, Ordering::SeqCst);

    let ep = sched::create_rendezvous_from(region).expect("no display rendezvous");
    sched::spawn(move || {
        loop {
            let m = sched::inter_process_communication_receive_capability(ep);
            if sched::take_ipc_aborted() {
                return; // `retire_kernel_display` reclaimed the endpoint: this display is gone
            }
            let slot = m[1];
            let crate::capability_object::Object::Reply(..) = *sched::current_capability(slot)
                .expect("the display stand-in got no reply capability")
                .object()
            else {
                panic!("the display stand-in was sent something that was not a CALL");
            };
            let reply: (u64, u64) = match Request::decode(m[0], m[2]) {
                Ok(Request::Flush { rectangle, .. }) => {
                    if REFUSE_FLUSHES
                        .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                        .is_ok()
                    {
                        graphics::refusal(Code::InputOutputError)
                    } else {
                        LAST_FLUSH.store(rectangle.bits(), Ordering::SeqCst);
                        FLUSH_COUNT.fetch_add(1, Ordering::SeqCst);
                        (0, 0)
                    }
                }
                Ok(Request::Dimensions) => display_dimensions().words(),
                Ok(_) => graphics::refusal(Code::UnknownOperation),
                Err(error) => graphics::refusal(error.code()),
            };
            sched::ipc_reply(slot, [reply.0, reply.1]).expect("consume the one-shot reply");
        }
    })
    .expect("could not spawn the display stand-in");
    (ep, screen, region)
}

/// The size both display stand-ins answer the size query with: the framebuffer contract's.
///
/// Name: provisional.
pub(super) fn display_dimensions() -> Dimensions {
    Dimensions::new(display::WIDTH, display::HEIGHT)
        .expect("the framebuffer's size is one the interface carries")
}

/// Give back what [`kernel_display`] took: the screen, unmapped from everyone first, and the
/// endpoint, which ends the stand-in. Last in a test, once nothing it asserts reads the screen.
pub(super) fn retire_kernel_display(region: u64) {
    sched::reclaim_region(region).expect("the kernel display's region did not come back");
}

/// Wait for the compositor's one status message, and check it.
fn wait_for_compositor(w: &Wiring) {
    let [tag, windows, focus, ..] = sched::ipc_receive(w.report);
    assert_eq!(
        tag,
        status::COMP_UP,
        "the compositor did not come up (it reported {tag:#x}; a 0xDEAD_.. word's low byte names \
         the step, see nifeos/display:compositor_program/src/main.rs)",
    );
    assert_eq!(windows, w.n as u64, "the compositor wired the wrong scene");
    assert_eq!(focus, 0, "focus should start on the bottom window");
}

/// Wait until client `i` has taken every byte in its input ring. A terminal serves nothing else
/// between taking its bytes and presenting that frame, so a `print` after this follows the keys.
fn wait_until_input_is_taken(w: &Wiring, i: usize) {
    let taken = wait_for(|| {
        let (consumed, produced) = w.input_counts(i);
        consumed == produced
    });
    assert!(
        taken,
        "client {i} never took its input: the (consumed, produced) counts are {:?}",
        w.input_counts(i),
    );
}

/// Take a `CALL` a client parked on its report endpoint: `(the reply slot, its word)`.
fn take_call(ep: sched::RendezvousId, want: u64) -> (u64, u64) {
    let m = sched::inter_process_communication_receive_capability(ep);
    assert_eq!(
        m[0], want,
        "a client reported {:#x} where {want:#x} was expected (a 0xDEAD_.. word's low byte names \
         the step, see fixtures/src/window.rs)",
        m[0],
    );
    let crate::capability_object::Object::Reply(..) = *sched::current_capability(m[1])
        .expect("a client's report was not a CALL")
        .object()
    else {
        panic!("a client's report carried no reply capability");
    };
    (m[1], m[2])
}

fn release(slot: u64) {
    sched::ipc_reply(slot, [0, 0]).expect("consume the one-shot reply");
}

/// Take client `i`'s "painted and committed" report and check the digest against the pattern the
/// contract says that window holds. Every honest client sends exactly one of these, so a test that
/// spawns a client owes it a receive: a rendezvous SEND nobody takes leaves the client parked.
fn expect_painted(w: &Wiring, i: usize) {
    let [tag, digest, id, ..] = sched::ipc_receive(w.client_report[i]);
    assert_eq!(
        tag,
        status::WIN_PAINTED,
        "window {i} reported {tag:#x} instead of painting (a 0xDEAD_.. word's low byte names the \
         step, see fixtures/src/window.rs)",
    );
    assert_eq!(
        digest,
        compositor::expected_window_checksum(i),
        "window {i} did not paint its own window's pattern into its own surface",
    );
    assert_eq!(
        id, i as u64,
        "window {i} was told it was window {id}: the compositor published the wrong control page",
    );
}

/// The whole screen equals the picture `compositor` says `committed` windows produce. The kernel's own
/// witness, computed from the contract and read through the direct map, so no process is grading its
/// own homework.
fn assert_screen_is(w: &Wiring, committed: usize) {
    for y in 0..compositor::SCREEN_H {
        for x in 0..compositor::SCREEN_W {
            let got = w.screen_pixel(x, y);
            let want = compositor::expected_screen_pixel(committed, x, y);
            assert_eq!(
                got, want,
                "the composed screen is wrong at ({x},{y}): {got:#010x}, expected {want:#010x} \
                 with {committed} windows committed",
            );
        }
    }
}

/// Receive the next report on `ep`, but bounded: a client whose `CALL` the compositor never answers
/// leaves its next report unsent, and an unbounded `ipc_receive` there is a 60 second watchdog and a
/// diagnostic that says nothing about a compositor.
fn receive_within_bound(ep: sched::RendezvousId, what: &str) -> [u64; 5] {
    let arrived = (0..5).any(|_| wait_for(|| sched::rendezvous_waiting_senders(ep) > 0));
    assert!(arrived, "{what}");
    sched::ipc_receive(ep)
}

/// Spawn a victim in window 1 and park it, then let a liar in window 0 commit every rectangle in the
/// fixture's table of lies. Returns the wiring, the victim's `(caller, slot)` and its surface digest
/// and control page as the kernel saw them **before** the liar ran, and the kernel display's region
/// for the test to retire. Panics, naming the compositor, if the liar's commits stop being
/// answered.
fn lie_to_the_compositor() -> (
    Wiring,
    u64,
    u64,
    [u32; compositor_service::CONTROL_WORDS],
    u64,
) {
    const LIAR: usize = 0;
    const VICTIM: usize = 1;

    let (display, screen, display_region) = kernel_display();
    let w = compositor_service::start(2, 0, display, screen);
    wait_for_compositor(&w);

    w.spawn_client(VICTIM, ROLE_VICTIM);
    let (victim_slot, reported) = take_call(w.client_report[VICTIM], status::WIN_PAINTED);
    assert_eq!(reported, compositor::expected_window_checksum(VICTIM));
    let digest = w.client_surface_digest(VICTIM);
    let ctl = w.client_control_words(VICTIM);

    w.spawn_client(LIAR, ROLE_LIE_DAMAGE);
    expect_painted(&w, LIAR);
    let [tag, lies, ..] = receive_within_bound(
        w.client_report[LIAR],
        "the compositor stopped answering a client that committed a rectangle with extreme \
         coordinates: one client took the one doorbell every client shares down with it",
    );
    assert_eq!(
        tag,
        status::WIN_LIED,
        "the liar reported {tag:#x} instead of finishing its lies: 0xdead000000000004 is a commit \
         the compositor answered with an error, which is what a compositor that panicked on a \
         client's rectangle leaves behind (any other 0xDEAD_.. word's low byte names the step, see \
         fixtures/src/window.rs)",
    );
    assert_eq!(lies, 9, "the liar did not commit its whole table");
    (w, victim_slot, digest, ctl, display_region)
}

/// **Part 3 of claim 25: nothing a client writes in its own control page changes a neighbour's.**
///
/// A client's damage rectangle, the one untrusted input the compositor reads, is set to nine lies,
/// with no fault to wait behind, and the **victim's surface and whole control page** are compared
/// before and after, by the kernel and by the victim. The compositor writes every client's control
/// page (the outcome and the acknowledged word), so the claim is that the *address* it writes never depends on what a
/// client said; the control page is where a confused deputy would aim.
///
/// Falsification: replayable `compositor_behavior_tests/falsifications/user.compositor_tests.a_lying_damage_rectangle_changes_nothing_of_its_neighbors.patch`
#[test_case]
fn a_lying_damage_rectangle_changes_nothing_of_its_neighbors() {
    const VICTIM: usize = 1;
    let (w, victim_slot, digest, ctl, display_region) = lie_to_the_compositor();

    assert_eq!(
        w.client_surface_digest(VICTIM),
        digest,
        "a neighbour's lying rectangle changed the victim's pixels",
    );
    assert_eq!(
        w.client_control_words(VICTIM),
        ctl,
        "a neighbour's lying rectangle changed the victim's control page (the compositor wrote \
         into a client it was not answering)",
    );
    release(victim_slot);
    let [tag, after, was, ..] = sched::ipc_receive(w.client_report[VICTIM]);
    assert_eq!(tag, status::WIN_INTACT);
    assert_eq!(was, digest);
    assert_eq!(
        after, digest,
        "the victim's own read-back of its surface changed"
    );
    retire_kernel_display(display_region);
}

/// **Part 3, the other half: a lying rectangle neither stops the compositor nor repaints the screen
/// wrong.**
///
/// The same nine lies, now watched from the screen. Every `CALL` is answered (the liar reports only
/// after the ninth), and the composed screen is exactly the picture the contract gives two committed
/// windows, so a rectangle cannot deface a neighbour's region or the background. The first lie,
/// `x = i32::MAX, w = 1`, overflows an unchecked `Rect::right`, and a compositor that panics on it
/// wedges every client behind the shared doorbell.
///
/// Falsification: replayable `compositor_behavior_tests/falsifications/user.compositor_tests.a_lying_damage_rectangle_cannot_stop_the_compositor_or_misdraw_the_screen.patch`
#[test_case]
fn a_lying_damage_rectangle_cannot_stop_the_compositor_or_misdraw_the_screen() {
    let (w, victim_slot, _, _, display_region) = lie_to_the_compositor();
    assert_screen_is(&w, 2);
    release(victim_slot);
    retire_kernel_display(display_region);
}

/// **A one-window redraw costs one rectangle, not a screen.**
///
/// It observes what was flushed and what was left alone, not time, which under TCG means nothing.
/// The kernel plays the display, so the flush rectangle is compared against
/// `compositor::damage_to_screen` and one commit must be one flush; and between frames the kernel
/// **poisons every screen pixel outside** the expected rectangle, which a full repaint would erase.
/// It also pins startup: the first paint is the background over the whole screen, once, because no
/// client has committed yet.
#[test_case]
fn a_one_window_redraw_costs_one_rectangle_and_not_the_screen() {
    const POISON: u32 = 0xDEAD_BEEF;

    let (display, screen, display_region) = kernel_display();
    let w = compositor_service::start(2, 0, display, screen);
    wait_for_compositor(&w);

    assert_eq!(
        FLUSH_COUNT.load(Ordering::SeqCst),
        1,
        "the compositor's startup should be exactly one flush",
    );
    assert_eq!(
        LAST_FLUSH.load(Ordering::SeqCst),
        Rectangle::new(0, 0, compositor::SCREEN_W, compositor::SCREEN_H)
            .expect("the screen is a rectangle the interface carries")
            .bits(),
        "the startup flush should be the whole screen",
    );
    assert_screen_is(&w, 0);

    // Window 0 paints, commits, reports, and then parks in a CALL waiting for permission to send
    // its second frame; window 1 paints and commits once.
    w.spawn_client(0, ROLE_SMALL_DAMAGE);
    expect_painted(&w, 0);
    let (slot0, d0) = take_call(w.client_report[0], status::WIN_PAINTED);
    assert_eq!(d0, compositor::expected_window_checksum(0));
    w.spawn_client(1, 0);
    expect_painted(&w, 1);
    assert_screen_is(&w, 2);

    // Poison everything the coming commit must not touch.
    let want = compositor::damage_to_screen(&SCENE[0], compositor::SMALL_DAMAGE);
    assert!(
        !want.is_empty() && want.area() * 20 < Rect::screen().area(),
        "the damage rectangle under test is not small: {want:?}",
    );
    for y in 0..compositor::SCREEN_H {
        for x in 0..compositor::SCREEN_W {
            if !want.contains(x as i32, y as i32) {
                w.poison_screen_pixel(x, y, POISON);
            }
        }
    }

    let flushes = FLUSH_COUNT.load(Ordering::SeqCst);
    release(slot0);
    let [tag, _, seq, ..] = sched::ipc_receive(w.client_report[0]);
    assert_eq!(tag, status::WIN_PAINTED, "the second commit never happened");
    assert_eq!(
        seq, 2,
        "the second commit should be the client's second sequence"
    );

    assert_eq!(
        FLUSH_COUNT.load(Ordering::SeqCst),
        flushes + 1,
        "one commit must be one flush",
    );
    let flushed = Rectangle::from_bits(LAST_FLUSH.load(Ordering::SeqCst))
        .expect("the last flush was not a rectangle");
    assert_eq!(
        (flushed.x(), flushed.y(), flushed.width(), flushed.height()),
        (want.x as u32, want.y as u32, want.w, want.h),
        "the flush was not the client's damage placed on the screen",
    );

    for y in 0..compositor::SCREEN_H {
        for x in 0..compositor::SCREEN_W {
            let got = w.screen_pixel(x, y);
            if want.contains(x as i32, y as i32) {
                assert_eq!(
                    got,
                    compositor::expected_screen_pixel(2, x, y),
                    "inside the damage, ({x},{y}) was not recomposited",
                );
            } else {
                assert_eq!(
                    got, POISON,
                    "outside the damage, ({x},{y}) was overwritten: the compositor repainted more \
                     than it was asked to",
                );
            }
        }
    }
    retire_kernel_display(display_region);
}

/// **A flush the display refuses is a refused `COMMIT`, and the next `COMMIT` shows the frame.**
///
/// The acknowledged word tells a client that its pixels are on the screen, so a refused flush must
/// leave it and the outcome as they were. The kernel plays client 0, whose program would exit on a
/// refusal, and publishes a rectangle one pixel too wide, so that the outcome the second `COMMIT`
/// writes differs from the one the compositor published.
///
/// Falsification: replayable `compositor_behavior_tests/falsifications/user.compositor_tests.a_refused_flush_acknowledges_nothing_and_the_next_commit_shows_it.patch`
#[test_case]
fn a_refused_flush_acknowledges_nothing_and_the_next_commit_shows_it() {
    let (display, screen, display_region) = kernel_display();
    let w = compositor_service::start(1, 0, display, screen);
    wait_for_compositor(&w);

    let commit = bare(Operation::COMMIT).expect("an operation that takes no operand");
    let answered = || {
        let words = w.client_control_words(0);
        (
            words[control_page::ACKNOWLEDGED_OFFSET_BYTES / 4],
            words[control_page::OUTCOME_OFFSET_BYTES / 4],
        )
    };
    w.publish_commit(0, 1, (0, 0, SCENE[0].w + 1, SCENE[0].h));
    let flushes = FLUSH_COUNT.load(Ordering::SeqCst);
    REFUSE_FLUSHES.store(1, Ordering::SeqCst);

    assert_eq!(
        w.ring_doorbell(commit, 0),
        refusal(Code::InputOutputError),
        "the reply to a commit whose flush the display refused",
    );
    assert_eq!(
        answered(),
        (0, control_page::DAMAGE_WHOLE),
        "a refused flush changed the client's acknowledged or outcome word",
    );

    assert_eq!(
        w.ring_doorbell(commit, 0),
        (0, 0),
        "the reply to the commit after a refused flush",
    );
    assert_eq!(
        answered(),
        (1, control_page::DAMAGE_CLIPPED),
        "the frame the display had refused was not acknowledged by the next commit",
    );
    assert_eq!(
        FLUSH_COUNT.load(Ordering::SeqCst),
        flushes + 1,
        "the commit after a refused flush must be exactly one flush more",
    );
    let flushed = Rectangle::from_bits(LAST_FLUSH.load(Ordering::SeqCst))
        .expect("the last flush was not a rectangle");
    let want = SCENE[0].rect();
    assert_eq!(
        (flushed.x(), flushed.y(), flushed.width(), flushed.height()),
        (want.x as u32, want.y as u32, want.w, want.h),
        "the flush was not the window's rectangle",
    );
    retire_kernel_display(display_region);
}

/// **A key that waits while a terminal prints is delivered, and both are answered** (#5233).
///
/// The key is put in the source ring and nothing rings, so the terminal's own `COMMIT`, sent while
/// it prints, is what makes the compositor find it. A compositor that called the terminal there
/// would wait on a process that waits on the compositor. The whole screen is then compared with an
/// engine fed the first line, the key and the second line.
///
/// Falsification: replayable `compositor_behavior_tests/falsifications/user.compositor_tests.a_key_waiting_while_a_terminal_prints_is_delivered_and_both_are_answered.patch`
#[test_case]
fn a_key_waiting_while_a_terminal_prints_is_delivered_and_both_are_answered() {
    const FIRST: &[u8] = b"first\r\n";
    const KEY: &[u8] = b"k";
    const SECOND: &[u8] = b"\r\nsecond";

    let (display, screen, display_region) = kernel_display();
    let mut w = compositor_service::start(1, 1, display, screen);
    wait_for_compositor(&w);

    let terminal = w.spawn_terminal(0);
    let [tag, dims, ..] = sched::ipc_receive(w.client_report[0]);
    assert_eq!(tag, video_terminal::status::TERM_UP);

    // A `static` for the reason the focus test gives.
    static mut TERM: video_terminal::Vt = video_terminal::Vt::new(1, 1);
    let term_ptr = &raw mut TERM;
    // SAFETY: test cases run one at a time and nothing else can name `TERM`.
    let term: &mut video_terminal::Vt = unsafe { &mut *term_ptr };
    term.reset_to((dims & 0xffff_ffff) as u32, (dims >> 32) as u32);

    w.put_typed(KEY);
    terminal.print(FIRST);
    wait_until_input_is_taken(&w, 0);
    terminal.print(SECOND);

    term.feed(FIRST);
    term.feed(KEY);
    term.feed(SECOND);
    for y in 0..compositor::SCREEN_H {
        for x in 0..compositor::SCREEN_W {
            let got = w.screen_pixel(x, y);
            let want =
                compositor::expected_screen_pixel_with(1, x, y, |_, sx, sy| term.pixel(sx, sy));
            assert_eq!(
                got, want,
                "the composed screen is wrong at ({x},{y}): {got:#010x}, expected {want:#010x}",
            );
        }
    }
    retire_kernel_display(display_region);
}

/// **A client that never takes its input does not stop the compositor.**
///
/// The client paints and never reads its ring. Both `type_bytes` calls return, and the ring holds
/// the first 256 bytes: the newest 44 were dropped.
///
/// Falsification: replayable `compositor_behavior_tests/falsifications/user.compositor_tests.a_client_that_never_takes_its_input_does_not_stop_the_compositor.patch`
#[test_case]
fn a_client_that_never_takes_its_input_does_not_stop_the_compositor() {
    let (display, screen, display_region) = kernel_display();
    let mut w = compositor_service::start(1, 1, display, screen);
    wait_for_compositor(&w);

    w.spawn_client(0, 0);
    expect_painted(&w, 0);

    w.type_bytes(&[b'x'; 200]);
    w.type_bytes(&[b'y'; 100]);
    assert_eq!(
        w.input_counts(0),
        (0, 256),
        "(consumed, produced): a full ring must drop the new byte, not overwrite an unread one",
    );
    retire_kernel_display(display_region);
}

/// **The doorbell answers its version and refuses what it does not define** (#5220).
///
/// The kernel rings with words no client's code builds, so each refusal is the compositor's own.
///
/// Falsification: replayable `compositor_behavior_tests/falsifications/user.compositor_tests.the_doorbell_answers_its_version_and_refuses_what_it_does_not_define.patch`
#[test_case]
fn the_doorbell_answers_its_version_and_refuses_what_it_does_not_define() {
    let (display, screen, display_region) = kernel_display();
    let w = compositor_service::start(1, 1, display, screen);
    wait_for_compositor(&w);

    let word =
        |operation| bare(operation).expect("an operation of the interface that takes no operand");
    let commit = word(Operation::COMMIT);
    let served = ServedVersions::current_only(interface::VERSION).word();
    for (word_0, word_1, want) in [
        (word(Operation::VERSION_QUERY), 0, (served, 0)),
        (word(Operation::HELLO), 0, (0, 0)),
        (3 << 56, 0, refusal(Code::UnknownOperation)),
        (commit | 5, 0, refusal(Code::InvalidInput)),
        (commit, 5, refusal(Code::InvalidInput)),
        (commit, 0, (0, 0)),
    ] {
        assert_eq!(
            w.ring_doorbell(word_0, word_1),
            want,
            "the reply to ({word_0:#x}, {word_1:#x})",
        );
    }
    retire_kernel_display(display_region);
}

/// **Three clients' surfaces become one screen, and the host confirms it.**
///
/// A real virtio-gpu under rung one's unchanged driver, and four witnesses, because one digest of a
/// compositor's output cannot be trusted: the driver (its one report is the startup frame, so an
/// empty screen is a defined picture), the kernel (every scanout pixel against
/// `compositor::expected_screen_pixel`), a capture client holding a read-only mapping of the
/// screen, and the host's `screendump` through QEMU's monitor, which
/// `cargo xtask test --arch <arch>` runs because under `-display none` only it sees the device's
/// own surface. The capture client enumerates windows from the published page and faults writing
/// the screen. See
/// nifeos/record:notes/system-test-modules/compositor-tests.md.
#[test_case]
fn three_clients_compose_into_one_scanout_and_the_host_sees_it() {
    // **A missing GPU is not always the build-order mistake this test exists to catch.** On the
    // `virt` boards (aarch64, riscv64) and on x86_64's PVH runner a real virtio-gpu-pci function
    // is always wired into the test runner, so `start_driver` returning `None` there really is a
    // build-order bug: PCI is enumerated and the device is simply not on the bus. The one boot
    // without a GPU is x86_64 under OVMF (`helpers/qemu-uefi-x86_64.sh` attaches none), so `None`
    // there is an honest, expected gap rather than a bug. Skipping either way keeps the one thing
    // this test cannot tell apart from a hardware absence out of its own hands.
    let gpu_driver = program("gpu_driver").expect("no gpu_driver program in the initial ramdisk");
    let Some((driver_report, display, screen)) = display_service::start_driver(gpu_driver) else {
        crate::testing::skip!(
            "no virtio-gpu-pci function on the bus: either this kernel enumerated no PCI at all, \
             or (x86_64 under OVMF) the firmware runner attaches no GPU; see \
             nifeos/record:design/roadmap/0420-the-rest-of-the-x86-64-fixture-set.md"
        );
    };
    assert!(
        crate::iommu::is_active(),
        "a virtio-gpu is present but the IOMMU is not active: the GPU's pixel reads are \
         unconfined (nifeos/record:notes/framebuffer-contract.md)",
    );
    let [tag, geometry, ..] = sched::ipc_receive(driver_report);
    assert_eq!(
        tag,
        display::status::UP,
        "the GPU driver did not come up (it reported {tag:#x})",
    );
    assert_eq!(
        geometry,
        display::WIDTH as u64 | ((display::HEIGHT as u64) << 32),
    );

    let w = compositor_service::start(3, 0, display, screen);
    wait_for_compositor(&w);

    // The driver's own account of the compositor's first frame. Taken here and not later because
    // this is a rendezvous SEND: the driver is parked in it, and a test that spawned clients first
    // would deadlock the driver against the compositor's next flush.
    let [tag, driver_digest, pixels, ..] = sched::ipc_receive(driver_report);
    assert_eq!(tag, display::status::FLUSHED, "the driver served no flush");
    assert_eq!(pixels, display::PIXELS as u64);
    assert_eq!(
        driver_digest,
        compositor::expected_screen_checksum(0),
        "the frames the device read for the compositor's first flush are not the background: an \
         empty screen must be a defined picture",
    );

    // In order, so that the capture client below is looking at a finished screen.
    for i in 0..2 {
        w.spawn_client(i, 0);
        expect_painted(&w, i);
    }

    let faults = USER_FAULTS.load(Ordering::Relaxed);
    w.spawn_client(2, ROLE_CAPTURE);
    expect_painted(&w, 2);

    // The screenshot, taken through a read-only mapping by a process that holds one.
    let [tag, shot, listed, ..] = sched::ipc_receive(w.client_report[2]);
    assert_eq!(
        tag,
        status::WIN_CAPTURED,
        "the capture client reported nothing"
    );
    assert_eq!(
        shot,
        compositor::expected_screen_checksum(3),
        "a client holding the screen's read-only mapping digested a different screen than the \
         kernel computed from the contract",
    );
    assert_eq!(
        listed,
        3u64 << 32,
        "the window list it enumerated does not say three windows with focus on the first",
    );

    // The kernel's own witness, pixel for pixel.
    assert_screen_is(&w, 3);

    // The other half of a read-only grant: it cannot deface what it may read.
    let [tag, va, which, ..] = sched::ipc_receive(w.client_report[2]);
    assert_eq!(tag, status::WIN_PROBING);
    assert_eq!(which, 1, "the capture client skipped its write probe");
    assert!(
        wait_for(|| USER_FAULTS.load(Ordering::Relaxed) > faults),
        "a client wrote to the screen through a read-only mapping at {va:#x} and was NOT stopped",
    );
    assert_eq!(
        sched::rendezvous_waiting_senders(w.client_report[2]),
        0,
        "the capture client survived writing to the screen (WIN_ESCAPED)",
    );
    // And the write did not land, which is the thing that would otherwise corrupt the picture the
    // host is about to check.
    assert_screen_is(&w, 3);

    // **Hold the picture up for the host.** `cargo xtask` polls QEMU's monitor about every 250 ms
    // while this suite runs, and the next test in the file re-registers the device (which destroys
    // the scanout), so a composed screen that vanished immediately could be missed. Three seconds is
    // an order of magnitude more than the poll needs and is nothing against the per-test ceiling.
    // If the host never sees it, the run fails at the scanout check rather than passing quietly.
    let deadline = crate::arch::timer::now() + 3 * crate::arch::timer::frequency();
    while crate::arch::timer::now() < deadline {
        sched::yield_now();
    }
}
