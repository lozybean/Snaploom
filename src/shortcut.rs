//! Keyboard shortcuts persist as a physical macOS key code and Carbon flags.
pub const CMD: u32 = 1 << 8;
pub const SHIFT: u32 = 1 << 9;
pub const ALT: u32 = 1 << 11;
pub const CTRL: u32 = 1 << 12;
const NAMES: [&str; 51] = [
    "A", "S", "D", "F", "H", "G", "Z", "X", "C", "V", "§", "B", "Q", "W", "E", "R", "Y", "T", "1",
    "2", "3", "4", "6", "5", "=", "9", "7", "−", "8", "0", "]", "O", "U", "[", "I", "P", "↩", "L",
    "J", "'", "K", ";", "\\", ",", "/", "N", "M", ".", "⇥", "空格", "`",
];
const FN_KEYS: [u32; 20] = [
    122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79, 80, 90,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Shortcut(pub u32, pub u32);
pub const DEFAULTS: [Shortcut; 4] = [
    Shortcut(0, CTRL | ALT),
    Shortcut(1, CTRL | ALT),
    Shortcut(5, CTRL | ALT),
    Shortcut(35, CTRL | ALT),
];
pub const ACTIONS: [&str; 4] = ["区域截图", "滚动长截图", "录制 GIF", "贴出剪贴板"];

impl Shortcut {
    pub fn from_code(value: u32) -> Option<Self> {
        let key = Self(value & 255, value & !255);
        if key.1 & !(CMD | SHIFT | ALT | CTRL) != 0 || key.name().is_none() {
            return None;
        }
        if key.1 & (CMD | CTRL | ALT) == 0 && !FN_KEYS.contains(&key.0) {
            return None;
        }
        Some(key)
    }
    pub fn code(self) -> u32 {
        self.0 | self.1
    }
    fn name(self) -> Option<String> {
        if let Some(label) = NAMES.get(self.0 as usize) {
            return Some(label.to_string());
        }
        if let Some(i) = FN_KEYS.iter().position(|&k| k == self.0) {
            return Some(format!("F{}", i + 1));
        }
        Some(
            match self.0 {
                51 => "⌫",
                123 => "←",
                124 => "→",
                125 => "↓",
                126 => "↑",
                _ => return None,
            }
            .into(),
        )
    }
    pub fn label(self) -> String {
        let mut s = String::new();
        for (mask, symbol) in [(CTRL, '⌃'), (ALT, '⌥'), (SHIFT, '⇧'), (CMD, '⌘')] {
            if self.1 & mask != 0 {
                s.push(symbol)
            }
        }
        s.push_str(&self.name().unwrap_or_default());
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_and_restores_shortcuts() {
        assert_eq!(DEFAULTS.map(Shortcut::label), ["⌃⌥A", "⌃⌥S", "⌃⌥G", "⌃⌥P"]);
        for key in DEFAULTS.into_iter().chain([
            Shortcut(35, CMD | SHIFT),
            Shortcut(122, 0),
            Shortcut(126, ALT),
        ]) {
            assert_eq!(Shortcut::from_code(key.code()), Some(key));
        }
        assert_eq!(Shortcut::from_code(122).unwrap().label(), "F1");
        assert_eq!(Shortcut::from_code(5 | SHIFT), None);
        assert_eq!(Shortcut::from_code(53 | ALT), None);
        assert_eq!(Shortcut::from_code(0), None);
    }
}
