//! Klipper printer objects as Moonraker reports them, merged from the initial
//! subscription reply and later `notify_status_update` diffs, and boiled down
//! to what a tile shows.

use serde::Serialize;
use serde_json::{Map, Value};

use crate::filament::{Slot, color_from_hex};

/// Objects every tile needs. Extruders and the bed are added from
/// `printer.objects.list`, since toolchangers have several extruders.
const BASE_OBJECTS: &[&str] = &[
    "webhooks",
    "print_stats",
    "display_status",
    "virtual_sdcard",
    "toolhead",
];

/// Filament sources subscribed to when present: Happy Hare's MMU gates and
/// the Snapmaker U1's per-tool filament settings.
const FILAMENT_OBJECTS: &[&str] = &["mmu", "print_task_config"];

/// What to pass to `printer.objects.subscribe`, given `printer.objects.list`.
pub fn subscribe_objects(available: &[String]) -> Vec<String> {
    let mut out: Vec<String> = BASE_OBJECTS.iter().map(|s| (*s).to_owned()).collect();
    for name in available {
        let wanted = tool_index(name).is_some()
            || name == "heater_bed"
            || FILAMENT_OBJECTS.contains(&name.as_str());
        if wanted && !out.contains(name) {
            out.push(name.clone());
        }
    }
    if let Some(chamber) = chamber_object(available.iter().map(String::as_str)) {
        out.push(chamber.to_owned());
    }
    out
}

/// Klipper object types that can measure a chamber, best first: a heater
/// has a target to show, a temperature fan may, a plain sensor doesn't.
const CHAMBER_TYPES: &[&str] = &["heater_generic", "temperature_fan", "temperature_sensor"];

/// The object that measures the chamber, if one is named like it, e.g.
/// `temperature_sensor chamber`, `heater_generic chamber_heater`, or the
/// Snapmaker U1's `temperature_sensor cavity`.
pub fn chamber_object<'a>(objects: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    objects
        .into_iter()
        .filter_map(|object| {
            let (kind, name) = object.split_once(' ')?;
            let kind = CHAMBER_TYPES.iter().position(|t| *t == kind)?;
            let name = name.trim().to_ascii_lowercase();
            let exact = matches!(name.as_str(), "chamber" | "enclosure" | "cavity");
            let named = exact || ["chamber", "enclosure"].iter().any(|w| name.contains(w));
            named.then_some(((kind, !exact), object))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, object)| object)
}

