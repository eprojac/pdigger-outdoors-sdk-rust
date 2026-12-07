//! No two vehicles on one spot. The map and the 3-D view draw each vehicle with the unit's own shape
//! ([`footprint`]), from one answer of the unit at a time: a vehicle that is not in an answer is
//! not drawn then. And before they draw, they check what they would draw, every time, as the unit checks its answers
//! (docs/UNIT.md 7.1): two vehicles cannot both be where their shapes overlap by more than a quarter of the smaller one
//! ([`OVERLAP`]), or where they cross more than 0.75 m deep ([`CROSS_M`], [`cross_depth`]: two long vehicles that cross,
//! in a '+' or a 'V', share little of their area). Of two such, the one not seen at that moment is left out; of two seen
//! alike, the less sure one, or, when both are seen, it is moved out of the other's way by 0.4 m at most
//! ([`APART_STEP_M`]). An answer of a unit that keeps this rule is drawn as it is. In a place whose coordinates are not
//! metres nothing is weighed, as at the unit: there every object is a dot.

use std::collections::BTreeMap;

use pdigger_outdoors_sdk::{Now, YardObject};

use crate::map::footprint;

/// Two vehicles drawn may overlap by this share of the smaller one's shape at most.
pub const OVERLAP: f64 = 0.25;
/// Two vehicles drawn may cross this deep at most, in metres ([`cross_depth`]).
pub const CROSS_M: f64 = 0.75;
/// How far a view moves a vehicle that is seen out of another one's way, at most (metres).
pub const APART_STEP_M: f64 = 0.4;
/// A vehicle moved apart overlaps and crosses the other one by this share of each limit.
const AT_LIMIT: f64 = 0.98;
/// A vehicle last seen this many milliseconds before the moment counts as seen at it.
const SEEN_MS: i64 = 50;

/// Twice the signed area of a polygon: above 0 when its corners go counter-clockwise (x to the right, y up).
fn twice_area(p: &[[f64; 2]]) -> f64 {
    (0..p.len()).map(|i| (p[(i + p.len() - 1) % p.len()], p[i])).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum()
}

/// The area of a polygon.
pub fn polygon_area(p: &[[f64; 2]]) -> f64 {
    twice_area(p).abs() / 2.0
}

/// A polygon's corners counter-clockwise.
fn counter_clockwise(p: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut out = p.to_vec();
    if twice_area(p) < 0.0 {
        out.reverse();
    }
    out
}

/// The area two convex polygons (counter-clockwise) have in common.
fn common(p: &[[f64; 2]], q: &[[f64; 2]]) -> f64 {
    let mut out = p.to_vec();
    for i in 0..q.len() {
        let ([ax, ay], [bx, by]) = (q[(i + q.len() - 1) % q.len()], q[i]);
        let given = std::mem::take(&mut out);
        for j in 0..given.len() {
            let ([px, py], [cx, cy]) = (given[(j + given.len() - 1) % given.len()], given[j]);
            let sp = (bx - ax) * (py - ay) - (by - ay) * (px - ax);
            let sc = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
            let cut = [px + (cx - px) * sp / (sp - sc), py + (cy - py) * sp / (sp - sc)];
            if sc >= 0.0 {
                if sp < 0.0 {
                    out.push(cut);
                }
                out.push([cx, cy]);
            } else if sp >= 0.0 {
                out.push(cut);
            }
        }
        if out.len() < 3 {
            return 0.0;
        }
    }
    polygon_area(&out)
}

