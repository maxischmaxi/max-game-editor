//! The keys of the commands of the editor. Every command has its keys from
//! the start, the settings change them.
//!
//! A letter is the one printed on the key, so the keys follow the layout of
//! the keyboard. Everything else is the place of the key.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use bevy::ecs::message::MessageReader;
use bevy::ecs::resource::Resource;
use bevy::ecs::system::ResMut;
use bevy::input::{
    ButtonInput, ButtonState,
    keyboard::{Key, KeyCode, KeyboardInput},
};
use bevy_egui::egui;
use serde::{Deserialize, Serialize};

/// Something the editor does at the press of a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Command {
    Undo,
    Redo,
    Save,
    Build,
    Play,
    Copy,
    Paste,
    Duplicate,
    SelectAll,
    Delete,
    Focus,
    Translate,
    Rotate,
    Scale,
    EditPath,
    BrushSmaller,
    BrushLarger,
    PlayClip,
    KeyBone,
    FlyForward,
    FlyBack,
    FlyLeft,
    FlyRight,
    FlyUp,
    FlyDown,
    PreviousFrame,
    NextFrame,
    PreviousKey,
    NextKey,
    ClipStart,
    ClipEnd,
    RemovePoint,
}

impl Command {
    pub const ALL: [Command; 32] = [
        Command::Undo,
        Command::Redo,
        Command::Save,
        Command::Build,
        Command::Play,
        Command::Copy,
        Command::Paste,
        Command::Duplicate,
        Command::SelectAll,
        Command::Delete,
        Command::Focus,
        Command::Translate,
        Command::Rotate,
        Command::Scale,
        Command::EditPath,
        Command::BrushSmaller,
        Command::BrushLarger,
        Command::PlayClip,
        Command::KeyBone,
        Command::FlyForward,
        Command::FlyBack,
        Command::FlyLeft,
        Command::FlyRight,
        Command::FlyUp,
        Command::FlyDown,
        Command::PreviousFrame,
        Command::NextFrame,
        Command::PreviousKey,
        Command::NextKey,
        Command::ClipStart,
        Command::ClipEnd,
        Command::RemovePoint,
    ];

