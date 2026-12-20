//! Human-like mouse paths and typing rhythm.
//!
//! Each profile gets a stable "hand" from its seed (how fast it moves and
//! types, how often it mistypes), and every action adds its own variation,
//! so two runs of one profile look like the same person, not a replay.

use std::time::{SystemTime, UNIX_EPOCH};

/// Small, fast PRNG (SplitMix64). Not for anything secret.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed ^ 0x9E37_79B9_7F4A_7C15)
    }

    /// Seeded from the clock, for per-run variation.
    pub fn from_clock() -> Self {
        let t = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1);
        Self::new(t)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in [0, 1).
    pub fn f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.f64()
    }

    /// Roughly normal (mean 0, sd 1), from the sum of uniforms.
    pub fn normal(&mut self) -> f64 {
        (0..6).map(|_| self.f64()).sum::<f64>() - 3.0
    }

    pub fn chance(&mut self, p: f64) -> bool {
        self.f64() < p
    }
}

/// The stable traits of one simulated person.
#[derive(Debug, Clone, PartialEq)]
pub struct Hand {
    /// Multiplier on mouse movement time (0.8 = quicker than average).
    pub mouse_speed: f64,
    /// Mean delay between keystrokes, ms.
    pub key_ms: f64,
    /// Chance of hitting a neighbouring key per letter.
    pub typo_rate: f64,
}

impl Hand {
    pub fn from_seed(seed: u64) -> Self {
        let mut r = Rng::new(seed.rotate_left(17));
        Self {
            mouse_speed: r.range(0.8, 1.25),
            key_ms: r.range(70.0, 150.0),
            typo_rate: r.range(0.005, 0.025),
        }
    }
}

/// A point on screen, CSS pixels from the top-left of the viewport.
pub type Pt = (f64, f64);

/// One mouse move: where to go and how long to wait before the next one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoveStep {
    pub at: Pt,
    pub wait_ms: u64,
}

/// A curved path from `from` to `to` that speeds up and slows down like a
/// hand does. `width` is the target's size; small targets take longer
/// (Fitts's law). Long moves sometimes overshoot and come back.
pub fn mouse_path(rng: &mut Rng, hand: &Hand, from: Pt, to: Pt, width: f64) -> Vec<MoveStep> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < 2.0 {
        return vec![MoveStep { at: to, wait_ms: 0 }];
    }
    let w = width.max(4.0);
    let total_ms =
        ((120.0 + 110.0 * (dist / w + 1.0).log2()) * hand.mouse_speed * rng.range(0.85, 1.15))
            .clamp(80.0, 1600.0);
    let mut out = Vec::new();
    let overshoot = dist > 250.0 && rng.chance(0.3);
    let end = if overshoot {
        let k = rng.range(0.03, 0.08);
        (
            to.0 + dx * k + rng.normal() * 3.0,
            to.1 + dy * k + rng.normal() * 3.0,
        )
    } else {
        to
    };
    curve(
        rng,
        from,
        end,
        if overshoot { total_ms * 0.85 } else { total_ms },
        &mut out,
    );
    if overshoot {
        let back_ms = rng.range(90.0, 180.0);
        curve(rng, end, to, back_ms, &mut out);
    }
    if let Some(last) = out.last_mut() {
        last.at = to;
    }
    out
}

/// Cubic Bézier from `a` to `b` with control points pushed sideways, sampled
/// on a minimum-jerk time curve.
fn curve(rng: &mut Rng, a: Pt, b: Pt, ms: f64, out: &mut Vec<MoveStep>) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let dist = (dx * dx + dy * dy).sqrt().max(1.0);
    // Unit normal to the straight line.
    let (nx, ny) = (-dy / dist, dx / dist);
    let bend = dist * rng.range(0.05, 0.25) * if rng.chance(0.5) { 1.0 } else { -1.0 };
    let c1 = (
        a.0 + dx * rng.range(0.2, 0.4) + nx * bend,
        a.1 + dy * rng.range(0.2, 0.4) + ny * bend,
    );
    let c2 = (
        a.0 + dx * rng.range(0.6, 0.8) + nx * bend * rng.range(0.3, 0.9),
        a.1 + dy * rng.range(0.6, 0.8) + ny * bend * rng.range(0.3, 0.9),
    );
    let n = ((dist / 14.0) as usize).clamp(6, 70);
    let mut last_t = 0.0;
    for i in 1..=n {
        let tau = i as f64 / n as f64;
        // Minimum-jerk position profile: slow start, fast middle, slow end.
        let s = tau * tau * tau * (10.0 - 15.0 * tau + 6.0 * tau * tau);
        let p = bezier(a, c1, c2, b, s);
        let jitter = if i < n { 0.6 } else { 0.0 };
        let at = (p.0 + rng.normal() * jitter, p.1 + rng.normal() * jitter);
        let t = ms * tau;
        out.push(MoveStep {
            at,
            wait_ms: (t - last_t).round().max(1.0) as u64,
        });
        last_t = t;
    }
}

