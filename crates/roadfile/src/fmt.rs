// Shared by the builder and the reader: numbers, lines, compression, geometry.
pub type P = (i32, i32); // lat, lon in 1e-5 degree
pub const MAGIC: &[u8; 8] = b"RFILE01\0";
/// Raised whenever old readers can no longer read new files.
pub const VERSION: u32 = 3;
pub fn vi(b: &mut Vec<u8>, mut x: u64) {
    while x >= 128 {
        b.push((x as u8) | 128);
        x >>= 7
    }
    b.push(x as u8)
}
pub fn zz(b: &mut Vec<u8>, x: i64) {
    vi(b, ((x << 1) ^ (x >> 63)) as u64)
}
pub struct Rd<'a> {
    pub b: &'a [u8],
    pub i: usize,
}
impl<'a> Rd<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Rd { b, i: 0 }
    }
    pub fn done(&self) -> bool {
        self.i >= self.b.len()
    }
    pub fn u8(&mut self) -> u8 {
        self.i += 1;
        self.b[self.i - 1]
    }
    pub fn v(&mut self) -> u64 {
        let (mut x, mut s) = (0u64, 0);
        loop {
            let c = self.b[self.i];
            self.i += 1;
            x |= ((c & 127) as u64) << s;
            if c < 128 {
                return x;
            }
            s += 7
        }
    }
    pub fn z(&mut self) -> i64 {
        let x = self.v();
        ((x >> 1) as i64) ^ -((x & 1) as i64)
    }
    pub fn s(&mut self) -> String {
        let n = self.v() as usize;
        self.i += n;
        String::from_utf8_lossy(&self.b[self.i - n..self.i]).into_owned()
    }
}
/// several byte columns in one compressed block
pub fn pack(cols: &[&[u8]]) -> Vec<u8> {
    use std::io::Write;
    let mut r = vec![];
    for c in &cols[..cols.len() - 1] {
        vi(&mut r, c.len() as u64)
    }
    for c in cols {
        r.extend_from_slice(c)
    }
    let mut e = flate2::write::DeflateEncoder::new(vec![], flate2::Compression::new(9));
    e.write_all(&r).unwrap();
    e.finish().unwrap()
}
pub fn inflate(b: &[u8]) -> Vec<u8> {
    use std::io::Read;
    let mut o = vec![];
    flate2::read::DeflateDecoder::new(b)
        .read_to_end(&mut o)
        .expect("bad block");
    o
}
pub fn split(r: &[u8], n: usize) -> Vec<&[u8]> {
    let mut d = Rd::new(r);
    let l: Vec<usize> = (0..n - 1).map(|_| d.v() as usize).collect();
    let mut i = d.i;
    let mut o = vec![];
    for x in l {
        o.push(&r[i..i + x]);
        i += x
    }
    o.push(&r[i..]);
    o
}
pub fn metres(p: P, q: P) -> f64 {
    let k = (p.0 as f64 / 1e5).to_radians().cos();
    let dy = (q.0 - p.0) as f64 * 1.1132;
    let dx = (q.1 - p.1) as f64 * 1.1132 * k;
    (dx * dx + dy * dy).sqrt()
}
/// nearest point on a line: (distance in m, share of the length before that point, point as f64 lat/lon 1e-5)
pub fn nearest(l: &[P], q: (f64, f64)) -> (f64, f64, (f64, f64)) {
    let k = (q.0 / 1e5).to_radians().cos();
    let f = |p: P| ((p.1 as f64 - q.1) * 1.1132 * k, (p.0 as f64 - q.0) * 1.1132);
    let mut best = (f64::MAX, 0., (l[0].0 as f64, l[0].1 as f64));
    let mut run = 0.;
    for w in l.windows(2) {
        let ((ax, ay), (bx, by)) = (f(w[0]), f(w[1]));
        let (dx, dy) = (bx - ax, by - ay);
        let n = dx * dx + dy * dy;
        let t = if n > 0. {
            (-(ax * dx + ay * dy) / n).clamp(0., 1.)
        } else {
            0.
        };
        let d = ((ax + t * dx).powi(2) + (ay + t * dy).powi(2)).sqrt();
        if d < best.0 {
            best = (
                d,
                run + t * n.sqrt(),
                (
                    w[0].0 as f64 + t * (w[1].0 - w[0].0) as f64,
                    w[0].1 as f64 + t * (w[1].1 - w[0].1) as f64,
                ),
            )
        }
        run += n.sqrt()
    }
    if run > 0. {
        best.1 /= run
    }
    best
}
pub fn dp(pts: &[P], tol: f64) -> Vec<P> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut keep = vec![false; pts.len()];
    keep[0] = true;
    keep[pts.len() - 1] = true;
    let mut st = vec![(0, pts.len() - 1)];
    while let Some((a, b)) = st.pop() {
        if b <= a + 1 {
            continue;
        }
        let k = (pts[a].0 as f64 / 1e5).to_radians().cos();
        let f = |p: P| {
            (
                (p.1 - pts[a].1) as f64 * 1.1132 * k,
                (p.0 - pts[a].0) as f64 * 1.1132,
            )
        };
        let (bx, by) = f(pts[b]);
        let l = bx * bx + by * by;
        let mut best = (0., a);
        for (i, &p) in pts.iter().enumerate().take(b).skip(a + 1) {
            let (x, y) = f(p);
            let t = if l > 0. {
                ((x * bx + y * by) / l).clamp(0., 1.)
            } else {
                0.
            };
            let d = ((x - t * bx).powi(2) + (y - t * by).powi(2)).sqrt();
            if d > best.0 {
                best = (d, i)
            }
        }
        if best.0 > tol {
            keep[best.1] = true;
            st.push((a, best.1));
            st.push((best.1, b))
        }
    }
    pts.iter().zip(keep).filter(|x| x.1).map(|x| *x.0).collect()
}
/// run f over items on n threads, results in order
pub fn par<T: Sync, R: Send>(items: &[T], n: usize, f: impl Fn(usize, &T) -> R + Sync) -> Vec<R> {
    let c = items.len().div_ceil(n).max(1);
    std::thread::scope(|s| {
        let f = &f;
        let h: Vec<_> = items
            .chunks(c)
            .enumerate()
            .map(|(k, x)| {
                s.spawn(move || {
                    x.iter()
                        .enumerate()
                        .map(|(i, y)| f(k * c + i, y))
                        .collect::<Vec<R>>()
                })
            })
            .collect();
        h.into_iter().flat_map(|x| x.join().unwrap()).collect()
    })
}
pub fn rss_mb() -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find(|l| l.starts_with("VmHWM"))
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<f64>()
        .unwrap()
        / 1024.
}