    /// What the command is called in the settings.
    pub const fn label(self) -> &'static str {
        match self {
            Command::Undo => "Undo",
            Command::Redo => "Redo",
            Command::Save => "Save",
            Command::Build => "Build",
            Command::Play => "Play",
            Command::Copy => "Copy",
            Command::Paste => "Paste",
            Command::Duplicate => "Duplicate",
            Command::SelectAll => "Select all",
            Command::Delete => "Delete",
            Command::Focus => "Focus selection",
            Command::Translate => "Move tool",
            Command::Rotate => "Rotate tool",
            Command::Scale => "Scale tool",
            Command::EditPath => "Edit path",
            Command::BrushSmaller => "Smaller brush",
            Command::BrushLarger => "Larger brush",
            Command::PlayClip => "Play clip",
            Command::KeyBone => "Key bone",
            Command::FlyForward => "Fly forward",
            Command::FlyBack => "Fly back",
            Command::FlyLeft => "Fly left",
            Command::FlyRight => "Fly right",
            Command::FlyUp => "Fly up",
            Command::FlyDown => "Fly down",
            Command::PreviousFrame => "Previous frame",
            Command::NextFrame => "Next frame",
            Command::PreviousKey => "Previous key",
            Command::NextKey => "Next key",
            Command::ClipStart => "Start of clip",
            Command::ClipEnd => "End of clip",
            Command::RemovePoint => "Remove path point",
        }
    }

    /// What the command is called in the file of the settings.
    pub fn name(self) -> &'static str {
        match self {
            Command::Undo => "undo",
            Command::Redo => "redo",
            Command::Save => "save",
            Command::Build => "build",
            Command::Play => "play",
            Command::Copy => "copy",
            Command::Paste => "paste",
            Command::Duplicate => "duplicate",
            Command::SelectAll => "select_all",
            Command::Delete => "delete",
            Command::Focus => "focus",
            Command::Translate => "translate",
            Command::Rotate => "rotate",
            Command::Scale => "scale",
            Command::EditPath => "edit_path",
            Command::BrushSmaller => "brush_smaller",
            Command::BrushLarger => "brush_larger",
            Command::PlayClip => "play_clip",
            Command::KeyBone => "key_bone",
            Command::FlyForward => "fly_forward",
            Command::FlyBack => "fly_back",
            Command::FlyLeft => "fly_left",
            Command::FlyRight => "fly_right",
            Command::FlyUp => "fly_up",
            Command::FlyDown => "fly_down",
            Command::PreviousFrame => "previous_frame",
            Command::NextFrame => "next_frame",
            Command::PreviousKey => "previous_key",
            Command::NextKey => "next_key",
            Command::ClipStart => "clip_start",
            Command::ClipEnd => "clip_end",
            Command::RemovePoint => "remove_point",
        }
    }

    fn named(name: &str) -> Option<Command> {
        Command::ALL
            .into_iter()
            .find(|command| command.name() == name)
    }

    /// The keys of the command while the settings say nothing else.
    pub fn defaults(self) -> &'static [&'static str] {
        match self {
            Command::Undo => &["Ctrl+Z"],
            Command::Redo => &["Ctrl+Shift+Z", "Ctrl+Y"],
            Command::Save => &["Ctrl+S"],
            Command::Build => &["Ctrl+B"],
            Command::Play => &["F5"],
            Command::Copy => &["Ctrl+C"],
            Command::Paste => &["Ctrl+V"],
            Command::Duplicate => &["Ctrl+D"],
            Command::SelectAll => &["Ctrl+A"],
            Command::Delete => &["Delete"],
            Command::Focus => &["F"],
            Command::Translate => &["1"],
            Command::Rotate => &["2"],
            Command::Scale => &["3"],
            Command::EditPath => &["P"],
            Command::BrushSmaller => &["["],
            Command::BrushLarger => &["]"],
            Command::PlayClip => &["Space"],
            Command::KeyBone => &["K"],
            Command::FlyForward => &["W"],
            Command::FlyBack => &["S"],
            Command::FlyLeft => &["A"],
            Command::FlyRight => &["D"],
            Command::FlyUp => &["E"],
            Command::FlyDown => &["Q"],
            Command::PreviousFrame => &["Left"],
            Command::NextFrame => &["Right"],
            Command::PreviousKey => &["Down", "Shift+Left"],
            Command::NextKey => &["Up", "Shift+Right"],
            Command::ClipStart => &["Home"],
            Command::ClipEnd => &["End"],
            Command::RemovePoint => &["Backspace"],
        }
    }
}

/// A key a command can be put on.
struct Named {
    name: &'static str,
    code: KeyCode,
    egui: egui::Key,
    /// The letter printed on it, such a key is found by that.
    letter: Option<char>,
}

const fn letter(name: &'static str, code: KeyCode, egui: egui::Key, letter: char) -> Named {
    Named {
        name,
        code,
        egui,
        letter: Some(letter),
    }
}

const fn place(name: &'static str, code: KeyCode, egui: egui::Key) -> Named {
    Named {
        name,
        code,
        egui,
        letter: None,
    }
}

