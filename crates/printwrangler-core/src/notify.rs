//! When a printer deserves a desktop notification: a print that finishes,
//! pauses, fails, or loses its connection. Only changes seen while watching
//! count, so starting the app or reconnecting never notifies about the past.

use std::time::{Duration, Instant};

use crate::config::Options;

/// How long a printer must stay unreachable mid-print before it counts as lost.
pub const LOST_AFTER: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Finished,
    Paused,
    Failed,
    ConnectionLost,
}

impl Kind {
    pub fn enabled(self, options: &Options) -> bool {
        match self {
            Kind::Finished => options.notify_finished,
            Kind::Paused => options.notify_paused,
            Kind::Failed => options.notify_failed,
            Kind::ConnectionLost => options.notify_connection_lost,
        }
    }

    /// Needs attention rather than being good news.
    pub fn urgent(self) -> bool {
        matches!(self, Kind::Failed | Kind::ConnectionLost)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub kind: Kind,
    pub title: String,
    pub body: String,
}

/// Follows one printer's print state.
#[derive(Debug, Clone, Default)]
pub struct Watch {
    /// The state last seen while connected. Kept while offline, so a print
    /// that finished while we couldn't see it is still reported.
    last: Option<String>,
    filename: String,
    lost_since: Option<Instant>,
    lost_reported: bool,
}

fn active(state: &str) -> bool {
    matches!(state, "printing" | "paused")
}

fn file_label(filename: &str) -> String {
    let name = filename.rsplit('/').next().unwrap_or(filename);
    name.strip_suffix(".gcode").unwrap_or(name).to_owned()
}

impl Watch {
    /// A status from a connected printer: `state` as `Summary::state` gives it.
    pub fn status(
        &mut self,
        printer: &str,
        state: &str,
        filename: &str,
        message: &str,
    ) -> Option<Notice> {
        self.lost_since = None;
        // Moonraker without a Klipper connection yet, e.g. just after Moonraker
        // restarts: says nothing about the print, so it isn't a change.
        if matches!(state, "startup" | "disconnected" | "unknown") {
            return None;
        }
        let was = self.last.replace(state.to_owned());
        if !filename.is_empty() {
            self.filename = filename.to_owned();
        }
        let was = was.filter(|w| active(w))?;
        if was == state {
            return None;
        }
        let file = file_label(&self.filename);
        let detail = |fallback: &str| {
            if !message.is_empty() {
                message.to_owned()
            } else if !file.is_empty() {
                file.clone()
            } else {
                fallback.to_owned()
            }
        };
        let notice = |kind, title: String, body: String| Some(Notice { kind, title, body });
        match state {
            "complete" => notice(
                Kind::Finished,
                format!("{printer} finished printing"),
                file.clone(),
            ),
            "paused" => notice(Kind::Paused, format!("{printer} paused"), detail("")),
            "printing" => None, // resumed
            "cancelled" => notice(
                Kind::Failed,
                format!("{printer}: print cancelled"),
                file.clone(),
            ),
            "error" => notice(Kind::Failed, format!("{printer}: print failed"), detail("")),
            // e.g. after a firmware restart someone asked for.
            "standby" => None,
            // Klipper itself stopped: shutdown or error.
            _ => notice(
                Kind::Failed,
                format!("{printer}: Klipper stopped mid-print"),
                detail(&format!("Klipper is {state}")),
            ),
        }
    }

    /// The connection dropped. Reported by `check_lost` if it stays down.
    pub fn offline(&mut self, now: Instant) {
        if self.lost_since.is_none() {
            self.lost_since = Some(now);
            self.lost_reported = false;
        }
    }

