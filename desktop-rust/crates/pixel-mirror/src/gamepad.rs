use eframe::egui;
use pixel_core::GamepadEvent;
use std::collections::HashSet;

pub const KEYCODE_BUTTON_A: i32 = 96;
pub const KEYCODE_BUTTON_B: i32 = 97;
pub const KEYCODE_BUTTON_X: i32 = 99;
pub const KEYCODE_BUTTON_Y: i32 = 100;
pub const KEYCODE_BUTTON_L1: i32 = 102;
pub const KEYCODE_BUTTON_R1: i32 = 103;
pub const KEYCODE_BUTTON_THUMBL: i32 = 106;
pub const KEYCODE_BUTTON_THUMBR: i32 = 107;
pub const KEYCODE_BUTTON_START: i32 = 108;
pub const KEYCODE_BUTTON_SELECT: i32 = 109;

/// Keyboard-to-Android gamepad mapper & state tracker for virtual controller passthrough.
#[derive(Debug, Default)]
pub struct GamepadState {
    pub active: bool,
    held_buttons: HashSet<i32>,
    last_axes: (i16, i16, i16, i16),
    last_triggers: (u16, u16, i8, i8),
}

pub fn map_key_to_android_button(key: egui::Key) -> Option<i32> {
    match key {
        egui::Key::J | egui::Key::Space => Some(KEYCODE_BUTTON_A),
        egui::Key::K => Some(KEYCODE_BUTTON_B),
        egui::Key::U => Some(KEYCODE_BUTTON_X),
        egui::Key::I => Some(KEYCODE_BUTTON_Y),
        egui::Key::Q => Some(KEYCODE_BUTTON_L1),
        egui::Key::E => Some(KEYCODE_BUTTON_R1),
        egui::Key::F => Some(KEYCODE_BUTTON_THUMBL),
        egui::Key::G => Some(KEYCODE_BUTTON_THUMBR),
        egui::Key::Enter => Some(KEYCODE_BUTTON_START),
        egui::Key::Backspace => Some(KEYCODE_BUTTON_SELECT),
        _ => None,
    }
}

const BUTTON_KEY_PAIRS: &[(egui::Key, i32)] = &[
    (egui::Key::J, KEYCODE_BUTTON_A),
    (egui::Key::Space, KEYCODE_BUTTON_A),
    (egui::Key::K, KEYCODE_BUTTON_B),
    (egui::Key::U, KEYCODE_BUTTON_X),
    (egui::Key::I, KEYCODE_BUTTON_Y),
    (egui::Key::Q, KEYCODE_BUTTON_L1),
    (egui::Key::E, KEYCODE_BUTTON_R1),
    (egui::Key::F, KEYCODE_BUTTON_THUMBL),
    (egui::Key::G, KEYCODE_BUTTON_THUMBR),
    (egui::Key::Enter, KEYCODE_BUTTON_START),
    (egui::Key::Backspace, KEYCODE_BUTTON_SELECT),
];

impl GamepadState {
    pub fn with_active(active: bool) -> Self {
        Self {
            active,
            ..Self::default()
        }
    }

    pub fn reset_events(&mut self) -> Vec<GamepadEvent> {
        let mut out = Vec::new();
        for kc in self.held_buttons.drain() {
            out.push(GamepadEvent::Button {
                down: false,
                keycode: kc,
                flags: 0,
            });
        }
        if self.last_axes != (0, 0, 0, 0) {
            self.last_axes = (0, 0, 0, 0);
            out.push(GamepadEvent::Axes {
                lx: 0,
                ly: 0,
                rx: 0,
                ry: 0,
            });
        }
        if self.last_triggers != (0, 0, 0, 0) {
            self.last_triggers = (0, 0, 0, 0);
            out.push(GamepadEvent::Triggers {
                lt: 0,
                rt: 0,
                hat_x: 0,
                hat_y: 0,
            });
        }
        out
    }