/// Escape is not among them: it ends what is going on, everywhere.
const KEYS: &[Named] = &[
    letter("A", KeyCode::KeyA, egui::Key::A, 'a'),
    letter("B", KeyCode::KeyB, egui::Key::B, 'b'),
    letter("C", KeyCode::KeyC, egui::Key::C, 'c'),
    letter("D", KeyCode::KeyD, egui::Key::D, 'd'),
    letter("E", KeyCode::KeyE, egui::Key::E, 'e'),
    letter("F", KeyCode::KeyF, egui::Key::F, 'f'),
    letter("G", KeyCode::KeyG, egui::Key::G, 'g'),
    letter("H", KeyCode::KeyH, egui::Key::H, 'h'),
    letter("I", KeyCode::KeyI, egui::Key::I, 'i'),
    letter("J", KeyCode::KeyJ, egui::Key::J, 'j'),
    letter("K", KeyCode::KeyK, egui::Key::K, 'k'),
    letter("L", KeyCode::KeyL, egui::Key::L, 'l'),
    letter("M", KeyCode::KeyM, egui::Key::M, 'm'),
    letter("N", KeyCode::KeyN, egui::Key::N, 'n'),
    letter("O", KeyCode::KeyO, egui::Key::O, 'o'),
    letter("P", KeyCode::KeyP, egui::Key::P, 'p'),
    letter("Q", KeyCode::KeyQ, egui::Key::Q, 'q'),
    letter("R", KeyCode::KeyR, egui::Key::R, 'r'),
    letter("S", KeyCode::KeyS, egui::Key::S, 's'),
    letter("T", KeyCode::KeyT, egui::Key::T, 't'),
    letter("U", KeyCode::KeyU, egui::Key::U, 'u'),
    letter("V", KeyCode::KeyV, egui::Key::V, 'v'),
    letter("W", KeyCode::KeyW, egui::Key::W, 'w'),
    letter("X", KeyCode::KeyX, egui::Key::X, 'x'),
    letter("Y", KeyCode::KeyY, egui::Key::Y, 'y'),
    letter("Z", KeyCode::KeyZ, egui::Key::Z, 'z'),
    place("0", KeyCode::Digit0, egui::Key::Num0),
    place("1", KeyCode::Digit1, egui::Key::Num1),
    place("2", KeyCode::Digit2, egui::Key::Num2),
    place("3", KeyCode::Digit3, egui::Key::Num3),
    place("4", KeyCode::Digit4, egui::Key::Num4),
    place("5", KeyCode::Digit5, egui::Key::Num5),
    place("6", KeyCode::Digit6, egui::Key::Num6),
    place("7", KeyCode::Digit7, egui::Key::Num7),
    place("8", KeyCode::Digit8, egui::Key::Num8),
    place("9", KeyCode::Digit9, egui::Key::Num9),
    place("F1", KeyCode::F1, egui::Key::F1),
    place("F2", KeyCode::F2, egui::Key::F2),
    place("F3", KeyCode::F3, egui::Key::F3),
    place("F4", KeyCode::F4, egui::Key::F4),
    place("F5", KeyCode::F5, egui::Key::F5),
    place("F6", KeyCode::F6, egui::Key::F6),
    place("F7", KeyCode::F7, egui::Key::F7),
    place("F8", KeyCode::F8, egui::Key::F8),
    place("F9", KeyCode::F9, egui::Key::F9),
    place("F10", KeyCode::F10, egui::Key::F10),
    place("F11", KeyCode::F11, egui::Key::F11),
    place("F12", KeyCode::F12, egui::Key::F12),
    place("Delete", KeyCode::Delete, egui::Key::Delete),
    place("Backspace", KeyCode::Backspace, egui::Key::Backspace),
    place("Insert", KeyCode::Insert, egui::Key::Insert),
    place("Space", KeyCode::Space, egui::Key::Space),
    place("Enter", KeyCode::Enter, egui::Key::Enter),
    place("Tab", KeyCode::Tab, egui::Key::Tab),
    place("Home", KeyCode::Home, egui::Key::Home),
    place("End", KeyCode::End, egui::Key::End),
    place("PageUp", KeyCode::PageUp, egui::Key::PageUp),
    place("PageDown", KeyCode::PageDown, egui::Key::PageDown),
    place("Left", KeyCode::ArrowLeft, egui::Key::ArrowLeft),
    place("Right", KeyCode::ArrowRight, egui::Key::ArrowRight),
    place("Up", KeyCode::ArrowUp, egui::Key::ArrowUp),
    place("Down", KeyCode::ArrowDown, egui::Key::ArrowDown),
    place("[", KeyCode::BracketLeft, egui::Key::OpenBracket),
    place("]", KeyCode::BracketRight, egui::Key::CloseBracket),
    place("`", KeyCode::Backquote, egui::Key::Backtick),
    place("-", KeyCode::Minus, egui::Key::Minus),
    place("=", KeyCode::Equal, egui::Key::Equals),
    place(",", KeyCode::Comma, egui::Key::Comma),
    place(".", KeyCode::Period, egui::Key::Period),
    place("/", KeyCode::Slash, egui::Key::Slash),
    place("\\", KeyCode::Backslash, egui::Key::Backslash),
    place(";", KeyCode::Semicolon, egui::Key::Semicolon),
    place("'", KeyCode::Quote, egui::Key::Quote),
];