/// How much two convex shapes overlap: the area they have in common over the smaller one's, 0 to 1 (as the unit reckons
/// it). Their corners may go either way round.
///
/// ```
/// use pdigger_outdoors_viz::apart::overlap_share;
///
/// let a = [[0.0, 0.0], [4.0, 0.0], [4.0, 2.0], [0.0, 2.0]];
/// let b = [[2.0, 0.0], [6.0, 0.0], [6.0, 2.0], [2.0, 2.0]];
/// assert_eq!(overlap_share(&a, &b), 0.5);
/// ```
pub fn overlap_share(p: &[[f64; 2]], q: &[[f64; 2]]) -> f64 {
    let small = polygon_area(p).min(polygon_area(q));
    if small.is_nan() || small <= 0.0 {
        return 0.0;
    }
    let low = |s: &[[f64; 2]], k: usize| s.iter().map(|c| c[k]).fold(f64::INFINITY, f64::min);
    let high = |s: &[[f64; 2]], k: usize| s.iter().map(|c| c[k]).fold(f64::NEG_INFINITY, f64::max);
    if (0..2).any(|k| high(p, k) <= low(q, k) || high(q, k) <= low(p, k)) {
        return 0.0;
    }
    (common(&counter_clockwise(p), &counter_clockwise(q)) / small).min(1.0)
}

/// How deep two convex shapes cross: the separating-axis depth. Over the normals of the edges of both, the least that
/// their shadows on a normal overlap; 0 when they do not touch. Two semi-trailers that cross in a '+' overlap by little
/// of their area, but 2.5 m deep. Their corners may go either way round.
///
/// ```
/// use pdigger_outdoors_viz::apart::{cross_depth, overlap_share};
///
/// let along = [[-8.25, -1.25], [8.25, -1.25], [8.25, 1.25], [-8.25, 1.25]];
/// let across = [[-1.25, -8.25], [1.25, -8.25], [1.25, 8.25], [-1.25, 8.25]];
/// assert!((overlap_share(&along, &across) - 0.15).abs() < 0.01);
/// assert_eq!(cross_depth(&along, &across), 2.5);
/// ```
pub fn cross_depth(p: &[[f64; 2]], q: &[[f64; 2]]) -> f64 {
    if p.iter().chain(q).flatten().any(|v| !v.is_finite()) {
        return 0.0;
    }
    let mut least = f64::INFINITY;
    for shape in [p, q] {
        for i in 0..shape.len() {
            let ([ax, ay], [bx, by]) = (shape[(i + shape.len() - 1) % shape.len()], shape[i]);
            let n = (bx - ax).hypot(by - ay);
            if n < 1e-9 {
                continue;
            }
            let (ux, uy) = ((by - ay) / n, (ax - bx) / n);
            let shadow = |s: &[[f64; 2]]| {
                s.iter()
                    .map(|[x, y]| x * ux + y * uy)
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)))
            };
            let ((p0, p1), (q0, q1)) = (shadow(p), shadow(q));
            let both = p1.min(q1) - p0.max(q0);
            if both <= 0.0 {
                return 0.0; // an axis that parts them
            }
            least = least.min(both);
        }
    }
    if least == f64::INFINITY { 0.0 } else { least }
}

