//! Platform-neutral input snapshot. The platform fills one per frame; the
//! game compares it with the previous one for edges.
//!
//! Two shapes live here because Vigia powers both rhythm games and
//! first-person shooters:
//!
//! * [`Input::keys`], [`Input::pads`] and [`Input::stamps`] are raw keys,
//!   gamepad buttons and timestamped presses (FNF-style judgement).
//! * [`Input::play`] is the already-mapped action snapshot (move/look/fire/
//!   slots) that an FPS platform fills.
//!
//! A game only reads the half it needs; the platform fills both when it can.

use crate::geom::Vec2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Key {
    Escape,
    Enter,
    Space,
    Up,
    Down,
    Left,
    Right,
    Tab,
    Backspace,
    // Physical keys, for games that bind action keys (FNF's 6K/9K lanes).
    A,
    S,
    D,
    W,
    R,
    F,
    H,
    J,
    K,
    L,
    // Alternate 9K centre key (Space is also accepted; G keeps the whole
    // layout on the home row).
    G,
    // Numeric 9K layout (1..9), for keyboards that ghost on the home row.
    Num1,
    Num2,
    Num3,
    Num4,
    Num5,
    Num6,
    Num7,
    Num8,
    Num9,
    // Function keys (dev menu, debug shortcuts).
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    // Letters used by sandbox/FPS games (use, spawn menu, undo, noclip...).
    // Appended so the indices above stay stable.
    E,
    Q,
    Z,
    V,
    X,
    C,
}

pub const KEY_COUNT: usize = 47;

/// Gamepad buttons, as bits of [`Input::pads`] (DualShock / Xbox names:
/// South = Cross/A, East = Circle/B, West = Square/X, North = Triangle/Y).
/// Platforms fold the analog sticks into the D-pad bits and the analog
/// triggers into `L2`/`R2`.
pub mod pad {
    pub const UP: u32 = 1 << 0;
    pub const DOWN: u32 = 1 << 1;
    pub const LEFT: u32 = 1 << 2;
    pub const RIGHT: u32 = 1 << 3;
    pub const SOUTH: u32 = 1 << 4;
    pub const EAST: u32 = 1 << 5;
    pub const WEST: u32 = 1 << 6;
    pub const NORTH: u32 = 1 << 7;
    pub const L1: u32 = 1 << 8;
    pub const R1: u32 = 1 << 9;
    pub const L2: u32 = 1 << 10;
    pub const R2: u32 = 1 << 11;
    pub const START: u32 = 1 << 12;
    pub const SELECT: u32 = 1 << 13;
}

/// Gamepads the platform reports (player 1, player 2).
pub const PADS: usize = 2;

/// Presses one frame can carry with their timestamps.
pub const STAMPS: usize = 16;

/// When a key or button went down, for games that judge input more finely
/// than the frame (rhythm games). `age` is how long before this frame's
/// snapshot it happened, in seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stamp {
    /// [`Stamp::key`] or [`Stamp::pad`].
    pub code: u32,
    pub age: f32,
}

impl Stamp {
    pub const fn key(k: Key) -> u32 {
        k as u32
    }

    /// Gamepad `pad` (0, 1), button bit `bit` (a [`pad`] constant).
    pub const fn pad(pad: usize, bit: u32) -> u32 {
        0x1_0000 | ((pad as u32) << 12) | bit.trailing_zeros()
    }
}

/// Gameplay actions, already mapped by the platform (keyboard and mouse,
/// a gamepad, touch...). The game never sees raw keys for play.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Play {
    /// Move axes: x right, y forward (-1..1 each).
    pub move_x: f32,
    pub move_y: f32,
    /// Look from a mouse this frame, in pixels (scaled by sensitivity).
    pub look_mouse: Vec2,
    /// Look from a stick, -1..1 (a turn rate: scaled by time).
    pub look_stick: Vec2,
    pub jump: bool,
    pub crouch: bool,
    pub sprint: bool,
    pub fire: bool,
    pub aim: bool,
    pub reload: bool,
    /// Weapon slot picked this frame (0-based), or -1.
    pub slot: i8,
    /// Next (+1) / previous (-1) weapon this frame.
    pub cycle: i8,
    /// The scoreboard key is held.
    pub scores: bool,
}