/// A key with what is held to it, written like `Ctrl+Shift+Z`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// Which of [`KEYS`].
    key: usize,
}

impl Chord {
    /// Nothing is said for what names no key.
    pub fn parse(text: &str) -> Option<Chord> {
        let mut chord = Chord {
            ctrl: false,
            shift: false,
            alt: false,
            key: 0,
        };
        // the key comes last, and none of them is a plus
        let (held, key) = match text.rsplit_once('+') {
            Some((held, key)) => (held, key),
            None => ("", text),
        };
        for held in held.split('+').filter(|held| !held.is_empty()) {
            match held.trim().to_ascii_lowercase().as_str() {
                "ctrl" | "control" => chord.ctrl = true,
                "shift" => chord.shift = true,
                "alt" => chord.alt = true,
                _ => return None,
            }
        }
        let key = key.trim();
        chord.key = (KEYS.iter()).position(|named| named.name.eq_ignore_ascii_case(key))?;
        Some(chord)
    }

    /// The same key with only control held, if that is another chord.
    fn bare(self) -> Option<Chord> {
        (self.shift || self.alt).then_some(Chord {
            shift: false,
            alt: false,
            ..self
        })
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for (held, name) in [
            (self.ctrl, "Ctrl+"),
            (self.shift, "Shift+"),
            (self.alt, "Alt+"),
        ] {
            if held {
                f.write_str(name)?;
            }
        }
        f.write_str(KEYS[self.key].name)
    }
}

/// The letters that were just pressed, as they are printed on the keys.
///
/// The keys follow the layout of the keyboard, on a german one Z and Y swap
/// places. Layouts without latin letters fall back to the place of the key.
pub fn pressed_letters(keys: &ButtonInput<KeyCode>, letters: &ButtonInput<Key>) -> Vec<char> {
    let mut found = Vec::new();
    let mut other_script = false;
    for key in letters.get_just_pressed() {
        let Key::Character(text) = key else {
            continue;
        };
        let mut chars = text.chars();
        let (Some(letter), None) = (chars.next(), chars.next()) else {
            continue;
        };
        if letter.is_ascii_alphabetic() {
            found.push(letter.to_ascii_lowercase());
        }
        other_script |= letter.is_alphabetic() && !letter.is_ascii();
    }
    if found.is_empty() && other_script {
        found.extend(
            (KEYS.iter())
                .filter(|named| keys.just_pressed(named.code))
                .filter_map(|named| named.letter),
        );
    }
    found
}

/// What a press in the settings meant for the keys of a command.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Captured {
    /// Escape: the keys stay as they were.
    Cancelled,
    Chord(Chord),
}

