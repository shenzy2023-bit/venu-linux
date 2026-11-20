//! Venu notch silhouette geometry, ported from `venu-src/src/notch/geom.rs`
//! to `tiny-skia` and Wayland `wl_region` scanline rectangles.

/// Anything below this is treated as a hard corner.
const MIN_RADIUS: f32 = 0.5;

/// How far along each edge a smoothed corner starts, as a multiple of the
/// circular radius it stands in for.
const CORNER_REACH: f32 = 1.5;

/// How far each control point is pulled from the curve's end toward the corner.
const CORNER_PULL: f32 = 0.82;

/// Samples per cubic when flattening for scanline `wl_region` generation.
const SCANLINE_SAMPLES: usize = 32;

pub type Point = (f32, f32);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Segment {
    Line(Point),
    Cubic(Point, Point, Point),
}

struct Rim {
    start: Point,
    segments: [Segment; 7],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NotchShape {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub radius_top: f32,
    pub radius_bottom: f32,
    /// How far each concave shoulder reaches out along the bezel and down the
    /// side wall. Zero for a free-floating panel.
    pub flare: f32,
}

impl NotchShape {
    pub fn width(&self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    pub fn height(&self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    fn rim(&self) -> Rim {
        let (l, t, r, b) = (self.left, self.top, self.right, self.bottom);
        let half_w = self.width() * 0.5;
        let h = self.height();

        let flare = self.flare.clamp(0.0, h * 0.5);
        let fused = flare > MIN_RADIUS;
        let top_reach = if fused {
            flare
        } else {
            (self.radius_top * CORNER_REACH).clamp(0.0, half_w.min(h * 0.5))
        };

        let bottom_reach = self.radius_bottom.max(0.0) * CORNER_REACH;
        let bx = bottom_reach.min(half_w);
        let by = bottom_reach.min((h - top_reach).max(0.0));

        let (start, top_left, top_right) = if fused {
            (
                (l - flare, t),
                corner((l - flare, t), (l, t), (l, t + flare)),
                corner((r, t + flare), (r, t), (r + flare, t)),
            )
        } else {
            (
                (l + top_reach, t),
                corner((l + top_reach, t), (l, t), (l, t + top_reach)),
                corner((r, t + top_reach), (r, t), (r - top_reach, t)),
            )
        };

        Rim {
            start,
            segments: [
                top_left,
                Segment::Line((l, b - by)),
                corner((l, b - by), (l, b), (l + bx, b)),
                Segment::Line((r - bx, b)),
                corner((r - bx, b), (r, b), (r, b - by)),
                Segment::Line((r, t + top_reach)),
                top_right,
            ],
        }
    }

    /// Build the closed `tiny_skia::Path` for this notch silhouette.
    pub fn to_tiny_skia_path(&self) -> Option<tiny_skia::Path> {
        let rim = self.rim();
        let mut pb = tiny_skia::PathBuilder::new();
        pb.move_to(rim.start.0, rim.start.1);
        for segment in rim.segments {
            match segment {
                Segment::Line(to) => pb.line_to(to.0, to.1),
                Segment::Cubic(c1, c2, to) => pb.cubic_to(c1.0, c1.1, c2.0, c2.1, to.0, to.1),
            }
        }
        pb.close();
        pb.finish()
    }

    /// Approximate the silhouette as merged `(x, y, width, height)` integer
    /// rectangles for `wl_region` (input and blur regions).
    pub fn scanline_rects(&self) -> Vec<(i32, i32, i32, i32)> {
        let rim = self.rim();
        let mut poly = Vec::with_capacity(2 + rim.segments.len() * SCANLINE_SAMPLES);
        poly.push(rim.start);
        let mut from = rim.start;
        for segment in rim.segments {
            match segment {
                Segment::Line(to) => {
                    poly.push(to);
                    from = to;
                }
                Segment::Cubic(c1, c2, to) => {
                    for i in 1..=SCANLINE_SAMPLES {
                        let t = i as f32 / SCANLINE_SAMPLES as f32;
                        poly.push(cubic_at(from, c1, c2, to, t));
                    }
                    from = to;
                }
            }
        }
        poly.push(rim.start);

        let y_start = self.top.floor() as i32;
        let y_end = self.bottom.ceil() as i32;
        let mut rects: Vec<(i32, i32, i32, i32)> = Vec::new();

        for y in y_start..y_end {
            let ys = y as f32 + 0.5;
            let mut min_x = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;

            for w in poly.windows(2) {
                let (x0, y0) = w[0];
                let (x1, y1) = w[1];
                if (y0 <= ys && y1 > ys) || (y1 <= ys && y0 > ys) {
                    let t = (ys - y0) / (y1 - y0);
                    let x = x0 + t * (x1 - x0);
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                }
            }

            if min_x.is_finite() && max_x.is_finite() && max_x > min_x {
                let x0 = min_x.floor() as i32;
                let x1 = max_x.ceil() as i32;
                let w = x1 - x0;
                if w > 0 {
                    if let Some(last) = rects.last_mut()
                        && last.0 == x0
                        && last.2 == w
                        && last.1 + last.3 == y
                    {
                        last.3 += 1;
                    } else {
                        rects.push((x0, y, w, 1));
                    }
                }
            }
        }

        rects
    }
}

fn corner(from: Point, apex: Point, to: Point) -> Segment {
    let reach_in = (apex.0 - from.0).abs() + (apex.1 - from.1).abs();
    let reach_out = (apex.0 - to.0).abs() + (apex.1 - to.1).abs();
    if reach_in <= MIN_RADIUS || reach_out <= MIN_RADIUS {
        return Segment::Line(to);
    }
    let pull = |p: Point| {
        (
            p.0 + (apex.0 - p.0) * CORNER_PULL,
            p.1 + (apex.1 - p.1) * CORNER_PULL,
        )
    };
    Segment::Cubic(pull(from), pull(to), to)
}

fn cubic_at(p0: Point, p1: Point, p2: Point, p3: Point, t: f32) -> Point {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    (
        a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0,
        a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1,
    )
}
