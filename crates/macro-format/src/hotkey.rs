use serde::{Deserialize, Serialize};

/// 修饰键位标志（与 Win32 `MOD_*` 一致，便于平台层直接使用）。
pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;
pub const MOD_NOREPEAT: u32 = 0x4000;

/// 一个全局热键：虚拟键码 + 修饰键位。跨进程持久化用它，不持久化句柄。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeySpec {
    pub vk: u32,
    pub modifiers: u32,
}

impl HotkeySpec {
    pub const fn new(vk: u32, modifiers: u32) -> Self {
        Self { vk, modifiers }
    }

    /// `F6`、`Ctrl+Alt+F11` 形式。
    pub fn display(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if self.modifiers & MOD_CONTROL != 0 {
            parts.push("Ctrl");
        }
        if self.modifiers & MOD_ALT != 0 {
            parts.push("Alt");
        }
        if self.modifiers & MOD_SHIFT != 0 {
            parts.push("Shift");
        }
        if self.modifiers & MOD_WIN != 0 {
            parts.push("Win");
        }
        let name = vk_name(self.vk);
        if parts.is_empty() {
            name
        } else {
            format!("{}+{}", parts.join("+"), name)
        }
    }

    /// 裸字母、裸数字与裸符号会被注册层拒绝，这里给界面用。
    pub fn is_bare_typing_key(&self) -> bool {
        if self.modifiers != 0 {
            return false;
        }
        matches!(self.vk, 0x30..=0x39 | 0x41..=0x5A)
    }
}

/// 虚拟键码 → 可读名称。
pub fn vk_name(vk: u32) -> String {
    match vk {
        0x08 => "Backspace".into(),
        0x09 => "Tab".into(),
        0x0D => "Enter".into(),
        0x10 => "Shift".into(),
        0x11 => "Ctrl".into(),
        0x12 => "Alt".into(),
        0x13 => "Pause".into(),
        0x14 => "CapsLock".into(),
        0x1B => "Esc".into(),
        0x20 => "Space".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x23 => "End".into(),
        0x24 => "Home".into(),
        0x25 => "Left".into(),
        0x26 => "Up".into(),
        0x27 => "Right".into(),
        0x28 => "Down".into(),
        0x2C => "PrintScreen".into(),
        0x2D => "Insert".into(),
        0x2E => "Delete".into(),
        0x5B => "Win".into(),
        0x5C => "Win".into(),
        0x5D => "Menu".into(),
        0x60..=0x69 => format!("小键盘{}", vk - 0x60),
        0x6A => "小键盘*".into(),
        0x6B => "小键盘+".into(),
        0x6D => "小键盘-".into(),
        0x6E => "小键盘.".into(),
        0x6F => "小键盘/".into(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x90 => "NumLock".into(),
        0x91 => "ScrollLock".into(),
        0xBA => ";".into(),
        0xBB => "=".into(),
        0xBC => ",".into(),
        0xBD => "-".into(),
        0xBE => ".".into(),
        0xBF => "/".into(),
        0xC0 => "`".into(),
        0xDB => "[".into(),
        0xDC => "\\".into(),
        0xDD => "]".into(),
        0xDE => "'".into(),
        0x30..=0x39 => ((b'0' + (vk - 0x30) as u8) as char).to_string(),
        0x41..=0x5A => ((b'A' + (vk - 0x41) as u8) as char).to_string(),
        _ => format!("VK_{vk:#04X}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_names() {
        assert_eq!(HotkeySpec::new(0x75, 0).display(), "F6");
        assert_eq!(
            HotkeySpec::new(0x7A, MOD_CONTROL | MOD_ALT).display(),
            "Ctrl+Alt+F11"
        );
    }

    #[test]
    fn bare_letters_are_rejected_targets() {
        assert!(HotkeySpec::new(0x41, 0).is_bare_typing_key());
        assert!(!HotkeySpec::new(0x41, MOD_CONTROL).is_bare_typing_key());
        assert!(!HotkeySpec::new(0x75, 0).is_bare_typing_key());
    }
}