/// The shortest move of shape `q` after which it overlaps `p` by `share` of the smaller one at most and crosses it
/// `cross` deep at most: along the axis of either that parts them with the least, as far as both need.
fn apart(p: &[[f64; 2]], q: &[[f64; 2]], share: f64, cross: f64) -> [f64; 2] {
    let middle = |s: &[[f64; 2]]| {
        let n = s.len() as f64;
        s.iter().fold([0.0, 0.0], |m, c| [m[0] + c[0] / n, m[1] + c[1] / n])
    };
    let (cp, cq) = (middle(p), middle(q));
    let mut best: Option<(f64, [f64; 2])> = None;
    for shape in [counter_clockwise(p), counter_clockwise(q)] {
        for i in 0..shape.len() {
            let ([ax, ay], [bx, by]) = (shape[(i + shape.len() - 1) % shape.len()], shape[i]);
            let n = (bx - ax).hypot(by - ay);
            if n < 1e-9 {
                continue;
            }
            let (ux, uy) = ((by - ay) / n, (ax - bx) / n); // the edge's normal, out of the shape
            let along = |s: &[[f64; 2]]| s.iter().map(|[x, y]| x * ux + y * uy).collect::<Vec<f64>>();
            let (lp, lq) = (along(p), along(q));
            let max = |v: &[f64]| v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let min = |v: &[f64]| v.iter().copied().fold(f64::INFINITY, f64::min);
            let ahead = (cq[0] - cp[0]) * ux + (cq[1] - cp[1]) * uy >= 0.0;
            let depth = if ahead { max(&lp) - min(&lq) } else { max(&lq) - min(&lp) };
            if best.is_none_or(|(d, _)| depth < d) {
                best = Some((depth, if ahead { [ux, uy] } else { [-ux, -uy] }));
            }
        }
    }
    let Some((depth, [ux, uy])) = best else { return [0.0, 0.0] };
    // the share and the depth fall as q goes that way: halve the step 20 times
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..20 {
        let k = (lo + hi) / 2.0;
        let moved: Vec<[f64; 2]> = q.iter().map(|[x, y]| [x + ux * depth * k, y + uy * depth * k]).collect();
        if overlap_share(p, &moved) <= share && cross_depth(p, &moved) <= cross {
            hi = k;
        } else {
            lo = k;
        }
    }
    [ux * depth * hi, uy * depth * hi]
}

/// A vehicle as a view weighs it against the others.
#[derive(Debug, Clone, PartialEq)]
pub struct ApartRow {
    /// What it is told by.
    pub key: String,
    /// Its shape on the ground, in the place's coordinates.
    pub shape: Vec<[f64; 2]>,
    /// 2: seen at that moment; 1: told then, but not seen (held); 0: neither.
    pub seen: u8,
    /// The higher, the surer: compared in turn.
    pub rank: Vec<f64>,
}

impl ApartRow {
    /// Whether it is at least as seen and as sure as `other`.
    fn at_least(&self, other: &ApartRow) -> bool {
        let mine = std::iter::once(f64::from(self.seen)).chain(self.rank.iter().copied());
        let theirs = std::iter::once(f64::from(other.seen)).chain(other.rank.iter().copied());
        mine.zip(theirs).find(|(a, b)| a != b).is_none_or(|(a, b)| a > b)
    }
}

