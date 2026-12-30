use super::*;

/// **The client windows do not overlap**: each client's control page starts one stride past the
/// last, its surface sits one page further, and every window is page aligned.
#[test]
fn the_client_windows_do_not_overlap() {
    assert_eq!(control_virtual_address(0), 0x0e00_0000);
    assert_eq!(control_virtual_address(1), 0x0e00_0000 + 0x10_0000);
    assert_eq!(control_virtual_address(2), 0x0e00_0000 + 0x20_0000);
    assert_eq!(control_virtual_address(3), 0x0e00_0000 + 0x30_0000);
    assert_eq!(surface_virtual_address(0), 0x0e00_1000);
    for i in 0..compositor::MAXIMUM_WINDOWS {
        assert_eq!(
            surface_virtual_address(i),
            control_virtual_address(i) + 0x1000
        );
        assert_eq!(control_virtual_address(i) % 0x1000, 0);
        assert_eq!(surface_virtual_address(i) % 0x1000, 0);
    }
    for i in 0..compositor::MAXIMUM_WINDOWS - 1 {
        assert!(surface_virtual_address(i) < control_virtual_address(i + 1));
    }
}
