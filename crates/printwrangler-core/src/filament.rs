//! Loaded filament: per-tool or per-gate slots (from printer objects, see
//! `status`), and the active Spoolman spool (through Moonraker's proxy).

use serde::Serialize;
use serde_json::Value;

/// One tool or MMU gate.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Slot {
    /// "T0" or "Gate 0".
    pub label: String,
    pub material: String,
    /// `#rrggbb`, when known.
    pub color: Option<String>,
    /// Filament name, or vendor and material; may be empty.
    pub name: String,
    pub loaded: bool,
    /// The tool or gate in use.
    pub active: bool,
    #[serde(rename = "spoolId")]
    pub spool_id: Option<u64>,
}

/// The parts of a Spoolman spool a tile shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Spool {
    pub id: u64,
    pub name: String,
    pub material: String,
    pub vendor: String,
    pub color: Option<String>,
    /// Grams.
    #[serde(rename = "remainingWeight")]
    pub remaining_weight: Option<f64>,
    /// Millimetres.
    #[serde(rename = "remainingLength")]
    pub remaining_length: Option<f64>,
}

impl Spool {
    /// From Spoolman's `GET /v1/spool/{id}` reply.
    pub fn from_spoolman(v: &Value) -> Option<Self> {
        let id = v.get("id")?.as_u64()?;
        let f = v.get("filament").cloned().unwrap_or(Value::Null);
        let text = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or("").trim().to_owned();
        // Multi-colour filaments list several; the first stands in for all.
        let color = f
            .get("color_hex")
            .and_then(Value::as_str)
            .or_else(|| {
                f.get("multi_color_hexes")
                    .and_then(Value::as_str)
                    .and_then(|s| s.split(',').next())
            })
            .and_then(color_from_hex);
        Some(Self {
            id,
            name: text(f.get("name")),
            material: text(f.get("material")),
            vendor: text(f.get("vendor").and_then(|v| v.get("name"))),
            color,
            remaining_weight: v.get("remaining_weight").and_then(Value::as_f64),
            remaining_length: v.get("remaining_length").and_then(Value::as_f64),
        })
    }
}

/// `#rrggbb` from `rrggbb`, `#RRGGBB` or `RRGGBBAA`. Anything else, such as
/// an empty string or a colour name, gives None.
pub fn color_from_hex(s: &str) -> Option<String> {
    let hex = s.trim().trim_start_matches('#');
    let rgb = match hex.len() {
        6 | 8 => &hex[..6],
        _ => return None,
    };
    rgb.chars()
        .all(|c| c.is_ascii_hexdigit())
        .then(|| format!("#{}", rgb.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn colors() {
        assert_eq!(color_from_hex("0B3D78").as_deref(), Some("#0b3d78"));
        assert_eq!(color_from_hex("#2D9E59FF").as_deref(), Some("#2d9e59"));
        assert_eq!(color_from_hex(""), None);
        assert_eq!(color_from_hex("red"), None);
        assert_eq!(color_from_hex("zzzzzz"), None);
    }

    #[test]
    fn spoolman_spool() {
        // Shape of the Voron's spool 4 on 2026-12-12.
        let s = Spool::from_spoolman(&json!({
            "id": 4, "remaining_weight": 811.8, "remaining_length": 321439.4,
            "filament": {"name": "Cosmic Ray Blue", "material": "ABS+MATTE", "color_hex": "0B3D78",
                         "vendor": {"name": "Fusion"}}
        }))
        .unwrap();
        assert_eq!(s.id, 4);
        assert_eq!(s.vendor, "Fusion");
        assert_eq!(s.color.as_deref(), Some("#0b3d78"));
        assert_eq!(s.remaining_weight, Some(811.8));

        let multi = Spool::from_spoolman(&json!({"id": 9,
            "filament": {"multi_color_hexes": "FF0000,00FF00"}}))
        .unwrap();
        assert_eq!(multi.color.as_deref(), Some("#ff0000"));
        assert_eq!(multi.remaining_weight, None);
        assert!(Spool::from_spoolman(&json!({"error": "nope"})).is_none());
    }
}
