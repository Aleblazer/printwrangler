//! Best-fit grid: how many columns make `count` tiles of a given aspect
//! ratio as large as possible in a window of any shape.
//!
//! Width breakpoints alone don't work on tiling compositors (Niri,
//! Hyprland), where windows get odd shapes, so the window's aspect ratio
//! decides the layout.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub columns: u32,
    pub rows: u32,
    pub tile_width: f64,
    pub tile_height: f64,
}

/// `aspect` is tile width over height. `spacing` is the gap between tiles.
pub fn best_fit(count: u32, width: f64, height: f64, aspect: f64, spacing: f64) -> Grid {
    let aspect = if aspect.is_finite() && aspect > 0.0 {
        aspect
    } else {
        16.0 / 9.0
    };
    let count = count.max(1);
    let mut best: Option<(f64, Grid)> = None;
    for columns in 1..=count {
        let rows = count.div_ceil(columns);
        let cell_w = (width - spacing * f64::from(columns - 1)) / f64::from(columns);
        let cell_h = (height - spacing * f64::from(rows - 1)) / f64::from(rows);
        if cell_w <= 0.0 || cell_h <= 0.0 {
            continue;
        }
        let tile_width = cell_w.min(cell_h * aspect);
        let tile_height = tile_width / aspect;
        let area = tile_width * tile_height;
        // Ties (within 0.5%) go to the layout with fewer empty cells, then
        // to the one that runs the same way as the window.
        let better = match &best {
            None => true,
            Some((best_area, g)) => {
                let cells = columns * rows;
                let best_cells = g.columns * g.rows;
                area > best_area * 1.005
                    || (area > best_area * 0.995
                        && (cells < best_cells
                            || (cells == best_cells && (width >= height) == (columns > g.columns))))
            }
        };
        if better {
            best = Some((
                area,
                Grid {
                    columns,
                    rows,
                    tile_width,
                    tile_height,
                },
            ));
        }
    }
    best.map(|(_, g)| g).unwrap_or(Grid {
        columns: 1,
        rows: count,
        tile_width: 0.0,
        tile_height: 0.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: f64 = 16.0 / 9.0;

    fn shape(count: u32, w: f64, h: f64) -> (u32, u32) {
        let g = best_fit(count, w, h, WIDE, 0.0);
        (g.columns, g.rows)
    }

    #[test]
    fn one_tile_fills() {
        let g = best_fit(1, 1920.0, 1080.0, WIDE, 0.0);
        assert_eq!((g.columns, g.rows), (1, 1));
        assert!((g.tile_width - 1920.0).abs() < 1e-9);
    }

    #[test]
    fn landscape_square_and_portrait() {
        assert_eq!(shape(4, 1920.0, 1080.0), (2, 2));
        assert_eq!(shape(2, 1920.0, 1080.0), (2, 1));
        assert_eq!(shape(3, 1080.0, 1920.0), (1, 3)); // portrait monitor
        assert_eq!(shape(4, 1080.0, 1920.0), (1, 4));
        assert_eq!(shape(4, 3840.0, 600.0), (4, 1)); // ultrawide strip
        assert_eq!(shape(6, 1920.0, 1080.0), (3, 2));
    }

    #[test]
    fn spacing_counts() {
        let g = best_fit(2, 1000.0, 1000.0, 1.0, 20.0);
        assert!(g.tile_width <= 490.0 + 1e-9);
    }

    #[test]
    fn degenerate_inputs_dont_panic() {
        let g = best_fit(0, 0.0, 0.0, f64::NAN, 10.0);
        assert_eq!(g.columns, 1);
        best_fit(5, 10.0, 10.0, 0.0, 100.0);
    }
}
