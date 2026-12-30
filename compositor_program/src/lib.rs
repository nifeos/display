//! The compositor program's client address arithmetic: where each client's control page and
//! surface sit in the program's address space.
//!
//! Name: provisional, minted 2026-12-30 (UTC) by lane/3-check-workflow-green.

#![no_std]

/// Where the first client's control page is mapped; each later client's follows by
/// [`CLIENT_STRIDE`]. Must match `compositor_service`.
pub const CLIENT_BASE: u64 = moho_abi::layout::PAIR_PAGES
    .page(memory_address_kinds::VirtualCpuAddress::new(
        0x0000_0000_0e00_0000,
    ))
    .start()
    .get();
/// The distance from one client's control page to the next client's.
pub const CLIENT_STRIDE: u64 = 0x0000_0000_0010_0000;

/// The virtual address of client `i`'s control page.
pub fn control_virtual_address(i: usize) -> u64 {
    CLIENT_BASE + i as u64 * CLIENT_STRIDE
}

/// The virtual address of client `i`'s surface, one page past its control page.
pub fn surface_virtual_address(i: usize) -> u64 {
    control_virtual_address(i) + 0x1000
}

#[cfg(test)]
mod tests;
