//! Hands files and folders to other programs: text to the text editor of the
//! settings or of the system, the rest to what the system opens it with.
//!
//! An editor that lives in a terminal (vim, nano, helix, ...) gets a terminal
//! of its own: started from the editor it would have none and quit at once.

use std::path::Path;
use std::process::Command;

/// Files that are text and go to the text editor.
const TEXT: &[&str] = &[
    "wesl", "wgsl", "glsl", "vert", "frag", "rs", "ron", "json", "toml", "txt", "md", "csv", "tsv",
    "lua", "js", "ts", "html", "css", "xml", "yaml", "yml", "ini", "cfg", "sh",
];

/// Editors that need a terminal to show anything.
const IN_TERMINAL: &[&str] = &[
    "vi",
    "vim",
    "nvim",
    "nano",
    "micro",
    "hx",
    "helix",
    "kak",
    "emacs -nw",
    "ne",
    "joe",
    "mg",
];

/// Terminals and how each is told what to run, the first one found is taken.
const TERMINALS: &[(&str, &[&str])] = &[
    ("ghostty", &["-e"]),
    ("kitty", &[]),
    ("wezterm", &["start", "--"]),
    ("alacritty", &["-e"]),
    ("foot", &[]),
    ("konsole", &["-e"]),
    ("gnome-terminal", &["--"]),
    ("xfce4-terminal", &["-x"]),
    ("xterm", &["-e"]),
];

/// Whether a file goes to the text editor.
pub fn is_text(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let name = name.to_ascii_lowercase();
    TEXT.iter().any(|ext| name.ends_with(&format!(".{ext}")))
}

/// Splits a command like a shell does with quotes, nothing else.
fn words(command: &str) -> Vec<String> {
    let (mut words, mut word, mut quote, mut any) = (Vec::new(), String::new(), None, false);
    for c in command.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                any = true;
            }
            (None, c) if c.is_whitespace() => {
                if any || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                any = false;
            }
            (None, c) => word.push(c),
        }
    }
    if any || !word.is_empty() {
        words.push(word);
    }
    words
}

/// A command with the file put in: where it says `{file}`, else at the end.
fn with_file(command: &str, file: &str) -> Vec<String> {
    let mut words = words(command);
    if words.iter().any(|word| word.contains("{file}")) {
        for word in &mut words {
            *word = word.replace("{file}", file);
        }
    } else if !words.is_empty() {
        words.push(file.to_owned());
    }
    words
}

fn needs_terminal(command: &[String]) -> bool {
    let Some(program) = command.first() else {
        return false;
    };
    let name = Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(program);
    let with_flag = |entry: &&str| match entry.split_once(' ') {
        Some((editor, flag)) => name == editor && command.iter().any(|word| word == flag),
        None => name == *entry,
    };
    IN_TERMINAL.iter().any(with_flag)
}

/// What the system gives: `$VISUAL`, `$TERMINAL`, and whether a program is there.
pub struct System<'a> {
    pub var: &'a dyn Fn(&str) -> Option<String>,
    pub has: &'a dyn Fn(&str) -> bool,
}

impl System<'_> {
    fn real() -> System<'static> {
        System {
            var: &|name| {
                std::env::var(name)
                    .ok()
                    .filter(|value| !value.trim().is_empty())
            },
            has: &|program| which(program),
        }
    }
}

fn which(program: &str) -> bool {
    if program.contains('/') {
        return Path::new(program).is_file();
    }
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| dir.join(program).is_file())
}

/// A terminal that runs `command`, none when there is no terminal to be found.
fn in_terminal(command: Vec<String>, system: &System) -> Option<Vec<String>> {
    let wanted = (system.var)("TERMINAL");
    let known = |name: &str| TERMINALS.iter().find(|(terminal, _)| *terminal == name);
    let chosen = wanted
        .as_deref()
        .and_then(|wanted| {
            let name = Path::new(wanted).file_name()?.to_str()?;
            Some((
                wanted.to_owned(),
                known(name).map_or(&["-e"][..], |(_, run)| *run),
            ))
        })
        .filter(|(terminal, _)| (system.has)(terminal))
        .or_else(|| {
            (TERMINALS.iter())
                .find(|(terminal, _)| (system.has)(terminal))
                .map(|(terminal, run)| ((*terminal).to_owned(), *run))
        })?;
    let (terminal, run) = chosen;
    let mut line = vec![terminal];
    line.extend(run.iter().map(|word| (*word).to_owned()));
    line.extend(command);
    Some(line)
}

/// The command line that opens a text file, none for the opener of the system.
///
/// `setting` is the text editor of the settings; empty takes `$VISUAL`, then
/// `$EDITOR`. One that lives in a terminal is started in one.
pub fn text_command(file: &str, setting: &str, system: &System) -> Option<Vec<String>> {
    let chosen = Some(setting.trim().to_owned())
        .filter(|setting| !setting.is_empty())
        .or_else(|| (system.var)("VISUAL"))
        .or_else(|| (system.var)("EDITOR"))?;
    let command = with_file(&chosen, file);
    if command.is_empty() {
        return None;
    }
    if needs_terminal(&command) {
        return in_terminal(command, system);
    }
    Some(command)
}