impl Default for Play {
    fn default() -> Play {
        Play {
            move_x: 0.0,
            move_y: 0.0,
            look_mouse: Vec2::ZERO,
            look_stick: Vec2::ZERO,
            jump: false,
            crouch: false,
            sprint: false,
            fire: false,
            aim: false,
            reload: false,
            slot: -1,
            cycle: 0,
            scores: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Input {
    /// Pointer in game coordinates (1280x720 space on PC).
    pub pointer: Vec2,
    pub pointer_valid: bool,
    /// Left, right, middle.
    pub buttons: [bool; 3],
    pub keys: [bool; KEY_COUNT],
    /// Any key or pad button went down this frame (skip prompts).
    pub any_press: bool,
    pub wheel: f32,
    pub quit_requested: bool,
    /// Gameplay actions (see [`Play`]); FPS platforms fill this.
    pub play: Play,
    /// Text typed this frame (printable ASCII; the platform clears it).
    pub typed: [u8; 16],
    pub typed_len: u8,
    /// Backspaces this frame, key repeat included.
    pub erase: u8,
    /// Held gamepad buttons ([`pad`] bits) per controller.
    pub pads: [u32; PADS],
    /// Presses of this frame with their timestamps (platforms that cannot
    /// time input leave this empty: the press counts as "now").
    pub stamps: [Stamp; STAMPS],
    pub nstamps: usize,
}

impl Default for Input {
    fn default() -> Self {
        Input {
            pointer: Vec2::ZERO,
            pointer_valid: false,
            buttons: [false; 3],
            keys: [false; KEY_COUNT],
            any_press: false,
            wheel: 0.0,
            quit_requested: false,
            play: Play::default(),
            typed: [0; 16],
            typed_len: 0,
            erase: 0,
            pads: [0; PADS],
            stamps: [Stamp::default(); STAMPS],
            nstamps: 0,
        }
    }
}

impl Input {
    /// The text typed this frame.
    pub fn typed(&self) -> &str {
        core::str::from_utf8(&self.typed[..(self.typed_len as usize).min(16)]).unwrap_or("")
    }

    /// Appends typed text (printable ASCII only), as the platform reads it.
    pub fn push_typed(&mut self, s: &str) {
        for b in s.bytes() {
            if (0x20..0x7f).contains(&b) && (self.typed_len as usize) < self.typed.len() {
                self.typed[self.typed_len as usize] = b;
                self.typed_len += 1;
            }
        }
    }

    pub fn key(&self, k: Key) -> bool {
        self.keys[k as usize]
    }

    pub fn key_pressed(&self, before: &Input, k: Key) -> bool {
        self.key(k) && !before.key(k)
    }

    /// Records a press `age` seconds before this snapshot.
    pub fn stamp(&mut self, code: u32, age: f32) {
        if self.nstamps < STAMPS {
            self.stamps[self.nstamps] = Stamp {
                code,
                age: if age > 0.0 { age } else { 0.0 },
            };
            self.nstamps += 1;
        }
    }

    /// Age of the oldest recorded press of `code` this frame.
    pub fn stamp_age(&self, code: u32) -> Option<f32> {
        let mut best: Option<f32> = None;
        for s in &self.stamps[..self.nstamps.min(STAMPS)] {
            if s.code == code && best.is_none_or(|b| s.age > b) {
                best = Some(s.age);
            }
        }
        best
    }

    /// Gamepad `pad` (0 or 1) pressed `bits` this frame.
    pub fn pad_pressed(&self, before: &Input, pad: usize, bits: u32) -> bool {
        let now = self.pads.get(pad).copied().unwrap_or(0);
        let was = before.pads.get(pad).copied().unwrap_or(0);
        now & !was & bits != 0
    }

    pub fn clicked(&self, before: &Input) -> bool {
        self.buttons[0] && !before.buttons[0]
    }

    pub fn released(&self, before: &Input) -> bool {
        !self.buttons[0] && before.buttons[0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges() {
        let before = Input::default();
        let mut now = Input::default();
        now.buttons[0] = true;
        now.keys[Key::Escape as usize] = true;
        assert!(now.clicked(&before));
        assert!(!now.clicked(&now));
        assert!(now.key_pressed(&before, Key::Escape));
        assert!(before.released(&now));
    }

    #[test]
    fn typed_text() {
        let mut now = Input::default();
        now.push_typed("aéZ");
        assert_eq!(now.typed(), "aZ");
        now.erase = 1;
        assert_eq!(now.erase, 1);
    }

    #[test]
    fn play_default() {
        let p = Play::default();
        assert_eq!(p.slot, -1);
        assert_eq!(p.cycle, 0);
    }
}