    /// Call regularly. Reports a print-time disconnection once it has lasted
    /// `LOST_AFTER`.
    pub fn check_lost(&mut self, printer: &str, error: &str, now: Instant) -> Option<Notice> {
        let since = self.lost_since?;
        if self.lost_reported || now.duration_since(since) < LOST_AFTER {
            return None;
        }
        self.lost_reported = true;
        if !self.last.as_deref().is_some_and(active) {
            return None;
        }
        let file = file_label(&self.filename);
        Some(Notice {
            kind: Kind::ConnectionLost,
            title: format!("Lost connection to {printer}"),
            body: if file.is_empty() {
                error.to_owned()
            } else {
                format!("While printing {file}: {error}")
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_on_first_sight() {
        let mut w = Watch::default();
        assert_eq!(w.status("V", "complete", "a.gcode", ""), None);
        assert_eq!(w.status("V", "standby", "", ""), None);
    }

    #[test]
    fn a_print_that_pauses_resumes_and_finishes() {
        let mut w = Watch::default();
        w.status("Voron", "standby", "", "");
        assert_eq!(w.status("Voron", "printing", "parts/clip.gcode", ""), None);
        let n = w.status("Voron", "paused", "", "Filament runout").unwrap();
        assert_eq!((n.kind, n.body.as_str()), (Kind::Paused, "Filament runout"));
        assert_eq!(w.status("Voron", "printing", "", ""), None);
        // Repeats of the same state say nothing.
        assert_eq!(w.status("Voron", "printing", "", ""), None);
        let n = w.status("Voron", "complete", "", "").unwrap();
        assert_eq!(n.kind, Kind::Finished);
        assert_eq!(n.title, "Voron finished printing");
        assert_eq!(n.body, "clip");
        assert!(!n.kind.urgent());
    }

    #[test]
    fn failures() {
        let mut w = Watch::default();
        w.status("Z", "printing", "x.gcode", "");
        let n = w
            .status("Z", "shutdown", "", "MCU 'mcu' shutdown: Timer too close")
            .unwrap();
        assert_eq!(n.kind, Kind::Failed);
        assert_eq!(n.body, "MCU 'mcu' shutdown: Timer too close");
        assert!(n.kind.urgent());

        let mut w = Watch::default();
        w.status("Z", "printing", "x.gcode", "");
        assert_eq!(
            w.status("Z", "cancelled", "", "").unwrap().kind,
            Kind::Failed
        );
    }

    #[test]
    fn moonraker_restarts_are_not_failures() {
        let mut w = Watch::default();
        w.status("Z", "printing", "x.gcode", "");
        assert_eq!(w.status("Z", "startup", "", "Klipper is startup"), None);
        assert_eq!(w.status("Z", "disconnected", "", ""), None);
        assert_eq!(w.status("Z", "printing", "", ""), None);
        assert_eq!(
            w.status("Z", "complete", "", "").unwrap().kind,
            Kind::Finished
        );
    }

    #[test]
    fn finished_while_offline_is_still_reported() {
        let mut w = Watch::default();
        let t = Instant::now();
        w.status("U1", "printing", "cube.gcode", "");
        w.offline(t);
        assert_eq!(
            w.check_lost("U1", "timed out", t + Duration::from_secs(5)),
            None
        );
        // Back before LOST_AFTER: no lost-connection notice, but the finish counts.
        let n = w.status("U1", "complete", "cube.gcode", "").unwrap();
        assert_eq!(n.kind, Kind::Finished);
        assert_eq!(w.check_lost("U1", "", t + Duration::from_secs(60)), None);
    }

    #[test]
    fn connection_lost_once_and_only_mid_print() {
        let mut w = Watch::default();
        let t = Instant::now();
        w.status("U1", "printing", "cube.gcode", "");
        w.offline(t);
        w.offline(t + Duration::from_secs(10)); // retries don't restart the clock
        let n = w
            .check_lost("U1", "connection refused", t + LOST_AFTER)
            .unwrap();
        assert_eq!(n.kind, Kind::ConnectionLost);
        assert_eq!(n.body, "While printing cube: connection refused");
        assert_eq!(w.check_lost("U1", "", t + LOST_AFTER * 3), None);

        let mut idle = Watch::default();
        idle.status("Z", "standby", "", "");
        idle.offline(t);
        assert_eq!(idle.check_lost("Z", "", t + LOST_AFTER * 2), None);
    }

    #[test]
    fn options_gate_kinds() {
        let mut o = Options::default();
        assert!(Kind::Paused.enabled(&o));
        o.notify_paused = false;
        assert!(!Kind::Paused.enabled(&o));
    }
}
