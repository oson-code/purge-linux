//! Squarified treemap layout (Bruls, Huizing, van Wijk).

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

fn worst(row: &[f64], side: f64) -> f64 {
    let s: f64 = row.iter().sum();
    if s <= 0.0 || side <= 0.0 {
        return f64::INFINITY;
    }
    let max = row.iter().cloned().fold(f64::MIN, f64::max);
    let min = row.iter().cloned().fold(f64::MAX, f64::min);
    let s2 = s * s;
    let w2 = side * side;
    (w2 * max / s2).max(s2 / (w2 * min))
}

/// Lay out `values` (any order; zeros get empty rects) inside the rect.
/// Returns one rect per value, in the input order.
pub fn layout(values: &[f64], area: Rect) -> Vec<Rect> {
    let mut out = vec![
        Rect {
            x: area.x,
            y: area.y,
            w: 0.0,
            h: 0.0
        };
        values.len()
    ];
    let total: f64 = values.iter().filter(|v| **v > 0.0).sum();
    if total <= 0.0 || area.w <= 0.0 || area.h <= 0.0 {
        return out;
    }
    let scale = area.w * area.h / total;
    let mut order: Vec<usize> = (0..values.len()).filter(|i| values[*i] > 0.0).collect();
    order.sort_by(|a, b| {
        values[*b]
            .partial_cmp(&values[*a])
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let areas: Vec<f64> = order.iter().map(|i| values[*i] * scale).collect();

    let mut rect = area;
    let mut i = 0;
    while i < areas.len() {
        let side = rect.w.min(rect.h);
        let mut row = vec![areas[i]];
        let mut j = i + 1;
        while j < areas.len() {
            let mut next = row.clone();
            next.push(areas[j]);
            if worst(&next, side) > worst(&row, side) {
                break;
            }
            row = next;
            j += 1;
        }
        let sum: f64 = row.iter().sum();
        if rect.w >= rect.h {
            let col_w = if rect.h > 0.0 { sum / rect.h } else { 0.0 };
            let mut y = rect.y;
            for (k, a) in row.iter().enumerate() {
                let h = if col_w > 0.0 { a / col_w } else { 0.0 };
                out[order[i + k]] = Rect {
                    x: rect.x,
                    y,
                    w: col_w,
                    h,
                };
                y += h;
            }
            rect = Rect {
                x: rect.x + col_w,
                y: rect.y,
                w: (rect.w - col_w).max(0.0),
                h: rect.h,
            };
        } else {
            let row_h = if rect.w > 0.0 { sum / rect.w } else { 0.0 };
            let mut x = rect.x;
            for (k, a) in row.iter().enumerate() {
                let w = if row_h > 0.0 { a / row_h } else { 0.0 };
                out[order[i + k]] = Rect {
                    x,
                    y: rect.y,
                    w,
                    h: row_h,
                };
                x += w;
            }
            rect = Rect {
                x: rect.x,
                y: rect.y + row_h,
                w: rect.w,
                h: (rect.h - row_h).max(0.0),
            };
        }
        i = j;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_are_proportional_and_fill() {
        let vals = [6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0, 0.0];
        let r = layout(
            &vals,
            Rect {
                x: 0.0,
                y: 0.0,
                w: 6.0,
                h: 4.0,
            },
        );
        let total: f64 = r.iter().map(|r| r.w * r.h).sum();
        assert!((total - 24.0).abs() < 1e-6);
        for (v, rect) in vals.iter().zip(&r) {
            assert!((rect.w * rect.h - v).abs() < 1e-6);
            assert!(
                rect.x >= -1e-9
                    && rect.y >= -1e-9
                    && rect.x + rect.w <= 6.0 + 1e-9
                    && rect.y + rect.h <= 4.0 + 1e-9
            );
        }
    }
}
