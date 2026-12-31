//! osu!(lazer)'s slider paths: how it reads a legacy slider's control points (split at repeated points, perfect curves that turn
//! into béziers or lines), its path approximator (bézier / B-spline flattening at 0.25 px, catmull at 50 steps, circular arcs at
//! 0.1 px) with its catmull thinning, and the path cut or extended to the slider's pixel length. Single precision like lazer's vectors.

#[derive(Debug, Clone, Copy, PartialEq)]
struct V(f32, f32);
impl std::ops::Add for V {
    type Output = V;
    fn add(self, o: V) -> V {
        V(self.0 + o.0, self.1 + o.1)
    }
}
impl std::ops::Sub for V {
    type Output = V;
    fn sub(self, o: V) -> V {
        V(self.0 - o.0, self.1 - o.1)
    }
}
impl std::ops::Mul<f32> for V {
    type Output = V;
    fn mul(self, k: f32) -> V {
        V(self.0 * k, self.1 * k)
    }
}
impl std::ops::Div<f32> for V {
    type Output = V;
    fn div(self, k: f32) -> V {
        V(self.0 / k, self.1 / k)
    }
}
impl V {
    fn len_sq(self) -> f32 {
        self.0 * self.0 + self.1 * self.1
    }
    fn len(self) -> f32 {
        self.len_sq().sqrt()
    }
    fn dot(self, o: V) -> f32 {
        self.0 * o.0 + self.1 * o.1
    }
    fn normalized(self) -> V {
        let l = self.len();
        V(self.0 / l, self.1 / l)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Linear,
    Perfect,
    Catmull,
    BSpline(Option<usize>),
}

/// A computed lazer slider path, relative to the slider's head.
#[derive(Debug, Clone, Default)]
pub struct LazerPath {
    pub points: Vec<(f32, f32)>,
    pub cumulative: Vec<f64>,
}

impl LazerPath {
    /// The path's length (its pixel length when the map gives one).
    pub fn distance(&self) -> f64 {
        self.cumulative.last().copied().unwrap_or(0.0)
    }

    /// The point `progress` (0..1) of the way along the path.
    pub fn position_at(&self, progress: f64) -> (f32, f32) {
        let d = progress.clamp(0.0, 1.0) * self.distance();
        let i = match binary_search(&self.cumulative, d) {
            Ok(i) => i,
            Err(i) => i,
        };
        self.interpolate(i, d)
    }

