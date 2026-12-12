//! Klipper printer objects as Moonraker reports them, merged from the initial
//! subscription reply and later `notify_status_update` diffs, and boiled down
//! to what a tile shows.

use serde::Serialize;
use serde_json::{Map, Value};

/// Objects every tile needs. Extruders and the bed are added from
/// `printer.objects.list`, since toolchangers have several extruders.
const BASE_OBJECTS: &[&str] = &[
    "webhooks",
    "print_stats",
    "display_status",
    "virtual_sdcard",
    "toolhead",
];

/// What to pass to `printer.objects.subscribe`, given `printer.objects.list`.
pub fn subscribe_objects(available: &[String]) -> Vec<String> {
    let mut out: Vec<String> = BASE_OBJECTS.iter().map(|s| (*s).to_owned()).collect();
    for name in available {
        let extruder = name == "extruder"
            || name
                .strip_prefix("extruder")
                .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
        if (extruder || name == "heater_bed") && !out.contains(name) {
            out.push(name.clone());
        }
    }
    out
}

#[derive(Debug, Clone, Default)]
pub struct PrinterStatus {
    objects: Map<String, Value>,
}

impl PrinterStatus {
    /// Applies a full status or a diff. Klipper diffs carry whole top-level
    /// fields, so a shallow merge per object is enough.
    pub fn apply(&mut self, status: &Value) {
        let Some(status) = status.as_object() else {
            return;
        };
        for (object, fields) in status {
            let entry = self
                .objects
                .entry(object.clone())
                .or_insert_with(|| Value::Object(Map::new()));
            if let (Some(entry), Some(fields)) = (entry.as_object_mut(), fields.as_object()) {
                for (k, v) in fields {
                    entry.insert(k.clone(), v.clone());
                }
            }
        }
    }

    pub fn clear(&mut self) {
        self.objects.clear();
    }

    fn get(&self, object: &str, field: &str) -> Option<&Value> {
        self.objects.get(object)?.get(field)
    }

    fn f64(&self, object: &str, field: &str) -> Option<f64> {
        self.get(object, field)?.as_f64()
    }

    fn str(&self, object: &str, field: &str) -> Option<&str> {
        self.get(object, field)?.as_str()
    }

    fn heater(&self, object: &str) -> Option<Heater> {
        Some(Heater {
            temperature: self.f64(object, "temperature")?,
            target: self.f64(object, "target").unwrap_or(0.0),
        })
    }

    pub fn summary(&self) -> Summary {
        let klippy = self.str("webhooks", "state").unwrap_or("unknown");
        let state = if klippy == "ready" {
            self.str("print_stats", "state").unwrap_or("standby")
        } else {
            klippy
        };
        let message = if klippy == "ready" {
            self.str("print_stats", "message")
        } else {
            self.str("webhooks", "state_message")
        }
        .unwrap_or("")
        .trim()
        .to_owned();

        let progress = self
            .f64("display_status", "progress")
            .filter(|p| *p > 0.0)
            .or_else(|| self.f64("virtual_sdcard", "progress"))
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        let print_duration = self.f64("print_stats", "print_duration").unwrap_or(0.0);
        let total_duration = self.f64("print_stats", "total_duration").unwrap_or(0.0);
        let active = matches!(state, "printing" | "paused");

        let info = self.get("print_stats", "info");
        let layer = |k: &str| info.and_then(|i| i.get(k)).and_then(Value::as_u64);

        let tool = self
            .str("toolhead", "extruder")
            .filter(|t| !t.is_empty())
            .unwrap_or("extruder");

        Summary {
            state: state.to_owned(),
            message,
            filename: self.str("print_stats", "filename").unwrap_or("").to_owned(),
            progress,
            print_duration,
            total_duration,
            eta: if active {
                file_eta(progress, print_duration)
            } else {
                None
            },
            layer: layer("current_layer"),
            total_layers: layer("total_layer"),
            tool: tool.to_owned(),
            nozzle: self.heater(tool),
            bed: self.heater("heater_bed"),
        }
    }
}