/// The first key that went down in a window, with what was held to it.
pub fn captured(input: &egui::InputState) -> Option<Captured> {
    input.events.iter().find_map(|event| {
        let egui::Event::Key {
            key,
            physical_key,
            pressed: true,
            repeat: false,
            modifiers,
            ..
        } = event
        else {
            return None;
        };
        if *key == egui::Key::Escape {
            return Some(Captured::Cancelled);
        }
        let place = physical_key.unwrap_or(*key);
        let key = (KEYS.iter())
            .position(|named| named.letter.is_some() && named.egui == *key)
            .or_else(|| {
                (KEYS.iter()).position(|named| named.letter.is_none() && named.egui == place)
            })
            .or_else(|| KEYS.iter().position(|named| named.egui == *key))?;
        Some(Captured::Chord(Chord {
            ctrl: modifiers.ctrl || modifiers.command,
            shift: modifiers.shift,
            alt: modifiers.alt,
            key,
        }))
    })
}

/// The keys of every command. Only what differs from the start is kept, so
/// a new version of the editor can give a command other keys.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(
    from = "BTreeMap<String, Vec<String>>",
    into = "BTreeMap<String, Vec<String>>"
)]
pub struct Keymap {
    changed: BTreeMap<Command, Vec<Chord>>,
}

impl Keymap {
    fn defaults(command: Command) -> Vec<Chord> {
        (command.defaults().iter())
            .filter_map(|text| Chord::parse(text))
            .collect()
    }

    pub fn chords(&self, command: Command) -> Vec<Chord> {
        match self.changed.get(&command) {
            Some(chords) => chords.clone(),
            None => Self::defaults(command),
        }
    }

    /// No chords at all take the keys from a command.
    pub fn set(&mut self, command: Command, chords: Vec<Chord>) {
        if chords == Self::defaults(command) {
            self.changed.remove(&command);
        } else {
            self.changed.insert(command, chords);
        }
    }

    /// The keys of a command as a menu writes them next to it.
    pub fn text(&self, command: Command) -> String {
        (self.chords(command).first()).map_or(String::new(), Chord::to_string)
    }

    /// Every chord of a command, for the settings.
    pub fn all_text(&self, command: Command) -> String {
        let chords: Vec<String> = (self.chords(command).iter())
            .map(Chord::to_string)
            .collect();
        chords.join("  or  ")
    }

    /// The other commands that share a chord with this one.
    pub fn shared(&self, command: Command) -> Vec<Command> {
        let mine = self.chords(command);
        Command::ALL
            .into_iter()
            .filter(|other| *other != command)
            .filter(|other| self.chords(*other).iter().any(|chord| mine.contains(chord)))
            .collect()
    }

    fn bound(&self, chord: Chord) -> Vec<Command> {
        Command::ALL
            .into_iter()
            .filter(|command| self.chords(*command).contains(&chord))
            .collect()
    }