    fn interpolate(&self, i: usize, d: f64) -> (f32, f32) {
        let p = &self.points;
        if p.is_empty() {
            return (0.0, 0.0);
        }
        if i == 0 {
            return p[0];
        }
        if i >= p.len() {
            return p[p.len() - 1];
        }
        let (p0, p1) = (V(p[i - 1].0, p[i - 1].1), V(p[i].0, p[i].1));
        let (d0, d1) = (self.cumulative[i - 1], self.cumulative[i]);
        if (d0 - d1).abs() <= 1e-7 {
            return (p0.0, p0.1);
        }
        let w = ((d - d0) / (d1 - d0)) as f32;
        let r = p0 + (p1 - p0) * w;
        (r.0, r.1)
    }
}

/// .NET's `List.BinarySearch`: the index of a match (whichever the halving lands on first), else Err(insertion point).
fn binary_search(v: &[f64], x: f64) -> Result<usize, usize> {
    let (mut lo, mut hi) = (0i64, v.len() as i64 - 1);
    while lo <= hi {
        let i = lo + ((hi - lo) >> 1);
        match v[i as usize].partial_cmp(&x) {
            Some(std::cmp::Ordering::Equal) => return Ok(i as usize),
            Some(std::cmp::Ordering::Less) => lo = i + 1,
            _ => hi = i - 1,
        }
    }
    Err(lo as usize)
}

/// Single-precision `AlmostEquals(0, x)` (tolerance 0.001).
fn near_zero(x: f32) -> bool {
    x.abs() <= 1e-3
}

/// The path of a legacy slider with curve letter `curve`, head `head`, its listed points, pixel length (0: none) and the map's format
/// version.
pub fn path(
    curve: char,
    head: (i32, i32),
    points: &[(i32, i32)],
    length: f64,
    _format_version: i32,
) -> LazerPath {
    let kind = match curve {
        'B' => Kind::BSpline(None),
        'L' => Kind::Linear,
        'P' => Kind::Perfect,
        _ => Kind::Catmull,
    };
    // control points relative to the head, the head itself first
    let mut verts = vec![V(0.0, 0.0)];
    verts.extend(
        points
            .iter()
            .map(|p| V((p.0 - head.0) as f32, (p.1 - head.1) as f32)),
    );
    let mut kind = kind;
    // (maps from lazer's own format on keep a perfect curve of 3 points in a line)
    if kind == Kind::Perfect {
        if verts.len() != 3 {
            kind = Kind::BSpline(None)
        } else if near_zero(
            (verts[1].1 - verts[0].1) * (verts[2].0 - verts[0].0)
                - (verts[1].0 - verts[0].0) * (verts[2].1 - verts[0].1),
        ) {
            kind = Kind::Linear
        }
    }
    // a point repeated starts a new segment of the same kind (not within a catmull past its second point); the repeat itself goes
    let mut ctrl: Vec<(V, Option<Kind>)> = verts.iter().map(|&v| (v, None)).collect();
    ctrl[0].1 = Some(kind);
    let mut keep = vec![true; ctrl.len()];
    let (mut start, mut end) = (0usize, 0usize);
    loop {
        end += 1;
        if end >= ctrl.len() {
            break;
        }
        if ctrl[end].0 != ctrl[end - 1].0 {
            continue;
        }
        if kind == Kind::Catmull && end > 1 {
            continue;
        }
        if end == ctrl.len() - 1 {
            continue;
        }
        ctrl[end - 1].1 = Some(kind);
        for k in &mut keep[end..end + 1] {
            *k = false
        }
        start = end + 1;
    }
    let _ = start;
    let ctrl: Vec<(V, Option<Kind>)> = ctrl
        .into_iter()
        .zip(keep)
        .filter(|x| x.1)
        .map(|x| x.0)
        .collect();
    calculate(&ctrl, (length > 0.0).then_some(length))
}

/// lazer's `SliderPath` over typed control points (relative), with the expected distance.
fn calculate(ctrl: &[(V, Option<Kind>)], expected: Option<f64>) -> LazerPath {
    let mut path: Vec<V> = vec![];
    let mut optimised = 0.0f64;
    if ctrl.is_empty() {
        return LazerPath::default();
    }
    let mut start = 0;
    for i in 0..ctrl.len() {
        if ctrl[i].1.is_none() && i < ctrl.len() - 1 {
            continue;
        }
        let seg: Vec<V> = ctrl[start..=i].iter().map(|c| c.0).collect();
        let kind = ctrl[start].1.unwrap_or(Kind::Linear);
        if seg.len() == 1 {
            path.push(seg[0])
        } else if seg.len() > 1 {
            let sub = sub_path(&seg, kind, &mut optimised);
            let skip = !path.is_empty() && !sub.is_empty() && *path.last().unwrap() == sub[0];
            path.extend(sub.into_iter().skip(skip as usize));
        }
        start = i;
    }
    // lengths
    let mut length = optimised;
    let mut cum = vec![0.0f64];
    for w in path.windows(2) {
        length += (w[1] - w[0]).len() as f64;
        cum.push(length)
    }
    if let Some(expected) = expected.filter(|&e| length != e) {
        let n = path.len();
        if n >= 2 && path[n - 1] == path[n - 2] && expected > length {
            cum.push(length)
        } else {
            cum.pop();
            let mut end = path.len() as i64 - 1;
            if length > expected {
                while cum.last().is_some_and(|&c| c >= expected) {
                    cum.pop();
                    path.remove(end as usize);
                    end -= 1;
                }
            }
            if end <= 0 {
                cum.push(0.0)
            } else {
                let e = end as usize;
                let dir = (path[e] - path[e - 1]).normalized();
                path[e] =
                    path[e - 1] + dir * (expected - cum.last().copied().unwrap_or(0.0)) as f32;
                cum.push(expected);
            }
        }
    }
    LazerPath {
        points: path.iter().map(|v| (v.0, v.1)).collect(),
        cumulative: cum,
    }
}

fn sub_path(seg: &[V], kind: Kind, optimised: &mut f64) -> Vec<V> {
    match kind {
        Kind::Linear => return seg.to_vec(),
        Kind::Perfect if seg.len() == 3 => {
            if let Some(arc) = Arc::new(seg) {
                let points = if 2.0 * arc.radius <= 0.1 {
                    2
                } else {
                    2.max(
                        (arc.range / (2.0 * ((1.0f32 - 0.1f32 / arc.radius) as f64).acos())).ceil()
                            as i64,
                    )
                };
                if points < 1000 {
                    let p = arc_points(&arc);
                    if !p.is_empty() {
                        return p;
                    }
                }
            }
        }
        Kind::Catmull => {
            let sub = catmull(seg);
            // lazer's sliders thin catmull paths: a point kept every 6 px of travel (and at its segments' ends)
            let mut out = Vec::with_capacity(sub.len());
            let (mut last, mut removed) = (None::<V>, 0.0f64);
            for i in 0..sub.len() {
                let Some(l) = last else {
                    out.push(sub[i]);
                    last = Some(sub[i]);
                    continue;
                };
                let from_start = (sub[i] - l).len() as f64;
                removed += (sub[i] - sub[i - 1]).len() as f64;
                if from_start > 6.0 || (i + 1) % 100 == 0 || i == sub.len() - 1 {
                    out.push(sub[i]);
                    *optimised += removed - from_start;
                    (last, removed) = (None, 0.0);
                }
            }
            return out;
        }
        _ => {}
    }
    let degree = match kind {
        Kind::BSpline(Some(d)) => d,
        _ => seg.len(),
    };
    bspline(seg, degree)
}

struct Arc {
    start: f64,
    range: f64,
    dir: f64,
    radius: f32,
    centre: V,
}

impl Arc {
    fn new(p: &[V]) -> Option<Arc> {
        let (a, b, c) = (p[0], p[1], p[2]);
        if near_zero((b.1 - a.1) * (c.0 - a.0) - (b.0 - a.0) * (c.1 - a.1)) {
            return None;
        }
        let d = 2.0 * (a.0 * (b - c).1 + b.0 * (c - a).1 + c.0 * (a - b).1);
        let (asq, bsq, csq) = (a.len_sq(), b.len_sq(), c.len_sq());
        let centre = V(
            asq * (b - c).1 + bsq * (c - a).1 + csq * (a - b).1,
            asq * (c - b).0 + bsq * (a - c).0 + csq * (b - a).0,
        ) / d;
        let (da, dc) = (a - centre, c - centre);
        let radius = da.len();
        let start = (da.1 as f64).atan2(da.0 as f64);
        let mut end = (dc.1 as f64).atan2(dc.0 as f64);
        while end < start {
            end += 2.0 * std::f64::consts::PI
        }
        let (mut dir, mut range) = (1.0, end - start);
        let ortho = V((c - a).1, -(c - a).0);
        if ortho.dot(b - a) < 0.0 {
            dir = -dir;
            range = 2.0 * std::f64::consts::PI - range
        }
        Some(Arc {
            start,
            range,
            dir,
            radius,
            centre,
        })
    }
}

fn arc_points(a: &Arc) -> Vec<V> {
    let n = if 2.0 * a.radius <= 0.1 {
        2
    } else {
        2.max((a.range / (2.0 * ((1.0 - 0.1 / a.radius) as f64).acos())).ceil() as usize)
    };
    (0..n)
        .map(|i| {
            let theta = a.start + a.dir * (i as f64 / (n - 1) as f64) * a.range;
            a.centre + V(theta.cos() as f32, theta.sin() as f32) * a.radius
        })
        .collect()
}

fn catmull(p: &[V]) -> Vec<V> {
    let mut out = Vec::with_capacity(p.len().saturating_sub(1) * 100);
    for i in 0..p.len().saturating_sub(1) {
        let v1 = if i > 0 { p[i - 1] } else { p[i] };
        let v2 = p[i];
        let v3 = if i < p.len() - 1 {
            p[i + 1]
        } else {
            v2 + v2 - v1
        };
        let v4 = if i + 2 < p.len() {
            p[i + 2]
        } else {
            v3 + v3 - v2
        };
        let at = |t: f32| {
            let (t2, t3) = (t * t, t * t * t);
            let f = |a: f32, b: f32, c: f32, d: f32| {
                0.5 * (2.0 * b
                    + (-a + c) * t
                    + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2
                    + (-a + 3.0 * b - 3.0 * c + d) * t3)
            };
            V(f(v1.0, v2.0, v3.0, v4.0), f(v1.1, v2.1, v3.1, v4.1))
        };
        for c in 0..50 {
            out.push(at(c as f32 / 50.0));
            out.push(at((c + 1) as f32 / 50.0))
        }
    }
    out
}

/// B-spline of `degree` (a single bézier when it's the point count − 1) flattened to 0.25 px.
fn bspline(cp: &[V], degree: usize) -> Vec<V> {
    if cp.len() < 2 {
        return cp.to_vec();
    }
    let degree = degree.min(cp.len() - 1).max(1);
    let n = cp.len() - 1;
    // the B-spline's bézier pieces, last on top of the stack
    let mut pts = cp.to_vec();
    let mut stack: Vec<Vec<V>> = vec![];
    if degree == n {
        stack.push(pts.clone())
    } else {
        let mut pieces = vec![];
        for i in 0..n - degree {
            let mut sub = vec![V(0.0, 0.0); degree + 1];
            sub[0] = pts[i];
            for j in 0..degree - 1 {
                sub[j + 1] = pts[i + 1];
                for k in 1..degree - j {
                    let l = k.min(n - degree - i) as f32;
                    pts[i + k] = (pts[i + k] * l + pts[i + k + 1]) / (l + 1.0);
                }
            }
            sub[degree] = pts[i + 1];
            pieces.push(sub);
        }
        pieces.push(pts[n - degree..].to_vec());
        // (pushed in order, then the stack rebuilt from it: the first piece ends up on top)
        pieces.reverse();
        stack = pieces;
    }
    let count = degree + 1;
    let mut out = vec![];
    let flat = |c: &[V]| {
        (1..c.len() - 1).all(|i| (c[i - 1] - c[i] * 2.0 + c[i + 1]).len_sq() <= 0.25 * 0.25 * 4.0)
    };
    let subdivide = |c: &[V], l: &mut [V], r: &mut [V]| {
        let mut mid = c[..count].to_vec();
        for i in 0..count {
            l[i] = mid[0];
            r[count - i - 1] = mid[count - i - 1];
            for j in 0..count - i - 1 {
                mid[j] = (mid[j] + mid[j + 1]) / 2.0
            }
        }
    };
    while let Some(mut parent) = stack.pop() {
        if flat(&parent) {
            let (mut l, mut r) = (vec![V(0.0, 0.0); count * 2 - 1], vec![V(0.0, 0.0); count]);
            subdivide(&parent, &mut l, &mut r);
            for i in 0..count - 1 {
                l[count + i] = r[i + 1]
            }
            out.push(parent[0]);
            for i in 1..count - 1 {
                let k = 2 * i;
                out.push((l[k - 1] + l[k] * 2.0 + l[k + 1]) * 0.25)
            }
            continue;
        }
        let (mut l, mut r) = (vec![V(0.0, 0.0); count * 2 - 1], vec![V(0.0, 0.0); count]);
        subdivide(&parent, &mut l, &mut r);
        parent[..count].copy_from_slice(&l[..count]);
        stack.push(r);
        stack.push(parent);
    }
    out.push(cp[n]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_cut_and_extended() {
        let p = path('L', (0, 0), &[(100, 0)], 50.0, 14);
        assert_eq!((p.distance(), p.position_at(1.0)), (50.0, (50.0, 0.0)));
        let p = path('L', (0, 0), &[(100, 0)], 150.0, 14);
        assert_eq!(
            (p.distance(), p.position_at(1.0), p.position_at(0.5)),
            (150.0, (150.0, 0.0), (75.0, 0.0))
        );
    }

    #[test]
    fn perfect_arc_is_a_half_circle() {
        let p = path('P', (0, 0), &[(50, 50), (100, 0)], 0.0, 14);
        assert!(
            (p.distance() - 50.0 * std::f64::consts::PI).abs() < 0.2,
            "{}",
            p.distance()
        );
        let m = p.position_at(0.5);
        assert!(
            (m.0 - 50.0).abs() < 0.05 && (m.1 - 50.0).abs() < 0.05,
            "{m:?}"
        );
        // three points in a line: a line
        assert_eq!(
            path('P', (0, 0), &[(50, 0), (100, 0)], 0.0, 14).distance(),
            100.0
        );
    }

    #[test]
    fn bezier_ends_at_its_last_point_and_red_points_split() {
        let p = path('B', (0, 0), &[(50, 100), (100, 0)], 0.0, 14);
        assert_eq!(*p.points.last().unwrap(), (100.0, 0.0));
        // a repeated point: two straight béziers, 200 px
        assert_eq!(
            path('B', (0, 0), &[(100, 0), (100, 0), (100, 100)], 0.0, 14).distance(),
            200.0
        );
    }
}

/// lazer's control points of a legacy map at each time: the first red line there wins the timing, the last green line the slider
/// velocity (a red line alone resets it to 1). (time, beat length) and (time, velocity), in time order.
#[allow(clippy::type_complexity)]
pub fn control_points(bm: &crate::Beatmap) -> (Vec<(f64, f64)>, Vec<(f64, f64)>) {
    let (mut timing, mut sv): (Vec<(f64, f64)>, Vec<(f64, f64)>) = (vec![], vec![]);
    let mut i = 0;
    let tps = &bm.timing_points;
    while i < tps.len() {
        let t = tps[i].time;
        let group: Vec<&crate::TimingPoint> = tps[i..].iter().take_while(|p| p.time == t).collect();
        i += group.len();
        if let Some(red) = group.iter().find(|p| p.uninherited) {
            timing.push((t, red.beat_length.clamp(6.0, 60000.0)))
        }
        let speed = |p: &crate::TimingPoint| {
            if p.beat_length < 0.0 {
                (100.0 / -p.beat_length).clamp(0.1, 10.0)
            } else {
                1.0
            }
        };
        let v = group
            .iter()
            .rev()
            .find(|p| !p.uninherited)
            .or_else(|| group.iter().find(|p| p.uninherited))
            .map(|p| speed(p));
        if let Some(v) = v {
            sv.push((t, v))
        }
    }
    (timing, sv)
}

/// The last control point at or before `t` (None: before them all).
fn at(points: &[(f64, f64)], t: f64) -> Option<f64> {
    points[..points.partition_point(|p| p.0 <= t)]
        .last()
        .map(|p| p.1)
}

/// A slider's velocity (osu! px per ms) and tick spacing (px) as lazer works them out for object `i`.
pub fn slider_speed(bm: &crate::Beatmap, i: usize) -> (f64, f64) {
    let (timing, sv) = control_points(bm);
    slider_speed_with(bm, i, &timing, &sv)
}

pub fn slider_speed_with(
    bm: &crate::Beatmap,
    i: usize,
    timing: &[(f64, f64)],
    sv: &[(f64, f64)],
) -> (f64, f64) {
    let t = bm.hit_objects[i].time as f64;
    let sm = bm
        .difficulty
        .get("SliderMultiplier")
        .copied()
        .unwrap_or(1.4)
        .clamp(0.4, 3.6);
    let tick_rate = bm
        .difficulty
        .get("SliderTickRate")
        .copied()
        .unwrap_or(1.0)
        .clamp(0.5, 8.0);
    let beat = at(timing, t)
        .or(timing.first().map(|p| p.1))
        .unwrap_or(1000.0);
    let multiplier = at(sv, t).unwrap_or(1.0);
    // (the velocity as a beat length, as a float clamped to 10..1000, over 100)
    let as_beat = -100.0 / multiplier;
    let bpm_multiplier = if as_beat < 0.0 {
        ((-as_beat) as f32).clamp(10.0, 1000.0) as f64 / 100.0
    } else {
        1.0
    };
    let velocity = 100.0 * sm / (beat * bpm_multiplier);
    // (maps before format 8 space ticks without the slider velocity)
    let tick = velocity * beat / tick_rate
        * if bm.format_version < 8 {
            1.0 / multiplier
        } else {
            1.0
        };
    (velocity, tick)
}