    pub fn poll_egui_input(&mut self, input: &egui::InputState) -> Vec<GamepadEvent> {
        if !self.active {
            return self.reset_events();
        }
        let mut events = Vec::new();

        // Digital buttons
        let mut desired: HashSet<i32> = HashSet::new();
        for &(key, code) in BUTTON_KEY_PAIRS {
            if input.key_down(key) {
                desired.insert(code);
            }
        }
        for &kc in &desired {
            if !self.held_buttons.contains(&kc) {
                events.push(GamepadEvent::Button {
                    down: true,
                    keycode: kc,
                    flags: 0,
                });
            }
        }
        let released: Vec<i32> = self
            .held_buttons
            .iter()
            .copied()
            .filter(|kc| !desired.contains(kc))
            .collect();
        for kc in released {
            events.push(GamepadEvent::Button {
                down: false,
                keycode: kc,
                flags: 0,
            });
        }
        self.held_buttons = desired;

        // Analog sticks: WASD (left) + Arrow keys (right)
        let lx = axis_from_pair(input.key_down(egui::Key::A), input.key_down(egui::Key::D));
        let ly = axis_from_pair(input.key_down(egui::Key::W), input.key_down(egui::Key::S));
        let rx = axis_from_pair(
            input.key_down(egui::Key::ArrowLeft),
            input.key_down(egui::Key::ArrowRight),
        );
        let ry = axis_from_pair(
            input.key_down(egui::Key::ArrowUp),
            input.key_down(egui::Key::ArrowDown),
        );
        let axes = (lx, ly, rx, ry);
        if axes != self.last_axes {
            self.last_axes = axes;
            events.push(GamepadEvent::Axes { lx, ly, rx, ry });
        }

        // Triggers & D-pad hat
        let lt = if input.key_down(egui::Key::Num1) { u16::MAX } else { 0 };
        let rt = if input.key_down(egui::Key::Num3) { u16::MAX } else { 0 };
        let hat_x = hat_from_pair(input.key_down(egui::Key::Z), input.key_down(egui::Key::C));
        let hat_y = hat_from_pair(input.key_down(egui::Key::R), input.key_down(egui::Key::V));
        let trig = (lt, rt, hat_x, hat_y);
        if trig != self.last_triggers {
            self.last_triggers = trig;
            events.push(GamepadEvent::Triggers {
                lt,
                rt,
                hat_x,
                hat_y,
            });
        }

        events
    }
}

fn axis_from_pair(neg: bool, pos: bool) -> i16 {
    match (neg, pos) {
        (true, false) => -32767,
        (false, true) => 32767,
        _ => 0,
    }
}

fn hat_from_pair(neg: bool, pos: bool) -> i8 {
    match (neg, pos) {
        (true, false) => -1,
        (false, true) => 1,
        _ => 0,
    }
}

pub fn self_check_gamepad() -> Result<String, String> {
    if map_key_to_android_button(egui::Key::J) != Some(KEYCODE_BUTTON_A)
        || map_key_to_android_button(egui::Key::Q) != Some(KEYCODE_BUTTON_L1)
    {
        return Err("gamepad button keymap mismatch".to_string());
    }
    let mut state = GamepadState {
        active: true,
        ..Default::default()
    };
    let mut input = egui::InputState::default();
    input.keys_down.insert(egui::Key::W);
    input.keys_down.insert(egui::Key::J);
    input.keys_down.insert(egui::Key::Num3);
    let evs = state.poll_egui_input(&input);
    if evs.len() != 3 {
        return Err(format!("expected 3 gamepad events, got {}", evs.len()));
    }
    let reset = state.reset_events();
    if reset.len() != 3 {
        return Err(format!("expected 3 reset events, got {}", reset.len()));
    }
    Ok("keyboard/button/axis/trigger mapping OK".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gamepad_mapping_and_reset_work() {
        assert!(self_check_gamepad().is_ok());
    }
}