/// What a view does with vehicles on one spot (the unit's own rule): whose shapes overlap by more than `share` of the
/// smaller one, or cross more than `cross` metres deep ([`cross_depth`]). Of two such, the less seen one is left out;
/// of two seen alike, the less sure one is left out, or, when both are seen, moved out the shortest way to that share
/// and that depth if that is `step` metres at most. The most overlapping first, then the deepest, as the unit does, in
/// four rounds; of two still on one spot after them, the less seen or sure one is left out. Gives those that are not
/// drawn as they are: none, left out; `[dx, dy]`, moved.
///
/// ```
/// use pdigger_outdoors_viz::apart::{APART_STEP_M, ApartRow, CROSS_M, OVERLAP, kept_apart};
///
/// let rect = |x: f64| vec![[x - 2.0, -1.0], [x + 2.0, -1.0], [x + 2.0, 1.0], [x - 2.0, 1.0]];
/// let row = |key: &str, x: f64, seen: u8| ApartRow { key: key.into(), shape: rect(x), seen, rank: vec![] };
/// // two seen cars, 1.1 m end to end: the second moves 0.37 m, until they are 0.73 m deep
/// let moved = kept_apart(&[row("a", 0.0, 2), row("b", 2.9, 2)], OVERLAP, APART_STEP_M, CROSS_M);
/// assert!((moved["b"].unwrap()[0] - 0.365).abs() < 1e-3);
/// // one on top of a car that is seen, and not seen itself: left out
/// assert_eq!(kept_apart(&[row("a", 0.0, 1), row("b", 0.5, 2)], OVERLAP, APART_STEP_M, CROSS_M)["a"], None);
/// ```
pub fn kept_apart(rows: &[ApartRow], share: f64, step: f64, cross: f64) -> BTreeMap<String, Option<[f64; 2]>> {
    let mut live: BTreeMap<String, ApartRow> = rows.iter().map(|r| (r.key.clone(), r.clone())).collect();
    let mut out: BTreeMap<String, Option<[f64; 2]>> = BTreeMap::new();
    // how much two overlap and how deep they cross, when they are on one spot
    let on_one_spot = |p: &[[f64; 2]], q: &[[f64; 2]]| {
        let (s, d) = (overlap_share(p, q), cross_depth(p, q));
        (s > share || d > cross).then_some((s, d))
    };
    // the pairs on one spot, in the order of their keys; then the most overlapping first, then the deepest
    let pairs_of = |live: &BTreeMap<String, ApartRow>| {
        let keys: Vec<&String> = live.keys().collect();
        let mut pairs: Vec<(f64, f64, String, String)> = Vec::new();
        for (i, a) in keys.iter().enumerate() {
            for b in &keys[i + 1..] {
                if let Some((s, d)) = on_one_spot(&live[*a].shape, &live[*b].shape) {
                    pairs.push((s, d, (*a).clone(), (*b).clone()));
                }
            }
        }
        pairs.sort_by(|x, y| y.0.total_cmp(&x.0).then(y.1.total_cmp(&x.1)));
        pairs.into_iter().map(|(_, _, a, b)| (a, b)).collect::<Vec<_>>()
    };
    for _ in 0..4 {
        let pairs = pairs_of(&live);
        if pairs.is_empty() {
            break;
        }
        for (a, b) in pairs {
            let (Some(ra), Some(rb)) = (live.get(&a), live.get(&b)) else { continue };
            if on_one_spot(&ra.shape, &rb.shape).is_none() {
                continue;
            }
            let (keep, go) = if ra.at_least(rb) { (ra, rb) } else { (rb, ra) };
            let [dx, dy] = if ra.seen == 2 && rb.seen == 2 {
                apart(&keep.shape, &go.shape, share * AT_LIMIT, cross * AT_LIMIT)
            } else {
                [f64::INFINITY, 0.0]
            };
            let key = go.key.clone();
            let was = out.get(&key).copied().flatten().unwrap_or([0.0, 0.0]);
            if (was[0] + dx).hypot(was[1] + dy) <= step {
                let row = live.get_mut(&key).expect("a vehicle still drawn");
                row.shape.iter_mut().for_each(|c| *c = [c[0] + dx, c[1] + dy]);
                out.insert(key, Some([was[0] + dx, was[1] + dy]));
            } else {
                live.remove(&key);
                out.insert(key, None);
            }
        }
    }
    // what four rounds left on one spot: nothing moves now, so nothing new comes on one spot
    for (a, b) in pairs_of(&live) {
        let (Some(ra), Some(rb)) = (live.get(&a), live.get(&b)) else { continue };
        let go = if ra.at_least(rb) { b } else { a };
        live.remove(&go);
        out.insert(go, None);
    }
    out
}

/// An object as the views draw it.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed<'a> {
    /// What the unit said of it.
    pub object: &'a YardObject,
    /// Where it is drawn: where the unit says, or moved out of another vehicle's way.
    pub at: [f64; 2],
    /// The vehicle's shape there ([`footprint`]); none for a person, and for every object of a place whose coordinates
    /// are not metres.
    pub outline: Option<Vec<[f64; 2]>>,
}