fn bezier(a: Pt, c1: Pt, c2: Pt, b: Pt, t: f64) -> Pt {
    let u = 1.0 - t;
    let (w0, w1, w2, w3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    (
        w0 * a.0 + w1 * c1.0 + w2 * c2.0 + w3 * b.0,
        w0 * a.1 + w1 * c1.1 + w2 * c2.1 + w3 * b.1,
    )
}

/// Where to click inside a box: near the middle, rarely at the edge.
pub fn click_point(rng: &mut Rng, x: f64, y: f64, w: f64, h: f64) -> Pt {
    let px = (0.5 + rng.normal() * 0.12).clamp(0.2, 0.8);
    let py = (0.5 + rng.normal() * 0.12).clamp(0.25, 0.75);
    (x + w * px, y + h * py)
}

/// Delay before the next keystroke. Longer after spaces and punctuation,
/// and now and then a thinking pause.
pub fn key_delay(rng: &mut Rng, hand: &Hand, prev: Option<char>) -> u64 {
    let mut ms = hand.key_ms * (1.0 + rng.normal() * 0.25).max(0.35);
    if matches!(prev, Some(' ' | '.' | ',' | '@' | '-' | '_')) {
        ms *= rng.range(1.2, 1.8);
    }
    if rng.chance(0.03) {
        ms += rng.range(250.0, 700.0);
    }
    ms.clamp(20.0, 1500.0) as u64
}

/// A key next to `c` on a QWERTY keyboard, keeping the case.
pub fn neighbour_key(rng: &mut Rng, c: char) -> Option<char> {
    const ROWS: [&str; 3] = ["qwertyuiop", "asdfghjkl", "zxcvbnm"];
    let lower = c.to_ascii_lowercase();
    for (r, row) in ROWS.iter().enumerate() {
        if let Some(i) = row.find(lower) {
            let mut near: Vec<char> = Vec::new();
            let b = row.as_bytes();
            if i > 0 {
                near.push(b[i - 1] as char);
            }
            if i + 1 < b.len() {
                near.push(b[i + 1] as char);
            }
            for other in [r.wrapping_sub(1), r + 1] {
                if let Some(o) = ROWS.get(other)
                    && let Some(&ch) = o.as_bytes().get(i)
                {
                    near.push(ch as char);
                }
            }
            let pick = near[(rng.next_u64() % near.len() as u64) as usize];
            return Some(if c.is_ascii_uppercase() {
                pick.to_ascii_uppercase()
            } else {
                pick
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hand_is_stable_per_seed() {
        assert_eq!(Hand::from_seed(42), Hand::from_seed(42));
        assert_ne!(Hand::from_seed(42), Hand::from_seed(43));
    }

    #[test]
    fn path_ends_on_target_and_takes_human_time() {
        let mut rng = Rng::new(7);
        let hand = Hand::from_seed(1);
        for _ in 0..50 {
            let to = (rng.range(0.0, 1200.0), rng.range(0.0, 800.0));
            let path = mouse_path(&mut rng, &hand, (10.0, 10.0), to, 40.0);
            assert_eq!(path.last().unwrap().at, to);
            let ms: u64 = path.iter().map(|s| s.wait_ms).sum();
            assert!((60..=2200).contains(&ms), "{ms} ms");
            // No teleports: consecutive points stay close.
            let mut prev = (10.0, 10.0);
            for s in &path {
                let d = ((s.at.0 - prev.0).powi(2) + (s.at.1 - prev.1).powi(2)).sqrt();
                assert!(d < 150.0, "jump of {d}px");
                prev = s.at;
            }
        }
    }

    #[test]
    fn click_point_stays_inside() {
        let mut rng = Rng::new(3);
        for _ in 0..200 {
            let (x, y) = click_point(&mut rng, 100.0, 50.0, 80.0, 20.0);
            assert!((100.0..=180.0).contains(&x) && (50.0..=70.0).contains(&y));
        }
    }

    #[test]
    fn neighbours_are_letters_nearby() {
        let mut rng = Rng::new(5);
        for _ in 0..50 {
            let n = neighbour_key(&mut rng, 'g').unwrap();
            assert!(
                "fhtyvbr".contains(n) || "ty".contains(n) || "vb".contains(n),
                "{n}"
            );
        }
        assert!(neighbour_key(&mut rng, 'Q').unwrap().is_ascii_uppercase());
        assert_eq!(neighbour_key(&mut rng, '1'), None);
    }
}
