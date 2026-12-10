//! Lines the preloading editor reports to the launcher that started it.
//!
//! The editor writes them to its stdout, the launcher reads them from the pipe
//! and keeps its window open until the editor shows its own.

use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        Mutex,
        mpsc::{Receiver, TryRecvError, channel},
    },
};

/// Starts every line of the protocol, so other output never looks like one.
const PREFIX: &str = "\x1emge ";

/// Flag of an editor that reports to a launcher.
pub const FLAG: &str = "--handoff";

#[derive(Debug, Clone, PartialEq)]
pub enum Report {
    /// Overall progress from 0 to 1 and what is loading.
    Stage {
        progress: f32,
        label: String,
    },
    /// Everything is loaded, the window opens next.
    Ready,
    /// The window of the editor is on screen.
    Shown,
    Error(String),
}

/// One line without its line break.
pub fn format(report: &Report) -> String {
    let flat = |text: &str| text.replace(['\n', '\r'], " ");
    match report {
        Report::Stage { progress, label } => {
            format!(
                "{PREFIX}stage {:.4} {}",
                progress.clamp(0.0, 1.0),
                flat(label)
            )
        }
        Report::Ready => format!("{PREFIX}ready"),
        Report::Shown => format!("{PREFIX}shown"),
        Report::Error(text) => format!("{PREFIX}error {}", flat(text)),
    }
}

pub fn parse(line: &str) -> Option<Report> {
    let line = line.trim_end_matches(['\n', '\r']).strip_prefix(PREFIX)?;
    let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
    match word {
        "stage" => {
            let (progress, label) = rest.split_once(' ').unwrap_or((rest, ""));
            let progress: f32 = progress.parse().ok()?;
            Some(Report::Stage {
                progress: progress.clamp(0.0, 1.0),
                label: label.to_owned(),
            })
        }
        "ready" => Some(Report::Ready),
        "shown" => Some(Report::Shown),
        "error" => Some(Report::Error(rest.to_owned())),
        _ => None,
    }
}

/// Reports to the launcher. A launcher that is gone must not stop the editor.
pub fn emit(report: &Report) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", format(report));
    let _ = out.flush();
}

/// What the launcher learns about the editor it started.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Report(Report),
    /// The editor ended, with its exit code if it has one.
    Exited(Option<i32>),
}

/// An editor that loads a project in the background.
pub struct Loader {
    /// Gone once the editor was handed over.
    child: Option<Child>,
    reports: Mutex<Receiver<Report>>,
    exited: bool,
}

impl Loader {
    pub fn start(path: &Path, map: Option<&str>) -> std::io::Result<Self> {
        let mut command = Command::new(std::env::current_exe()?);
        command.arg(path);
        if let Some(map) = map {
            command.arg(map);
        }
        let mut child = command.arg(FLAG).stdout(Stdio::piped()).spawn()?;
        let (sender, receiver) = channel();
        if let Some(stdout) = child.stdout.take() {
            // keeps draining after the hand over, so the editor never blocks
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    match parse(&line) {
                        Some(report) => {
                            let _ = sender.send(report);
                        }
                        None => {
                            let _ = writeln!(std::io::stdout().lock(), "{line}");
                        }
                    }
                }
            });
        }
        Ok(Self {
            child: Some(child),
            reports: Mutex::new(receiver),
            exited: false,
        })
    }

    /// Everything that happened since the last call.
    pub fn poll(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        let mut closed = false;
        if let Ok(reports) = self.reports.lock() {
            loop {
                match reports.try_recv() {
                    Ok(report) => events.push(Event::Report(report)),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        closed = true;
                        break;
                    }
                }
            }
        }
        if let Some(child) = self.child.as_mut().filter(|_| !self.exited) {
            match child.try_wait() {
                Ok(Some(status)) => {
                    self.exited = true;
                    events.push(Event::Exited(status.code()));
                }
                // a closed pipe without an exit is an editor that still runs
                Ok(None) => {}
                Err(_) if closed => {
                    self.exited = true;
                    events.push(Event::Exited(None));
                }
                Err(_) => {}
            }
        }
        events
    }

    /// The running editor, for the launcher to wait on.
    pub fn into_child(mut self) -> Option<Child> {
        self.child.take()
    }
}

/// An editor that was not handed over ends with its loader.
impl Drop for Loader {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_survive_a_round_trip() {
        let reports = [
            Report::Stage {
                progress: 0.25,
                label: "loading assets 3 of 12".into(),
            },
            Report::Stage {
                progress: 1.0,
                label: String::new(),
            },
            Report::Ready,
            Report::Shown,
            Report::Error("no such map".into()),
        ];
        for report in reports {
            assert_eq!(parse(&format(&report)), Some(report));
        }
    }

    #[test]
    fn other_output_is_not_a_report() {
        assert_eq!(parse("stage 0.5 loading"), None);
        assert_eq!(parse("\x1emge unknown"), None);
        assert_eq!(parse("\x1emge stage half loading"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn reports_stay_on_one_line_and_in_range() {
        let line = format(&Report::Error("first\nsecond".into()));
        assert!(!line.contains('\n'));
        assert_eq!(parse(&line), Some(Report::Error("first second".into())));
        let line = format(&Report::Stage {
            progress: 7.0,
            label: "x".into(),
        });
        assert_eq!(
            parse(&line),
            Some(Report::Stage {
                progress: 1.0,
                label: "x".into()
            })
        );
    }
}
