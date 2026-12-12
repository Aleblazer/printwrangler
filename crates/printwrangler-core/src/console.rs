//! A printer's G-code console: Moonraker's stored history, then live
//! responses, kept to the last `MAX_LINES`. The panel reads it incrementally,
//! by generation and sequence number.

use std::collections::VecDeque;

use serde::Serialize;

pub const MAX_LINES: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LineKind {
    /// A command someone sent.
    Command,
    Response,
    /// Klipper's `!!` lines.
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Line {
    pub seq: u64,
    /// Unix seconds.
    pub time: f64,
    pub kind: LineKind,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct Console {
    lines: VecDeque<Line>,
    next_seq: u64,
    /// Bumped when the history is replaced, e.g. after reconnecting, so a
    /// reader knows to start over.
    generation: u64,
    unseen_errors: u32,
    open: bool,
}

/// What changed since a reader last looked.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Since {
    /// The reader's lines are stale: drop them and use these.
    pub reset: bool,
    pub generation: u64,
    pub lines: Vec<Line>,
}

pub fn classify(text: &str, command: bool) -> LineKind {
    if command {
        LineKind::Command
    } else if text.trim_start().starts_with("!!") {
        LineKind::Error
    } else {
        LineKind::Response
    }
}

impl Console {
    /// Replaces everything with Moonraker's stored history:
    /// (time, was a command, text), oldest first.
    pub fn replace(&mut self, history: impl IntoIterator<Item = (f64, bool, String)>) {
        self.lines.clear();
        self.generation += 1;
        for (time, command, text) in history {
            self.append(time, command, text);
        }
    }

    /// A new line. Errors count as unseen while the panel is closed.
    pub fn push(&mut self, time: f64, command: bool, text: String) {
        if !self.open && classify(&text, command) == LineKind::Error {
            self.unseen_errors += 1;
        }
        self.append(time, command, text);
    }

    fn append(&mut self, time: f64, command: bool, text: String) {
        self.next_seq += 1;
        self.lines.push_back(Line {
            seq: self.next_seq,
            time,
            kind: classify(&text, command),
            text,
        });
        while self.lines.len() > MAX_LINES {
            self.lines.pop_front();
        }
    }

    /// Lines after `seq`, or everything when `generation` is out of date or
    /// lines the reader hasn't seen were already dropped.
    pub fn since(&self, generation: u64, seq: u64) -> Since {
        let oldest = self.lines.front().map_or(self.next_seq + 1, |l| l.seq);
        let reset = generation != self.generation || seq + 1 < oldest || seq > self.next_seq;
        let from = if reset { 0 } else { seq };
        Since {
            reset,
            generation: self.generation,
            lines: self
                .lines
                .iter()
                .filter(|l| l.seq > from)
                .cloned()
                .collect(),
        }
    }

    /// While open, errors are seen as they arrive.
    pub fn set_open(&mut self, open: bool) {
        self.open = open;
        if open {
            self.unseen_errors = 0;
        }
    }

    pub fn unseen_errors(&self) -> u32 {
        self.unseen_errors
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn last_seq(&self) -> u64 {
        self.next_seq
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(s: &Since) -> Vec<&str> {
        s.lines.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn history_then_live() {
        let mut c = Console::default();
        c.replace(vec![
            (1.0, true, "G28".into()),
            (2.0, false, "// homing".into()),
        ]);
        let all = c.since(0, 0);
        assert!(all.reset);
        assert_eq!(texts(&all), ["G28", "// homing"]);
        assert_eq!(all.lines[0].kind, LineKind::Command);

        c.push(3.0, false, "!! Move out of range".into());
        let new = c.since(all.generation, all.lines[1].seq);
        assert!(!new.reset);
        assert_eq!(texts(&new), ["!! Move out of range"]);
        assert_eq!(new.lines[0].kind, LineKind::Error);
        // History doesn't count as unseen; live errors do.
        assert_eq!(c.unseen_errors(), 1);
        c.set_open(true);
        assert_eq!(c.unseen_errors(), 0);
        c.push(4.0, false, "!! again".into());
        assert_eq!(c.unseen_errors(), 0);
    }

    #[test]
    fn replacing_resets_readers() {
        let mut c = Console::default();
        c.replace(vec![(1.0, false, "a".into())]);
        let first = c.since(0, 0);
        c.replace(vec![(1.0, false, "b".into())]);
        let after = c.since(first.generation, first.lines[0].seq);
        assert!(after.reset);
        assert_eq!(texts(&after), ["b"]);
    }

    #[test]
    fn keeps_the_last_lines() {
        let mut c = Console::default();
        for i in 0..MAX_LINES + 10 {
            c.push(i as f64, false, format!("{i}"));
        }
        let all = c.since(c.generation(), 0);
        assert!(all.reset); // what the reader wants is gone
        assert_eq!(all.lines.len(), MAX_LINES);
        assert_eq!(all.lines[0].text, "10");
        let none = c.since(c.generation(), c.last_seq());
        assert!(!none.reset && none.lines.is_empty());
    }
}