/// The program the system opens a file or a folder with.
fn system_opener() -> &'static str {
    if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    }
}

fn spawn(line: &[String]) -> std::io::Result<()> {
    let (program, args) = line.split_first().ok_or(std::io::ErrorKind::InvalidInput)?;
    Command::new(program).args(args).spawn().map(|_| ())
}

/// Opens a file: text in the text editor, the rest as the system would.
pub fn open_file(path: &Path, text_editor: &str) -> Result<(), String> {
    let file = path.to_string_lossy();
    let line = if is_text(path) {
        text_command(&file, text_editor, &System::real())
    } else {
        None
    };
    let line = line.unwrap_or_else(|| vec![system_opener().to_owned(), file.into_owned()]);
    spawn(&line).map_err(|error| format!("could not open {}: {error}", path.display()))
}

/// Shows a folder in the file manager.
pub fn reveal(folder: &Path) -> std::io::Result<()> {
    Command::new(system_opener())
        .arg(folder)
        .spawn()
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system<'a>(
        vars: &'a [(&'a str, &'a str)],
        programs: &'a [&'a str],
    ) -> (
        impl Fn(&str) -> Option<String> + 'a,
        impl Fn(&str) -> bool + 'a,
    ) {
        let var = move |name: &str| {
            (vars.iter())
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        };
        let has = move |program: &str| programs.contains(&program);
        (var, has)
    }

    fn line(file: &str, setting: &str, vars: &[(&str, &str)], programs: &[&str]) -> Option<String> {
        let (var, has) = system(vars, programs);
        let system = System {
            var: &var,
            has: &has,
        };
        text_command(file, setting, &system).map(|line| line.join(" "))
    }

    #[test]
    fn a_shader_is_text_and_a_model_is_not() {
        assert!(is_text(Path::new("shaders/water.wesl")));
        assert!(is_text(Path::new("maps/main.map.ron")));
        assert!(is_text(Path::new("README.MD")));
        assert!(!is_text(Path::new("models/tree.glb")));
        assert!(!is_text(Path::new("textures/bark.png")));
    }

    #[test]
    fn vim_gets_a_terminal() {
        // what went wrong: vim was started without one and quit at once
        let vars = [("EDITOR", "nvim"), ("TERMINAL", "ghostty")];
        assert_eq!(
            line("/p/a.wesl", "", &vars, &["ghostty", "nvim"]).as_deref(),
            Some("ghostty -e nvim /p/a.wesl")
        );
        // no $TERMINAL: the first terminal that is there
        assert_eq!(
            line("/p/a.wesl", "", &[("EDITOR", "vim")], &["wezterm", "xterm"]).as_deref(),
            Some("wezterm start -- vim /p/a.wesl")
        );
        // a terminal nobody knows is told with -e
        let vars = [("EDITOR", "/usr/bin/hx"), ("TERMINAL", "myterm")];
        assert_eq!(
            line("/p/a.wesl", "", &vars, &["myterm"]).as_deref(),
            Some("myterm -e /usr/bin/hx /p/a.wesl")
        );
        // emacs only needs one with -nw
        assert_eq!(
            line("/p/a.wesl", "emacs", &[], &["xterm"]).as_deref(),
            Some("emacs /p/a.wesl")
        );
        assert_eq!(
            line("/p/a.wesl", "emacs -nw", &[], &["xterm"]).as_deref(),
            Some("xterm -e emacs -nw /p/a.wesl")
        );
    }

    #[test]
    fn the_setting_comes_before_the_system() {
        let vars = [("VISUAL", "nvim"), ("EDITOR", "nano"), ("TERMINAL", "foot")];
        let programs = ["foot"];
        assert_eq!(
            line("/p/a.ron", "code --wait", &vars, &programs).as_deref(),
            Some("code --wait /p/a.ron")
        );
        // where the file goes can be said
        assert_eq!(
            line("/p/my file.ron", "zed '{file}' --new", &vars, &programs).as_deref(),
            Some("zed /p/my file.ron --new")
        );
        // $VISUAL before $EDITOR
        assert_eq!(
            line("/p/a.ron", "  ", &vars, &programs).as_deref(),
            Some("foot nvim /p/a.ron")
        );
        // nothing set: the opener of the system
        assert_eq!(line("/p/a.ron", "", &[], &programs), None);
        // a terminal editor without any terminal: the opener of the system too
        assert_eq!(line("/p/a.ron", "vim", &[], &[]), None);
    }

    #[test]
    fn quotes_keep_spaces() {
        assert_eq!(
            words(r#"  "/opt/My Editor/edit" -n 'a b'  "" "#),
            ["/opt/My Editor/edit", "-n", "a b", ""]
        );
    }
}