    /// The commands whose keys were just pressed.
    ///
    /// Control has to be held as the chord says. Shift and alt are left out
    /// when nothing is on the chord with them: shift also flies the camera
    /// fast, and the keys work meanwhile.
    pub fn fired(&self, keys: &ButtonInput<KeyCode>, letters: &ButtonInput<Key>) -> Vec<Command> {
        let held = |pair: [KeyCode; 2]| keys.any_pressed(pair);
        let ctrl = held([KeyCode::ControlLeft, KeyCode::ControlRight]);
        let shift = held([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
        let alt = held([KeyCode::AltLeft, KeyCode::AltRight]);
        let printed = pressed_letters(keys, letters);
        let mut fired = Vec::new();
        for (key, named) in KEYS.iter().enumerate() {
            let pressed = match named.letter {
                Some(letter) => printed.contains(&letter),
                None => keys.just_pressed(named.code),
            };
            if !pressed {
                continue;
            }
            let chord = Chord {
                ctrl,
                shift,
                alt,
                key,
            };
            let mut commands = self.bound(chord);
            if let (true, Some(bare)) = (commands.is_empty(), chord.bare()) {
                commands = self.bound(bare);
            }
            for command in commands {
                if !fired.contains(&command) {
                    fired.push(command);
                }
            }
        }
        fired
    }
}

/// Where on the keyboard the letters are, learned from the keys that were
/// pressed: a held letter is asked for by its place, a key that is let go
/// after shift changed what it prints is still let go.
#[derive(Resource, Debug, Default)]
pub struct LetterPlaces(HashMap<char, KeyCode>);

impl LetterPlaces {
    /// The place of a letter, before it was pressed where it is on a us
    /// keyboard.
    pub fn of(&self, named: usize) -> KeyCode {
        let named = &KEYS[named];
        (named.letter)
            .and_then(|letter| self.0.get(&letter).copied())
            .unwrap_or(named.code)
    }
}

/// Learns which key prints which letter.
pub fn learn_letter_places(
    mut presses: MessageReader<KeyboardInput>,
    mut places: ResMut<LetterPlaces>,
) {
    for press in presses.read() {
        let (ButtonState::Pressed, Key::Character(text)) = (press.state, &press.logical_key) else {
            continue;
        };
        let mut chars = text.chars();
        if let (Some(letter), None) = (chars.next(), chars.next())
            && letter.is_ascii_alphabetic()
        {
            let letter = letter.to_ascii_lowercase();
            if places.0.get(&letter) != Some(&press.key_code) {
                places.0.insert(letter, press.key_code);
            }
        }
    }
}

impl Keymap {
    /// A command that lasts is held: one of its keys is down, with control
    /// and alt when the chord has them. Shift is left out, it flies fast.
    pub fn held(
        &self,
        command: Command,
        keys: &ButtonInput<KeyCode>,
        places: &LetterPlaces,
    ) -> bool {
        let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
        let alt = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
        (self.chords(command).iter()).any(|chord| {
            chord.ctrl == ctrl && (!chord.alt || alt) && keys.pressed(places.of(chord.key))
        })
    }
}

/// A file written by hand keeps loading: what names no command or no key is
/// left out.
impl From<BTreeMap<String, Vec<String>>> for Keymap {
    fn from(file: BTreeMap<String, Vec<String>>) -> Self {
        let mut keymap = Keymap::default();
        for (name, chords) in file {
            let Some(command) = Command::named(&name) else {
                continue;
            };
            let parsed: Vec<Chord> = (chords.iter())
                .filter_map(|text| Chord::parse(text))
                .collect();
            // only a list that was empty on purpose takes the keys away
            if parsed.is_empty() && !chords.is_empty() {
                continue;
            }
            keymap.set(command, parsed);
        }
        keymap
    }
}

impl From<Keymap> for BTreeMap<String, Vec<String>> {
    fn from(keymap: Keymap) -> Self {
        (keymap.changed.iter())
            .map(|(command, chords)| {
                let chords = chords.iter().map(Chord::to_string).collect();
                (command.name().to_owned(), chords)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(text: &str) -> Chord {
        Chord::parse(text).unwrap_or_else(|| panic!("{text} is no chord"))
    }

    /// The commands of a press: the keys by their place, what they print.
    fn press(keymap: &Keymap, held: &[KeyCode], key: KeyCode, prints: &str) -> Vec<Command> {
        let mut keys = ButtonInput::<KeyCode>::default();
        let mut letters = ButtonInput::<Key>::default();
        for held in held {
            keys.press(*held);
        }
        // what was held before is not pressed anew
        keys.clear_just_pressed(KeyCode::ControlLeft);
        keys.press(key);
        if !prints.is_empty() {
            letters.press(Key::Character(prints.into()));
        }
        keymap.fired(&keys, &letters)
    }

    const CTRL: KeyCode = KeyCode::ControlLeft;
    const SHIFT: KeyCode = KeyCode::ShiftLeft;

    #[test]
    fn every_command_starts_with_keys_of_its_own() {
        let keymap = Keymap::default();
        for command in Command::ALL {
            for text in command.defaults() {
                assert_eq!(&chord(text).to_string(), text, "{command:?}");
            }
            assert!(!keymap.chords(command).is_empty(), "{command:?}");
            assert_eq!(keymap.shared(command), [], "{command:?}");
            assert_eq!(Command::named(command.name()), Some(command));
        }
    }

    #[test]
    fn a_held_key_flies_where_its_letter_is_printed() {
        let mut keymap = Keymap::default();
        let mut keys = ButtonInput::<KeyCode>::default();
        let mut places = LetterPlaces::default();
        keys.press(KeyCode::KeyW);
        assert!(keymap.held(Command::FlyForward, &keys, &places));
        assert!(!keymap.held(Command::FlyBack, &keys, &places));
        // shift flies fast, control is for the shortcuts
        keys.press(KeyCode::ShiftLeft);
        assert!(keymap.held(Command::FlyForward, &keys, &places));
        keys.press(KeyCode::ControlLeft);
        assert!(!keymap.held(Command::FlyForward, &keys, &places));
        keys.release(KeyCode::ControlLeft);
        // a french keyboard prints z where w is on a us one
        places.0.insert('w', KeyCode::KeyZ);
        assert!(!keymap.held(Command::FlyForward, &keys, &places));
        keys.press(KeyCode::KeyZ);
        assert!(keymap.held(Command::FlyForward, &keys, &places));
        // other keys
        keymap.set(Command::FlyForward, vec![chord("Up")]);
        assert!(!keymap.held(Command::FlyForward, &keys, &places));
        keys.press(KeyCode::ArrowUp);
        assert!(keymap.held(Command::FlyForward, &keys, &places));
    }

    #[test]
    fn the_playhead_keys_are_commands_too() {
        let keymap = Keymap::default();
        assert_eq!(
            press(&keymap, &[], KeyCode::ArrowLeft, ""),
            [Command::PreviousFrame]
        );
        assert_eq!(
            press(&keymap, &[SHIFT], KeyCode::ArrowLeft, ""),
            [Command::PreviousKey]
        );
        assert_eq!(
            press(&keymap, &[], KeyCode::ArrowUp, ""),
            [Command::NextKey]
        );
        assert_eq!(press(&keymap, &[], KeyCode::End, ""), [Command::ClipEnd]);
        assert_eq!(
            press(&keymap, &[], KeyCode::Backspace, ""),
            [Command::RemovePoint]
        );
    }

    #[test]
    fn a_chord_reads_as_it_is_written() {
        assert_eq!(chord("ctrl+shift+z").to_string(), "Ctrl+Shift+Z");
        assert_eq!(chord("Alt+[").to_string(), "Alt+[");
        assert_eq!(chord(" f5 ").to_string(), "F5");
        assert_eq!(chord("Ctrl+-").to_string(), "Ctrl+-");
        for wrong in ["", "Ctrl+", "Hyper+Z", "Ctrl+Escape", "Ctrl+Dragon"] {
            assert_eq!(Chord::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_keys_fire_their_commands() {
        let keymap = Keymap::default();
        assert_eq!(press(&keymap, &[CTRL], KeyCode::KeyZ, "z"), [Command::Undo]);
        assert_eq!(
            press(&keymap, &[CTRL, SHIFT], KeyCode::KeyZ, "Z"),
            [Command::Redo]
        );
        assert_eq!(press(&keymap, &[], KeyCode::F5, ""), [Command::Play]);
        assert_eq!(press(&keymap, &[], KeyCode::Digit2, "2"), [Command::Rotate]);
        // without control the letter of undo does nothing
        assert_eq!(press(&keymap, &[], KeyCode::KeyZ, "z"), []);
        // and with it the letter of focus does not
        assert_eq!(press(&keymap, &[CTRL], KeyCode::KeyF, "f"), []);
        // shift flies the camera fast, the keys work meanwhile
        assert_eq!(
            press(&keymap, &[SHIFT], KeyCode::KeyF, "F"),
            [Command::Focus]
        );
        assert_eq!(
            press(&keymap, &[SHIFT], KeyCode::Digit1, "!"),
            [Command::Translate]
        );
        // german layout: the key labelled z sits where y is on a us keyboard
        assert_eq!(press(&keymap, &[CTRL], KeyCode::KeyY, "z"), [Command::Undo]);
        assert_eq!(press(&keymap, &[CTRL], KeyCode::KeyZ, "y"), [Command::Redo]);
        // without latin letters the place of the key counts
        assert_eq!(press(&keymap, &[CTRL], KeyCode::KeyS, "ы"), [Command::Save]);
        // a german key next to the letters is none of them
        assert_eq!(press(&keymap, &[CTRL], KeyCode::Semicolon, "ö"), []);
    }

    #[test]
    fn the_settings_move_a_command_to_other_keys() {
        let mut keymap = Keymap::default();
        keymap.set(Command::Save, vec![chord("Ctrl+Alt+S")]);
        keymap.set(Command::Focus, vec![chord("Ctrl+S")]);
        assert_eq!(keymap.text(Command::Save), "Ctrl+Alt+S");
        assert_eq!(
            press(&keymap, &[CTRL], KeyCode::KeyS, "s"),
            [Command::Focus]
        );
        assert_eq!(
            press(&keymap, &[CTRL, KeyCode::AltLeft], KeyCode::KeyS, "s"),
            [Command::Save]
        );
        assert_eq!(press(&keymap, &[], KeyCode::KeyF, "f"), []);
        // two commands on a chord both fire, the settings say so
        keymap.set(Command::Build, vec![chord("Ctrl+S")]);
        assert_eq!(keymap.shared(Command::Build), [Command::Focus]);
        // no keys at all
        keymap.set(Command::Play, Vec::new());
        assert_eq!(press(&keymap, &[], KeyCode::F5, ""), []);
        assert_eq!(keymap.text(Command::Play), "");
        // back at the start nothing is kept
        for command in Command::ALL {
            keymap.set(command, Keymap::defaults(command));
        }
        assert_eq!(keymap, Keymap::default());
    }

    #[test]
    fn the_file_keeps_what_was_changed_and_forgives_what_it_does_not_know() {
        let mut keymap = Keymap::default();
        keymap.set(Command::Save, vec![chord("Ctrl+Alt+S"), chord("F2")]);
        keymap.set(Command::Play, Vec::new());
        let text = ron::to_string(&keymap).unwrap();
        assert_eq!(text, r#"{"play":[],"save":["Ctrl+Alt+S","F2"]}"#);
        assert_eq!(ron::from_str::<Keymap>(&text).unwrap(), keymap);

        let odd = r#"{"dance":["Ctrl+D"],"save":["Ctrl+Dragon"],"focus":["G","Hyper+G"]}"#;
        let read = ron::from_str::<Keymap>(odd).unwrap();
        assert_eq!(read.text(Command::Save), "Ctrl+S");
        assert_eq!(read.chords(Command::Focus), [chord("G")]);
    }

    #[test]
    fn a_press_in_the_settings_is_a_chord() {
        let event = |key, physical_key, ctrl| egui::Event::Key {
            key,
            physical_key,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers {
                ctrl,
                ..Default::default()
            },
        };
        let read = |event: egui::Event| {
            let mut input = egui::InputState::default();
            input.events.push(event);
            captured(&input)
        };
        // a letter is the one that is printed, whatever the place of the key
        let z = read(event(egui::Key::Z, Some(egui::Key::Y), true));
        assert_eq!(z, Some(Captured::Chord(chord("Ctrl+Z"))));
        // everything else is the place
        let one = read(event(egui::Key::Num1, Some(egui::Key::Num1), false));
        assert_eq!(one, Some(Captured::Chord(chord("1"))));
        let escape = read(event(egui::Key::Escape, None, false));
        assert_eq!(escape, Some(Captured::Cancelled));
        assert_eq!(captured(&egui::InputState::default()), None);
    }
}
