//! What sources are called, as text and as the name of a picture.

use std::collections::HashMap;

use bevy::input::{
    gamepad::{GamepadAxis, GamepadButton},
    keyboard::KeyCode,
    mouse::MouseButton,
};

use super::{Binding, PadStick, Source};

/// The words of a key, lower case: `KeyW` is "w", `ShiftLeft` is "shift left".
fn words(key: KeyCode) -> Vec<String> {
    let name = format!("{key:?}");
    let short = (name.strip_prefix("Key"))
        .or(name.strip_prefix("Digit"))
        .filter(|rest| rest.len() == 1)
        .unwrap_or(&name);
    let mut words: Vec<String> = Vec::new();
    for letter in short.chars().filter(|letter| letter.is_alphanumeric()) {
        match words.last_mut() {
            Some(word) if !letter.is_uppercase() => word.push(letter),
            _ => words.push(letter.to_lowercase().collect()),
        }
    }
    words
}

fn stick_of(axis: GamepadAxis) -> Option<PadStick> {
    match axis {
        GamepadAxis::LeftStickX | GamepadAxis::LeftStickY => Some(PadStick::Left),
        GamepadAxis::RightStickX | GamepadAxis::RightStickY => Some(PadStick::Right),
        _ => None,
    }
}

/// Glyph part and text of a gamepad button.
fn pad(button: GamepadButton) -> (String, String) {
    use GamepadButton::*;
    let (glyph, text) = match button {
        South => ("south", "A"),
        East => ("east", "B"),
        West => ("west", "X"),
        North => ("north", "Y"),
        LeftTrigger => ("l1", "LB"),
        RightTrigger => ("r1", "RB"),
        LeftTrigger2 => ("l2", "LT"),
        RightTrigger2 => ("r2", "RT"),
        LeftThumb => ("l3", "L3"),
        RightThumb => ("r3", "R3"),
        Start => ("start", "Start"),
        Select => ("select", "Select"),
        Mode => ("mode", "Mode"),
        DPadUp => ("dpad_up", "D-Pad Up"),
        DPadDown => ("dpad_down", "D-Pad Down"),
        DPadLeft => ("dpad_left", "D-Pad Left"),
        DPadRight => ("dpad_right", "D-Pad Right"),
        C => ("c", "C"),
        Z => ("z", "Z"),
        Other(number) => return (format!("other_{number}"), format!("Button {number}")),
    };
    (glyph.to_owned(), text.to_owned())
}

fn stick_names(stick: PadStick) -> (&'static str, &'static str) {
    match stick {
        PadStick::Left => ("pad_stick_left", "Left Stick"),
        PadStick::Right => ("pad_stick_right", "Right Stick"),
    }
}

/// Name of the picture of a source: `key_w`, `mouse_left`, `pad_south`.
pub fn glyph_of(source: Source) -> String {
    match source {
        Source::Key(key) => format!("key_{}", words(key).join("_")),
        Source::Mouse(MouseButton::Other(number)) => format!("mouse_{number}"),
        Source::Mouse(button) => format!("mouse_{button:?}").to_lowercase(),
        Source::WheelUp => "mouse_wheel_up".to_owned(),
        Source::WheelDown => "mouse_wheel_down".to_owned(),
        Source::Pad(button) => format!("pad_{}", pad(button).0),
        Source::PadAxis(axis, _) => match stick_of(axis) {
            Some(stick) => stick_names(stick).0.to_owned(),
            None if axis == GamepadAxis::LeftZ => "pad_l2".to_owned(),
            None => "pad_r2".to_owned(),
        },
    }
}

/// A source as text, with the names of a US keyboard.
pub fn text_of(source: Source) -> String {
    match source {
        Source::Key(key) => {
            let title = |word: String| {
                let mut letters = word.chars();
                let first = letters.next().map(|first| first.to_uppercase().to_string());
                first.unwrap_or_default() + letters.as_str()
            };
            let words: Vec<String> = words(key).into_iter().map(title).collect();
            words.join(" ")
        }
        Source::Mouse(MouseButton::Other(number)) => format!("Mouse {number}"),
        Source::Mouse(button) => format!("{button:?} Mouse"),
        Source::WheelUp => "Wheel Up".to_owned(),
        Source::WheelDown => "Wheel Down".to_owned(),
        Source::Pad(button) => pad(button).1,
        Source::PadAxis(axis, _) => match stick_of(axis) {
            Some(stick) => stick_names(stick).1.to_owned(),
            None if axis == GamepadAxis::LeftZ => "LT".to_owned(),
            None => "RT".to_owned(),
        },
    }
}

/// A source as text, keys by the layout of the player where it is known.
fn label(source: Source, labels: &HashMap<KeyCode, String>) -> String {
    match source {
        Source::Key(key) if labels.contains_key(&key) => labels[&key].clone(),
        _ => text_of(source),
    }
}

pub(super) fn binding_text(binding: &Binding, labels: &HashMap<KeyCode, String>) -> String {
    let label = |source: &Source| label(*source, labels);
    match binding {
        Binding::Press(source) => label(source),
        Binding::Pair { negative, positive } => {
            format!("{} / {}", label(negative), label(positive))
        }
        Binding::Cross {
            up,
            down,
            left,
            right,
        } => [up, left, down, right].map(label).join(" "),
        Binding::Stick(stick) => stick_names(*stick).1.to_owned(),
        Binding::MouseMotion { .. } => "Mouse".to_owned(),
    }
}

pub(super) fn binding_glyph(binding: &Binding) -> Option<String> {
    match binding {
        Binding::Press(source) => Some(glyph_of(*source)),
        Binding::Stick(stick) => Some(stick_names(*stick).0.to_owned()),
        Binding::MouseMotion { .. } => Some("mouse_move".to_owned()),
        Binding::Pair { .. } | Binding::Cross { .. } => None,
    }
}