/// Seconds left, from how long printing took to reach `progress`.
/// The same estimate Mainsail calls "file"; slicer estimates come later.
pub fn file_eta(progress: f64, print_duration: f64) -> Option<f64> {
    (progress > 0.001 && print_duration > 0.0)
        .then(|| (print_duration / progress - print_duration).max(0.0))
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Heater {
    pub temperature: f64,
    pub target: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    /// Klippy state when not ready (startup, shutdown, error), else the print
    /// state (standby, printing, paused, complete, cancelled, error).
    pub state: String,
    pub message: String,
    pub filename: String,
    pub progress: f64,
    pub print_duration: f64,
    pub total_duration: f64,
    pub eta: Option<f64>,
    pub layer: Option<u64>,
    pub total_layers: Option<u64>,
    pub tool: String,
    pub nozzle: Option<Heater>,
    pub bed: Option<Heater>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn subscribes_to_every_extruder() {
        let list: Vec<String> = [
            "gcode_move",
            "extruder",
            "extruder1",
            "extruder3",
            "extruder_stepper x",
            "heater_bed",
            "toolhead",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let s = subscribe_objects(&list);
        assert!(s.contains(&"extruder1".to_string()));
        assert!(s.contains(&"extruder3".to_string()));
        assert!(s.contains(&"heater_bed".to_string()));
        assert!(!s.iter().any(|o| o.starts_with("extruder_stepper")));
        assert_eq!(s.iter().filter(|o| *o == "toolhead").count(), 1);
    }

    #[test]
    fn idle_u1_reply() {
        // Shape of the U1's real reply on 2026-12-11.
        let mut st = PrinterStatus::default();
        st.apply(&json!({
            "webhooks": {"state": "ready", "state_message": "Printer is ready"},
            "print_stats": {"filename": "", "total_duration": 0.0, "print_duration": 0.0,
                "state": "standby", "message": "", "info": {"total_layer": null, "current_layer": null}},
            "display_status": {"progress": 0.0, "message": null},
            "virtual_sdcard": {"progress": 0.0, "is_active": false},
            "toolhead": {"extruder": "extruder"},
            "extruder": {"temperature": 24.5, "target": 0.0},
            "heater_bed": {"temperature": 23.0, "target": 0.0}
        }));
        let s = st.summary();
        assert_eq!(s.state, "standby");
        assert_eq!(s.eta, None);
        assert_eq!(s.layer, None);
        assert_eq!(s.nozzle.unwrap().temperature, 24.5);
    }

    #[test]
    fn diffs_merge_and_eta() {
        let mut st = PrinterStatus::default();
        st.apply(&json!({
            "webhooks": {"state": "ready"},
            "print_stats": {"state": "printing", "filename": "benchy.gcode", "print_duration": 600.0,
                "info": {"current_layer": 10, "total_layer": 100}},
            "display_status": {"progress": 0.25},
            "toolhead": {"extruder": "extruder2"},
            "extruder2": {"temperature": 219.6, "target": 220.0}
        }));
        st.apply(&json!({"print_stats": {"print_duration": 1200.0}, "display_status": {"progress": 0.5}}));
        let s = st.summary();
        assert_eq!(s.filename, "benchy.gcode"); // kept from before the diff
        assert_eq!(s.progress, 0.5);
        assert_eq!(s.eta, Some(1200.0));
        assert_eq!((s.layer, s.total_layers), (Some(10), Some(100)));
        assert_eq!(s.tool, "extruder2");
        assert_eq!(s.nozzle.unwrap().target, 220.0);
        assert_eq!(s.bed, None);
    }

    #[test]
    fn klippy_errors_win() {
        let mut st = PrinterStatus::default();
        st.apply(&json!({
            "webhooks": {"state": "shutdown", "state_message": " MCU 'mcu' shutdown "},
            "print_stats": {"state": "printing"}
        }));
        let s = st.summary();
        assert_eq!(s.state, "shutdown");
        assert_eq!(s.message, "MCU 'mcu' shutdown");
        assert_eq!(s.eta, None);
    }

    #[test]
    fn progress_falls_back_to_sdcard() {
        let mut st = PrinterStatus::default();
        st.apply(&json!({"webhooks": {"state": "ready"},
            "display_status": {"progress": 0.0}, "virtual_sdcard": {"progress": 0.4}}));
        assert_eq!(st.summary().progress, 0.4);
        assert_eq!(file_eta(0.0, 100.0), None);
    }
}
