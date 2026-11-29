//! One operator command painted as a row above the facts row.
//!
//! The contract is deliberately small: the Session's public state arrives on
//! stdin as JSON, the first non-empty line of stdout becomes the row, and
//! nothing is written back into the Session. Backgrounding it keeps a slow
//! program off the frame loop; the deadline kills it so a hung script cannot
//! accumulate processes.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

/// A dashboard row is one line; read enough for it and stop, so a chatty
/// program cannot fill memory through the pipe.
const MAX_BYTES: usize = 4 * 1024;
const MAX_CHARS: usize = 240;

pub struct Runner {
    jobs: Sender<String>,
    results: Receiver<String>,
    interval: Duration,
    ran_at: Instant,
}

impl Runner {
    pub fn new(config: &crate::config::StatusLineConfig) -> Self {
        let (jobs, incoming) = mpsc::channel::<String>();
        let (outgoing, results) = mpsc::channel::<String>();
        let command = config.command.clone();
        let timeout = Duration::from_millis(config.timeout_ms);
        std::thread::spawn(move || {
            while let Ok(input) = incoming.recv() {
                if let Some(line) = run(&command, &input, timeout) {
                    if outgoing.send(line).is_err() {
                        break;
                    }
                }
            }
        });
        let interval = Duration::from_millis(config.interval_ms);
        Self {
            jobs,
            results,
            // Due at once, so the first frame carries the operator's row.
            ran_at: Instant::now() - interval,
            interval,
        }
    }

    pub fn due(&self) -> bool {
        self.ran_at.elapsed() >= self.interval
    }

    /// How long until the next run, for the loop's wake-up.
    pub fn remaining(&self) -> Duration {
        self.interval.saturating_sub(self.ran_at.elapsed())
    }

    pub fn refresh(&mut self, input: &str) {
        self.ran_at = Instant::now();
        // A closed worker means the thread is gone; the row simply stops
        // updating instead of taking the UI down.
        let _ = self.jobs.send(input.to_string());
    }

    /// The newest finished row, if one arrived since the last call.
    pub fn poll(&mut self) -> Option<String> {
        self.results.try_recv().ok()
    }
}

/// Run one command with `input` on stdin. `None` means it failed, timed out,
/// or printed nothing; the previous row stays as it was.
fn run(command: &str, input: &str, timeout: Duration) -> Option<String> {
    // `sh -c` is the operator's shell everywhere but Windows, where the
    // configured command follows cmd.exe's quoting instead.
    let mut process = if cfg!(windows) {
        let mut process = Command::new("cmd");
        process.arg("/C").arg(command);
        process
    } else {
        let mut process = Command::new("sh");
        process.arg("-c").arg(command);
        process
    };
    let mut child = process
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        // Dropping the handle closes the pipe, so a program that reads to EOF
        // is not left waiting on us.
        let _ = stdin.write_all(input.as_bytes());
    }
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                let mut output = String::new();
                if let Some(stdout) = child.stdout.as_mut() {
                    let _ = stdout.take(MAX_BYTES as u64).read_to_string(&mut output);
                }
                return first_line(&output);
            }
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => return None,
        }
    }
}

/// The first non-empty line, trimmed, with control characters dropped and a
/// hard cap. ANSI styling is not interpreted: a row is text, not a screen.
fn first_line(output: &str) -> Option<String> {
    output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| {
            line.chars()
                .filter(|c| !c.is_control())
                .take(MAX_CHARS)
                .collect()
        })
        .filter(|line: &String| !line.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_non_empty_line_is_the_row() {
        assert_eq!(first_line("\n  \nhello\nsecond"), Some("hello".to_string()));
        assert_eq!(first_line("one line"), Some("one line".to_string()));
        assert_eq!(first_line("\n \n"), None);
        assert_eq!(first_line(""), None);
    }

    #[test]
    fn control_characters_are_dropped_and_the_row_is_capped() {
        let line = first_line("a\x1b[31mb\u{7}c").unwrap();
        assert_eq!(line, "a[31mbc");
        let line = first_line(&"x".repeat(500)).unwrap();
        assert_eq!(line.chars().count(), MAX_CHARS);
    }

    #[test]
    fn stdin_reaches_the_command_and_output_comes_back() {
        let line = run("cat", "{\"session\":\"ses_1\"}", Duration::from_secs(2)).unwrap();
        assert_eq!(line, "{\"session\":\"ses_1\"}");
    }

    #[test]
    fn a_failed_command_or_a_timeout_yields_no_row() {
        assert_eq!(run("exit 3", "", Duration::from_secs(2)), None);
        let started = Instant::now();
        assert_eq!(
            run("sleep 5; echo late", "", Duration::from_millis(120)),
            None
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the deadline kills the process instead of waiting for it"
        );
    }
}