/// `extruder` is tool 0, `extruderN` is tool N.
fn tool_index(name: &str) -> Option<usize> {
    if name == "extruder" {
        return Some(0);
    }
    let n = name.strip_prefix("extruder")?;
    if n.is_empty() || !n.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    n.parse().ok()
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
            chamber: chamber_object(self.objects.keys().map(String::as_str))
                .and_then(|o| self.heater(o)),
            slots: self.slots(tool),
        }
    }

    /// Loaded filaments: an MMU's gates, else the U1's tools.
    fn slots(&self, tool: &str) -> Vec<Slot> {
        let strings = |object: &str, field: &str| -> Vec<String> {
            self.get(object, field)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|v| v.as_str().unwrap_or("").trim().to_owned())
                        .collect()
                })
                .unwrap_or_default()
        };
        let ints = |object: &str, field: &str| -> Vec<i64> {
            self.get(object, field)
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|v| v.as_i64().unwrap_or(-1)).collect())
                .unwrap_or_default()
        };

        // Happy Hare: gate_status is -1 unknown, 0 empty, 1 loaded, 2 loaded from the buffer.
        let gates = self
            .get("mmu", "num_gates")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        let mmu_on = self.get("mmu", "enabled").and_then(Value::as_bool) != Some(false);
        if gates > 0 && mmu_on {
            let material = strings("mmu", "gate_material");
            let color = strings("mmu", "gate_color");
            let name = strings("mmu", "gate_filament_name");
            let status = ints("mmu", "gate_status");
            let spool = ints("mmu", "gate_spool_id");
            let active = self.get("mmu", "gate").and_then(Value::as_i64);
            return (0..gates)
                .map(|i| Slot {
                    label: format!("Gate {i}"),
                    material: material.get(i).cloned().unwrap_or_default(),
                    color: color.get(i).and_then(|c| color_from_hex(c)),
                    name: name.get(i).cloned().unwrap_or_default(),
                    loaded: status.get(i).copied().unwrap_or(-1) != 0,
                    active: active == Some(i as i64),
                    spool_id: spool
                        .get(i)
                        .copied()
                        .filter(|&id| id > 0)
                        .map(|id| id as u64),
                })
                .collect();
        }

        // Snapmaker U1: one entry per tool, colours as RRGGBBAA.
        let types = strings("print_task_config", "filament_type");
        if !types.is_empty() {
            let vendor = strings("print_task_config", "filament_vendor");
            let color = strings("print_task_config", "filament_color_rgba");
            let exist: Vec<bool> = self
                .get("print_task_config", "filament_exist")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|v| v.as_bool().unwrap_or(true)).collect())
                .unwrap_or_default();
            let active = tool_index(tool);
            return types
                .iter()
                .enumerate()
                .map(|(i, material)| Slot {
                    label: format!("T{i}"),
                    material: material.clone(),
                    color: color.get(i).and_then(|c| color_from_hex(c)),
                    name: vendor
                        .get(i)
                        .filter(|v| !v.is_empty() && v.as_str() != "Generic")
                        .map(|v| format!("{v} {material}"))
                        .unwrap_or_default(),
                    loaded: exist.get(i).copied().unwrap_or(true),
                    active: active == Some(i),
                    spool_id: None,
                })
                .collect();
        }
        Vec::new()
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
    /// The chamber's temperature, when a sensor or heater is named for it.
    /// Its target is 0 for a plain sensor.
    pub chamber: Option<Heater>,
    /// Loaded filaments, when the printer reports them.
    pub slots: Vec<Slot>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn finds_the_chamber() {
        let pick = |names: &[&'static str]| chamber_object(names.iter().copied());
        // Voron: one among many sensors, including an aht10 twin of each.
        assert_eq!(
            pick(&[
                "aht10 unit0_Env0",
                "temperature_sensor unit0_Env0",
                "temperature_sensor Nitehawk",
                "temperature_sensor chamber"
            ]),
            Some("temperature_sensor chamber")
        );
        // Snapmaker U1 calls it the cavity.
        assert_eq!(
            pick(&["temperature_sensor cavity", "heater_generic dragonbreath"]),
            Some("temperature_sensor cavity")
        );
        // A heater beats a sensor; an exact name beats a longer one.
        assert_eq!(
            pick(&[
                "temperature_sensor chamber",
                "heater_generic chamber_heater"
            ]),
            Some("heater_generic chamber_heater")
        );
        assert_eq!(
            pick(&[
                "temperature_sensor chamber_top",
                "temperature_sensor Chamber"
            ]),
            Some("temperature_sensor Chamber")
        );
        // No chamber: nothing, and other kinds of object don't count.
        assert_eq!(
            pick(&["temperature_sensor M8P", "temperature_host CM4"]),
            None
        );
        assert_eq!(pick(&["gcode_macro chamber_heat", "aht10 chamber"]), None);
    }

    #[test]
    fn shows_the_chamber() {
        let list: Vec<String> = [
            "extruder",
            "heater_bed",
            "temperature_sensor M8P",
            "heater_generic chamber",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let objects = subscribe_objects(&list);
        assert!(objects.contains(&"heater_generic chamber".to_string()));
        assert!(!objects.contains(&"temperature_sensor M8P".to_string()));

        let mut s = PrinterStatus::default();
        s.apply(&json!({"heater_generic chamber": {"temperature": 41.2, "target": 45.0}}));
        assert_eq!(
            s.summary().chamber,
            Some(Heater {
                temperature: 41.2,
                target: 45.0
            })
        );
        s.clear();
        s.apply(&json!({"temperature_sensor cavity": {"temperature": 27.0}}));
        assert_eq!(
            s.summary().chamber,
            Some(Heater {
                temperature: 27.0,
                target: 0.0
            })
        );
        s.clear();
        assert_eq!(s.summary().chamber, None);
    }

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
    fn subscribes_to_filament_sources() {
        let list: Vec<String> = ["mmu", "print_task_config", "mmu_encoder mmu_encoder"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let s = subscribe_objects(&list);
        assert!(s.contains(&"mmu".to_string()));
        assert!(s.contains(&"print_task_config".to_string()));
        assert!(!s.contains(&"mmu_encoder mmu_encoder".to_string()));
    }

    #[test]
    fn happy_hare_gates() {
        // Shape of the Voron's real reply on 2026-12-12 (trimmed to 3 gates).
        let mut st = PrinterStatus::default();
        st.apply(&json!({
            "webhooks": {"state": "ready"},
            "mmu": {"enabled": true, "gate": 1, "tool": 1, "num_gates": 3,
                "gate_material": ["ABS+MATTE", "ABS", "ABS"],
                "gate_color": ["0b3d78", "610000", ""],
                "gate_spool_id": [4, 8, -1],
                "gate_filament_name": ["Cosmic Ray Blue", "Deep Cherry Red", ""],
                "gate_status": [1, 2, 0]}
        }));
        let slots = st.summary().slots;
        assert_eq!(slots.len(), 3);
        assert_eq!(slots[0].label, "Gate 0");
        assert_eq!(slots[0].color.as_deref(), Some("#0b3d78"));
        assert_eq!(slots[0].spool_id, Some(4));
        assert!(slots[1].active && !slots[0].active);
        assert!(slots[1].loaded && !slots[2].loaded);
        assert_eq!(slots[2].color, None);
        assert_eq!(slots[2].spool_id, None);

        // A disabled MMU shows nothing.
        st.apply(&json!({"mmu": {"enabled": false}}));
        assert!(st.summary().slots.is_empty());
    }

    #[test]
    fn u1_tools() {
        // Shape of the U1's real print_task_config on 2026-12-12.
        let mut st = PrinterStatus::default();
        st.apply(&json!({
            "webhooks": {"state": "ready"},
            "toolhead": {"extruder": "extruder2"},
            "print_task_config": {
                "filament_vendor": ["Generic", "Generic", "Polymaker", "Generic"],
                "filament_type": ["PLA", "PLA", "PETG", "PLA"],
                "filament_color_rgba": ["000000FF", "FFFFFFFF", "2D9E59FF", "E72F1DFF"],
                "filament_exist": [true, true, true, false]}
        }));
        let slots = st.summary().slots;
        assert_eq!(slots.len(), 4);
        assert_eq!(slots[0].label, "T0");
        assert_eq!(slots[1].color.as_deref(), Some("#ffffff"));
        assert!(slots[2].active);
        assert_eq!(slots[2].name, "Polymaker PETG");
        assert_eq!(slots[0].name, ""); // "Generic" says nothing
        assert!(!slots[3].loaded);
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
