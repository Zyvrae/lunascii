//! Small deterministic hashes, PRNGs and value noise shared by the looks and
//! the intro. Ported from the JavaScript helpers in bas3line/ascii (MIT).

/// mulberry32: a tiny 32-bit PRNG returning floats in [0, 1).
#[derive(Clone)]
pub struct Mulberry(u32);

impl Mulberry {
    pub fn new(seed: u32) -> Self {
        Mulberry(seed)
    }
    #[inline]
    pub fn next_f32(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let a = self.0;
        let mut t = (a ^ (a >> 15)).wrapping_mul(1 | a);
        t = (t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t))) ^ t;
        ((t ^ (t >> 14)) as f64 / 4_294_967_296.0) as f32
    }
    #[inline]
    pub fn below(&mut self, n: usize) -> usize {
        ((self.next_f32() * n as f32) as usize).min(n.saturating_sub(1))
    }
}

/// Integer hash of two values, in [0, 1).
#[inline]
pub fn hash2(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x27d4_eb2d) ^ (y as u32).wrapping_mul(0x1656_67b1);
    h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    ((h ^ (h >> 16)) as f64 / 4_294_967_296.0) as f32
}

/// Integer hash of three values, in [0, 1).
#[inline]
pub fn hash3(a: i32, b: i32, c: i32) -> f32 {
    let mut h = (a as u32).wrapping_mul(0x27d4_eb2d) ^ (b as u32).wrapping_mul(0x1656_67b1) ^ (c as u32).wrapping_mul(0x2545_f491);
    h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    ((h ^ (h >> 16)) as f64 / 4_294_967_296.0) as f32
}

/// The matrix-rain hash (different constants, kept for faithfulness).
#[inline]
pub fn hash_rain(a: i32, b: i32, c: i32) -> f32 {
    let mut h = (a as u32)
        .wrapping_mul(374_761_393)
        .wrapping_add((b as u32).wrapping_mul(668_265_263))
        .wrapping_add((c as u32).wrapping_mul(2_246_822_519));
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) as f64 / 4_294_967_296.0) as f32
}

#[inline]
pub fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

#[inline]
pub fn smooth(a: f32, b: f32, v: f32) -> f32 {
    let x = ((v - a) / (b - a)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// 2D value noise in [0, 1).
pub fn noise(x: f32, y: f32) -> f32 {
    let i = x.floor();
    let j = y.floor();
    let u = ease(x - i);
    let v = ease(y - j);
    let (i, j) = (i as i32, j as i32);
    let a = hash2(i, j);
    let b = hash2(i + 1, j);
    let c = hash2(i, j + 1);
    let d = hash2(i + 1, j + 1);
    a + (b - a) * u + (c - a) * v + (a - b - c + d) * u * v
}

/// HSV (all in [0,1]) to RGB bytes.
pub fn hsv(h: f32, s: f32, v: f32) -> [u8; 3] {
    let h = (h - h.floor()) * 6.0;
    let i = h.floor() as i32;
    let f = h - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    let (r, g, b) = match i {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [(r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8]
}

/// 4x4 Bayer threshold for cell (x, y), in (0, 1): an ordered-dither offset
/// that breaks flat areas into a fine, stable pattern instead of bands.
#[inline]
pub fn bayer(x: usize, y: usize) -> f32 {
    const M: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    (M[(y & 3) * 4 + (x & 3)] as f32 + 0.5) / 16.0
}

/// Linear blend of two colours.
pub fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2])]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mulberry_is_deterministic_and_in_range() {
        let mut a = Mulberry::new(9);
        let mut b = Mulberry::new(9);
        for _ in 0..1000 {
            let x = a.next_f32();
            assert_eq!(x, b.next_f32());
            assert!((0.0..1.0).contains(&x));
        }
    }
    #[test]
    fn bayer_covers_its_range_evenly() {
        let mut v: Vec<f32> = (0..16).map(|i| bayer(i % 4, i / 4)).collect();
        v.sort_by(f32::total_cmp);
        for (i, x) in v.iter().enumerate() {
            assert!((x - (i as f32 + 0.5) / 16.0).abs() < 1e-6);
        }
        assert_eq!(bayer(1, 2), bayer(5, 6));
    }
    #[test]
    fn noise_in_range() {
        for i in 0..200 {
            let v = noise(i as f32 * 0.37, i as f32 * 0.11);
            assert!((0.0..=1.0).contains(&v));
        }
    }
}