/// What a view draws of an answer: every object that has a position, a vehicle in its own shape
/// ([`footprint`]), none over another ([`kept_apart`]): of two vehicles that overlap by more than a quarter or cross more
/// than 0.75 m deep, the one not seen at that moment is left out, or moved by 0.4 m at most. People are dots and are not
/// weighed; nor are the objects of a place whose coordinates are not metres (`metres` false), which are dots too: the
/// unit does not weigh them either.
pub fn placed(now: Option<&Now>, metres: bool) -> Vec<Placed<'_>> {
    let objects = now.map_or(&[][..], |n| &n.objects[..]);
    let all: Vec<Placed<'_>> = objects
        .iter()
        .filter_map(|object| {
            let (x, y) = object.position()?;
            let dot = !metres || object.kind.as_deref() == Some("person");
            Some(Placed { object, at: [x, y], outline: if dot { None } else { footprint(object) } })
        })
        .collect();
    let time = now.and_then(|n| n.time).map(|t| t.ms());
    let key = |i: usize, p: &Placed| format!("{}\u{0}{i:06}", p.object.id);
    let rows: Vec<ApartRow> = all
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let shape = p.outline.clone()?;
            let o = p.object;
            let seen_at = o.seen.map(|t| t.ms());
            let seen = match (seen_at, time) {
                (Some(s), Some(t)) if s >= t - SEEN_MS => 2,
                _ if !o.cameras.is_empty() => 1,
                _ => 0,
            };
            let rank = vec![o.cameras.len() as f64, seen_at.map_or(f64::NEG_INFINITY, |s| s as f64)];
            Some(ApartRow { key: key(i, p), shape, seen, rank })
        })
        .collect();
    let put = kept_apart(&rows, OVERLAP, APART_STEP_M, CROSS_M);
    all.into_iter()
        .enumerate()
        .filter_map(|(i, p)| match put.get(&key(i, &p)) {
            None => Some(p),
            Some(None) => None,
            Some(Some([dx, dy])) => {
                let by = |c: [f64; 2]| [c[0] + dx, c[1] + dy];
                let outline = p.outline.map(|o| o.into_iter().map(by).collect());
                Some(Placed { object: p.object, at: by(p.at), outline })
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64) -> Vec<[f64; 2]> {
        vec![[x - 2.0, y - 1.0], [x + 2.0, y - 1.0], [x + 2.0, y + 1.0], [x - 2.0, y + 1.0]]
    }

    /// A vehicle `l` by `w` around (x, y), turned `deg` counter-clockwise from x.
    fn turned(x: f64, y: f64, deg: f64, l: f64, w: f64) -> Vec<[f64; 2]> {
        let (s, c) = deg.to_radians().sin_cos();
        let corner = |[u, v]: [f64; 2]| [x + u * c - v * s, y + u * s + v * c];
        [[-l, -w], [l, -w], [l, w], [-l, w]].map(|[u, v]| corner([u / 2.0, v / 2.0])).to_vec()
    }

    /// A semi-trailer, 16.5 by 2.5 m.
    fn semi(x: f64, deg: f64) -> Vec<[f64; 2]> {
        turned(x, 0.0, deg, 16.5, 2.5)
    }

    /// A car, 4.5 by 1.8 m.
    fn car(x: f64, y: f64, deg: f64) -> Vec<[f64; 2]> {
        turned(x, y, deg, 4.5, 1.8)
    }

    /// A vehicle `w` wide whose heading is not known: an octagon.
    fn octagon(x: f64, w: f64) -> Vec<[f64; 2]> {
        let r = w / 2.0 / std::f64::consts::FRAC_PI_8.cos();
        (0..8)
            .map(|k| std::f64::consts::FRAC_PI_8 * f64::from(2 * k + 1))
            .map(|a| [x + r * a.cos(), r * a.sin()])
            .collect()
    }

    fn row(key: &str, shape: Vec<[f64; 2]>, seen: u8, rank: f64) -> ApartRow {
        ApartRow { key: key.into(), shape, seen, rank: vec![rank] }
    }

    fn kept(rows: &[ApartRow]) -> Vec<(String, Option<[f64; 2]>)> {
        kept_apart(rows, OVERLAP, APART_STEP_M, CROSS_M).into_iter().collect()
    }

    fn near(a: f64, b: f64, by: f64) -> bool {
        (a - b).abs() < by
    }

    #[test]
    fn shares_of_the_smaller_one() {
        assert_eq!((OVERLAP, CROSS_M, APART_STEP_M), (0.25, 0.75, 0.4));
        assert_eq!(polygon_area(&rect(0.0, 0.0)), 8.0);
        assert!((overlap_share(&rect(0.0, 0.0), &rect(0.0, 0.0)) - 1.0).abs() < 1e-12);
        let mut back = rect(2.0, 0.0);
        back.reverse();
        assert!((overlap_share(&rect(0.0, 0.0), &back) - 0.5).abs() < 1e-12);
        assert_eq!(overlap_share(&rect(0.0, 0.0), &rect(10.0, 0.0)), 0.0);
        // their boxes overlap, they do not
        let diamond = [[3.5, 1.5], [2.5, 2.5], [1.5, 1.5], [2.5, 0.5]];
        let small = [[-1.8, -0.8], [1.8, -0.8], [1.8, 0.8], [-1.8, 0.8]];
        assert_eq!(overlap_share(&small, &diamond), 0.0);
        assert_eq!(overlap_share(&rect(0.0, 0.0), &[[0.0, 0.0], [1.0, 0.0], [2.0, 0.0]]), 0.0);
        assert_eq!(overlap_share(&rect(0.0, 0.0), &[[f64::NAN, 0.0], [1.0, 0.0], [2.0, 1.0]]), 0.0);
        assert_eq!(apart(&[[0.0, 0.0]; 3], &[[0.0, 0.0]; 3], 0.25, 0.75), [0.0, 0.0]);
    }

    #[test]
    fn how_deep_two_cross() {
        // two semi-trailers in a '+': 0.15 of the smaller one, but 2.5 m deep
        assert!(near(overlap_share(&semi(0.0, 0.0), &semi(0.0, 90.0)), 0.1515, 1e-4));
        assert!(near(cross_depth(&semi(0.0, 0.0), &semi(0.0, 90.0)), 2.5, 1e-9));
        // end to end, 1 m: 0.06 of the smaller one, 1 m deep
        assert!(near(overlap_share(&semi(0.0, 0.0), &semi(15.5, 0.0)), 0.0606, 1e-4));
        assert!(near(cross_depth(&semi(0.0, 0.0), &semi(15.5, 0.0)), 1.0, 1e-9));
        // two cars in a 'V': 0.11 of the smaller one, 0.99 m deep
        assert!(near(overlap_share(&car(0.0, 0.0, 0.0), &car(3.34, 1.59, 45.0)), 0.1127, 1e-4));
        assert!(near(cross_depth(&car(0.0, 0.0, 0.0), &car(3.34, 1.59, 45.0)), 0.99135, 1e-4));
        // two octagons as wide as a car, 1 m apart: 0.8 m deep, whichever way round their corners go
        let mut back = octagon(1.0, 1.8);
        back.reverse();
        assert!(near(cross_depth(&octagon(0.0, 1.8), &back), 0.8, 1e-9));
        // touching, or apart: 0
        assert_eq!(cross_depth(&rect(0.0, 0.0), &rect(4.0, 0.0)), 0.0);
        assert_eq!(cross_depth(&rect(0.0, 0.0), &rect(10.0, 0.0)), 0.0);
        let diamond = [[3.5, 1.5], [2.5, 2.5], [1.5, 1.5], [2.5, 0.5]];
        assert_eq!(cross_depth(&[[-1.8, -0.8], [1.8, -0.8], [1.8, 0.8], [-1.8, 0.8]], &diamond), 0.0);
        // a corner told twice is no edge; shapes without an edge, or with a corner that is not a number: 0
        let mut twice = rect(0.0, 0.0);
        twice.push([-2.0, 1.0]);
        assert!(near(cross_depth(&twice, &rect(1.0, 0.0)), 2.0, 1e-9));
        assert_eq!(cross_depth(&[[0.0, 0.0]; 2], &[[0.0, 0.0]]), 0.0);
        assert_eq!(cross_depth(&rect(0.0, 0.0), &rect(f64::NAN, 0.0)), 0.0);
    }

    #[test]
    fn moved_left_out_or_as_they_are() {
        // 1.1 m of 4, end to end: 0.275 of the smaller one, 1.1 m deep; moved 0.365 m to the right, to 0.735 m deep
        let put = kept_apart(&[row("a", rect(0.0, 0.0), 2, 2.0), row("b", rect(2.9, 0.0), 2, 1.0)], 0.25, 0.4, 0.75);
        let [dx, dy] = put["b"].unwrap();
        assert!(near(dx, 0.365, 1e-3) && dy.abs() < 1e-9, "{dx} {dy}");
        assert!(overlap_share(&rect(0.0, 0.0), &rect(2.9 + dx, dy)) <= OVERLAP);
        assert!(near(cross_depth(&rect(0.0, 0.0), &rect(2.9 + dx, dy)), 0.735, 1e-3));
        // by the share alone (no depth asked) it would be moved 0.12 m, to 0.245
        let rows = [row("a", rect(0.0, 0.0), 2, 2.0), row("b", rect(2.9, 0.0), 2, 1.0)];
        let [dx, _] = kept_apart(&rows, 0.25, 0.4, f64::INFINITY)["b"].unwrap();
        assert!(near(dx, 0.12, 1e-3) && near(overlap_share(&rect(0.0, 0.0), &rect(2.9 + dx, 0.0)), 0.245, 1e-3));
        // the surer one stays where it is, whichever comes first
        let surer = kept(&[row("a", rect(0.0, 0.0), 2, 1.0), row("b", rect(2.9, 0.0), 2, 2.0)]);
        assert_eq!(surer.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["a"]);
        // too far to move: left out
        assert_eq!(kept(&[row("a", rect(0.0, 0.0), 2, 0.0), row("b", rect(1.0, 0.0), 2, 0.0)]), [("b".into(), None)]);
        // under a quarter but 0.9 m deep: moved 0.165 m; under a quarter and 0.7 m deep: as they are
        let deep = kept(&[row("a", rect(0.0, 0.0), 2, 0.0), row("b", rect(3.1, 0.0), 2, 0.0)]);
        assert!(near(deep[0].1.unwrap()[0], 0.165, 1e-3));
        assert!(kept(&[row("a", rect(0.0, 0.0), 2, 0.0), row("b", rect(3.3, 0.0), 2, 0.0)]).is_empty());
        // the one not seen goes, however sure
        let held = kept(&[row("a", rect(0.0, 0.0), 1, 9.0), row("b", rect(2.9, 0.0), 2, 0.0)]);
        assert_eq!(held, [("a".to_owned(), None)]);
        // three on one spot: the first stays
        let three =
            [row("c", rect(0.0, 0.0), 2, 0.0), row("a", rect(0.0, 0.0), 2, 0.0), row("b", rect(0.1, 0.0), 2, 0.0)];
        assert_eq!(kept(&three), [("b".to_owned(), None), ("c".to_owned(), None)]);
        // b, moved 0.365 m out of a's way, overlaps c by less than a quarter, 0.51 m deep; a corner told twice is no edge
        let mut b = rect(2.9, 0.0);
        b.push(b[3]);
        let chain = [row("a", rect(0.0, 0.0), 2, 3.0), row("b", b, 2, 2.0), row("c", rect(2.9, -1.49), 2, 1.0)];
        let put = kept(&chain);
        assert_eq!(put.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["b"]);
        assert!(near(put[0].1.unwrap()[0], 0.365, 1e-3));
    }

    /// a and c lie wholly inside b, less sure than a and surer than c. The pair b, c is deeper (2 m against 1 m), so it
    /// comes first: c is left out, then b (in the order of their keys b would go first, and c would stay).
    #[test]
    fn the_most_overlapping_first_then_the_deepest() {
        let square = |x: f64, side: f64| {
            let h = side / 2.0;
            vec![[x - h, -h], [x + h, -h], [x + h, h], [x - h, h]]
        };
        let b = vec![[-8.0, -2.0], [8.0, -2.0], [8.0, 2.0], [-8.0, 2.0]];
        let rows = [row("a", square(-6.0, 1.0), 2, 3.0), row("b", b, 2, 2.0), row("c", square(6.0, 2.0), 2, 1.0)];
        let (ab, bc) = ((&rows[0].shape, &rows[1].shape), (&rows[1].shape, &rows[2].shape));
        assert_eq!((overlap_share(ab.0, ab.1), overlap_share(bc.0, bc.1)), (1.0, 1.0));
        assert_eq!((cross_depth(ab.0, ab.1), cross_depth(bc.0, bc.1)), (1.0, 2.0));
        assert_eq!(kept(&rows), [("b".to_owned(), None), ("c".to_owned(), None)]);
    }

    #[test]
    fn two_that_cross() {
        // a '+' of two semi-trailers is 2.5 m deep, far more than 0.4 m from parted: the less sure one is left out
        assert_eq!(kept(&[row("a", semi(0.0, 0.0), 2, 2.0), row("b", semi(0.0, 90.0), 2, 1.0)]), [("b".into(), None)]);
        // and of a '+' the one not seen at that moment, however sure
        assert_eq!(kept(&[row("a", semi(0.0, 0.0), 1, 9.0), row("b", semi(0.0, 90.0), 2, 0.0)]), [("a".into(), None)]);
        // end to end: 0.9 m deep, moved 0.165 m; 1.3 m deep, left out; 0.7 m deep, as they are
        let end = kept(&[row("a", semi(0.0, 0.0), 2, 0.0), row("b", semi(15.6, 0.0), 2, 0.0)]);
        assert!(near(end[0].1.unwrap()[0], 0.165, 1e-3));
        assert_eq!(kept(&[row("a", semi(0.0, 0.0), 2, 0.0), row("b", semi(15.2, 0.0), 2, 0.0)]), [("b".into(), None)]);
        assert!(kept(&[row("a", semi(0.0, 0.0), 2, 0.0), row("b", semi(15.8, 0.0), 2, 0.0)]).is_empty());
        // a 'V' of two cars 0.99 m deep: moved 0.26 m along the normal of the edge it is least deep across, to 0.735 m
        let v = kept(&[row("a", car(0.0, 0.0, 0.0), 2, 2.0), row("b", car(3.34, 1.59, 45.0), 2, 1.0)]);
        let [vx, vy] = v[0].1.unwrap();
        assert!(near(vx, 0.1813, 1e-4) && near(vy, 0.1813, 1e-4), "{vx} {vy}");
        assert!(near(cross_depth(&car(0.0, 0.0, 0.0), &car(3.34 + vx, 1.59 + vy, 45.0)), 0.735, 1e-3));
        // deeper, 1.42 m: left out
        let deeper = kept(&[row("a", car(0.0, 0.0, 0.0), 2, 2.0), row("b", car(2.74, 1.59, 45.0), 2, 1.0)]);
        assert_eq!(deeper, [("b".into(), None)]);
        // two octagons as wide as a truck, 1.7 m apart: 0.22 of the smaller one but 0.8 m deep, moved 0.065 m
        assert!(near(overlap_share(&octagon(0.0, 2.5), &octagon(1.7, 2.5)), 0.2218, 1e-4));
        let round = kept(&[row("a", octagon(0.0, 2.5), 2, 0.0), row("b", octagon(1.7, 2.5), 2, 0.0)]);
        assert!(near(round[0].1.unwrap()[0], 0.065, 1e-3));
        assert!(kept(&[row("a", octagon(0.0, 2.5), 2, 0.0), row("b", octagon(1.8, 2.5), 2, 0.0)]).is_empty());
    }
}
