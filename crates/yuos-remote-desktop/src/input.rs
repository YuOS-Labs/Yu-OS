//! RDP input to Linux evdev codes.

use ironrdp_server::MouseButton;

/// Set-1 scancodes below 0x59 equal evdev key codes; E0-prefixed keys differ.
pub fn key(code: u8, extended: bool) -> Option<u32> {
    if !extended {
        return (1..=0x58).contains(&code).then_some(u32::from(code));
    }
    Some(match code {
        0x1C => 96,  // keypad Enter
        0x1D => 97,  // right Ctrl
        0x35 => 98,  // keypad /
        0x37 => 99,  // Print Screen
        0x38 => 100, // right Alt
        0x47 => 102, // Home
        0x48 => 103, // Up
        0x49 => 104, // Page Up
        0x4B => 105, // Left
        0x4D => 106, // Right
        0x4F => 107, // End
        0x50 => 108, // Down
        0x51 => 109, // Page Down
        0x52 => 110, // Insert
        0x53 => 111, // Delete
        0x5B => 125, // left Super
        0x5C => 126, // right Super
        0x5D => 127, // Menu
        _ => return None,
    })
}

pub fn button(button: MouseButton) -> Option<u32> {
    Some(match button {
        MouseButton::Left => 0x110,
        MouseButton::Right => 0x111,
        MouseButton::Middle => 0x112,
        MouseButton::X1 => 0x113,
        MouseButton::X2 => 0x114,
        _ => return None,
    })
}
