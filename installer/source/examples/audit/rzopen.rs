//! rzopen: opens the packed files (NAME.rz) of the RAC-RS 3 port of the user's own disc. A program of its own, GPL-3.0, like the port whose published
//! format it follows. Lightbox only starts it. It never writes next to the game's files.
//!   rzopen open LIST          LIST: lines "IN<TAB>OUT". Every file is checked against the sum in its head.
//!   rzopen head BYTES LIST    prints "IN<TAB>real size<TAB>hex of the first BYTES bytes<TAB>picture" (picture = WIDTHxHEIGHTxSTEPS of what is kept as a picture)
//! IN may also be a plain file: it is copied or read as it is. The files are read one after the other (hard disks), the work is shared out.
use std::sync::Mutex;
type R<T> = Result<T, String>;
fn no<T>(w: &str) -> R<T> { Err(w.to_string()) }

struct In<'a> { d: &'a [u8], at: usize }
impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> R<&'a [u8]> {
        let e = self.at.checked_add(n).filter(|&e| e <= self.d.len()).ok_or("the file ends too early")?;
        let s = &self.d[self.at..e];
        self.at = e;
        Ok(s)
    }
    fn b(&mut self) -> R<u8> { Ok(self.take(1)?[0]) }
    fn w(&mut self) -> R<u32> { let s = self.take(4)?; Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]])) }
    fn q(&mut self) -> R<u64> { let a = self.w()? as u64; Ok(a | (self.w()? as u64) << 32) }
}

// ---- entropy blocks: 4096 places, 16 states in turn, 16 bit words
struct Places { sym: Vec<u8>, len: Vec<u16>, pos: Vec<u16> }
impl Places { fn new() -> Self { Places { sym: vec![0; 4096], len: vec![0; 4096], pos: vec![0; 4096] } } }

fn block(i: &mut In, out: &mut [u8], t: &mut Places) -> R<()> {
    match i.b()? {
        0 => { let v = i.b()?; out.fill(v); return Ok(()) }
        1 => { out.copy_from_slice(i.take(out.len())?); return Ok(()) }
        2 => {}
        _ => return no("unknown block"),
    }
    let last = i.b()? as usize;
    let (mut s, mut at) = (0usize, 0usize);
    while s <= last {
        let a = i.b()? as usize;
        if a == 0 { s += (i.b()? as usize).max(1); continue }
        let n = if a < 128 { a } else { (a - 128) << 8 | i.b()? as usize };
        if at + n > 4096 { return no("wrong table") }
        for k in 0..n { t.sym[at + k] = s as u8; t.len[at + k] = n as u16; t.pos[at + k] = k as u16 }
        at += n;
        s += 1;
    }
    if at != 4096 { return no("wrong table") }
    let n = i.w()? as usize;
    let body = i.take(n)?;
    if n < 64 { return no("block too short") }
    let mut x = [0u32; 16];
    for (k, x) in x.iter_mut().enumerate() { *x = u32::from_le_bytes([body[4 * k], body[4 * k + 1], body[4 * k + 2], body[4 * k + 3]]) }
    let words = &body[64..];
    let mut p = 0usize;
    for part in out.chunks_mut(16) {
        for (o, x) in part.iter_mut().zip(x.iter_mut()) {
            let k = (*x & 4095) as usize;
            *o = t.sym[k];
            let mut v = (t.len[k] as u32).wrapping_mul(*x >> 12).wrapping_add(t.pos[k] as u32);
            if v < 65536 {
                if p + 2 > words.len() { return no("block ends too early") }
                v = v << 16 | words[p] as u32 | (words[p + 1] as u32) << 8;
                p += 2;
            }
            *x = v;
        }
    }
    Ok(())
}
fn blocks(i: &mut In, out: &mut [u8], size: usize, t: &mut Places) -> R<()> {
    for c in out.chunks_mut(size.max(1)) { block(i, c, t)? }
    Ok(())
}

// ---- repeats: five streams (plain bytes, lengths, three bytes of the distance)
fn repeats(i: &mut In, out: &mut [u8], t: &mut Places) -> R<()> {
    let mut s: [Vec<u8>; 5] = Default::default();
    for v in s.iter_mut() {
        let n = i.w()? as usize;
        if n > 2 * out.len() + 16 { return no("stream too long") }
        v.resize(n, 0);
        blocks(i, v, 16384, t)?;
    }
    let [lit, num, near, mid, far] = &s;
    let mut n = 0usize;
    let mut number = || -> R<usize> {
        let mut v = 0usize;
        loop { let b = *num.get(n).ok_or("lengths end too early")?; n += 1; v += b as usize; if b < 255 { return Ok(v) } }
    };
    let (mut o, mut l, mut f, mut back) = (0usize, 0usize, 0usize, 0usize);
    for &top in far {
        let run = number()?;
        let len = number()? + 4;
        if run > out.len() - o || run > lit.len() - l { return no("bytes run over") }
        out[o..o + run].copy_from_slice(&lit[l..l + run]);
        o += run;
        l += run;
        if top != 255 {
            let (a, b) = (near.get(f).ok_or("distance missing")?, mid.get(f).ok_or("distance missing")?);
            back = *a as usize | (*b as usize) << 8 | (top as usize) << 16;
            f += 1;
        }
        if back == 0 || back > o || len > out.len() - o { return no("wrong distance") }
        if back >= len { out.copy_within(o - back..o - back + len, o) } else { for k in o..o + len { out[k] = out[k - back] } }
        o += len;
    }
    if lit.len() - l != out.len() - o { return no("bytes left over") }
    out[o..].copy_from_slice(&lit[l..]);
    Ok(())
}
fn run(d: &[u8], out: &mut [u8], t: &mut Places) -> R<()> {
    let mut i = In { d, at: 0 };
    let way = i.b()?;
    match way {
        0 => return repeats(&mut i, out, t),
        3 => { out.copy_from_slice(i.take(out.len())?); return Ok(()) }
        1 | 2 => {}
        _ => return no("unknown run"),
    }
    let (step, how) = (i.b()? as usize, i.b()?);
    if step == 0 || how > 2 { return no("unknown run") }
    let mut p = vec![0u8; out.len()];
    if way == 1 { blocks(&mut i, &mut p, 16384, t)? } else { repeats(&mut i, &mut p, t)? }
    let mut from = 0;
    for c in 0..step.min(out.len()) {
        let mut last = 0u8;
        let mut k = c;
        while k < out.len() {
            let v = p[from];
            last = match how { 0 => v, 1 => last.wrapping_add((v >> 1) ^ (v & 1).wrapping_neg()), _ => last ^ v };
            out[k] = last;
            from += 1;
            k += step;
        }
    }
    Ok(())
}

// ---- pictures with their smaller steps
fn picture(d: &[u8], shape: &[(usize, usize, usize)], t: &mut Places) -> R<Vec<Vec<u8>>> {
    let mut i = In { d, at: 0 };
    let mut all: Vec<Vec<u8>> = Vec::with_capacity(shape.len());
    for (n, &(_, w, bytes)) in shape.iter().enumerate() {
        if w == 0 || bytes % (4 * w) != 0 { return no("wrong picture") }
        let h = bytes / 4 / w;
        let tag = i.b()?;
        let mut img = vec![0u8; bytes];
        let big = if tag >= 254 {
            let b = all.last().ok_or("no larger step")?;
            if b.len() != 4 * bytes || shape[n - 1].1 != 2 * w { return no("wrong larger step") }
            Some(b)
        } else { None };
        let green = if big.is_some() { tag == 254 } else { tag & 4 != 0 };
        let rows = (16384 / w).max(1);
        let mut planes = vec![0u8; 4 * w * rows.min(h.max(1))];
        let mut y = 0;
        while y < h {
            let many = rows.min(h - y);
            let m = many * w;
            blocks(&mut i, &mut planes[..4 * m], m, t)?;
            for k in 0..m {
                let open = |v: u8| (v >> 1) ^ (v & 1).wrapping_neg();
                let g = open(planes[m + k]);
                let e = if green { g } else { 0 };
                let add = [open(planes[k]).wrapping_add(e), g, open(planes[2 * m + k]).wrapping_add(e), open(planes[3 * m + k])];
                let (x, r) = (k % w, y + k / w);
                let at = 4 * (r * w + x);
                for c in 0..4 {
                    let guess = if let Some(b) = big {
                        let q = 4 * (2 * r * 2 * w + 2 * x) + c;
                        ((b[q] as u16 + b[q + 4] as u16 + b[q + 8 * w] as u16 + b[q + 8 * w + 4] as u16 + 2) >> 2) as u8
                    } else {
                        let up = if r > 0 { img[at + c - 4 * w] } else if x > 0 { img[at + c - 4] } else { 0 };
                        let left = if x > 0 { img[at + c - 4] } else { up };
                        let corner = if r > 0 && x > 0 { img[at + c - 4 * w - 4] } else { up };
                        match tag & 3 {
                            0 => left,
                            1 => ((left as u16 + up as u16 + 1) >> 1) as u8,
                            3 => up,
                            _ => { let (lo, hi) = (left.min(up), left.max(up)); if corner >= hi { lo } else if corner <= lo { hi } else { left.wrapping_add(up).wrapping_sub(corner) } }
                        }
                    };
                    img[at + c] = add[c].wrapping_add(guess);
                }
            }
            y += many;
        }
        all.push(img);
    }
    Ok(all)
}

enum Kind { Bytes(usize, usize), Picture(Vec<(usize, usize, usize)>) }
struct Head { size: usize, sum: u32, parts: Vec<(Kind, usize, usize)> }
/// Gives None when `d` is too short for the whole head.
fn head(d: &[u8]) -> Option<R<Head>> {
    let mut i = In { d, at: 8 };
    let r = (|| -> R<Head> {
        let (size, sum, n) = (i.q()? as usize, i.w()?, i.w()? as usize);
        let mut parts = Vec::new();
        for _ in 0..n {
            let k = i.b()? as usize;
            let kind = if k == 0 { let at = i.q()? as usize; Kind::Bytes(at, i.w()? as usize) } else {
                let mut v = Vec::with_capacity(k);
                for _ in 0..k { let at = i.q()? as usize; let w = i.w()? as usize; v.push((at, w, i.w()? as usize)) }
                Kind::Picture(v)
            };
            parts.push((kind, i.w()? as usize, 0));
        }
        let mut at = i.at;
        for p in parts.iter_mut() { p.2 = at; at += p.1 }
        Ok(Head { size, sum, parts })
    })();
    if r.is_err() && i.at + 32 > d.len() { None } else { Some(r) }
}

fn crc(d: &[u8]) -> u32 {
    static T: std::sync::OnceLock<[[u32; 256]; 8]> = std::sync::OnceLock::new();
    let t = T.get_or_init(|| {
        let mut t = [[0u32; 256]; 8];
        for i in 0..256u32 { let mut c = i; for _ in 0..8 { c = if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 } } t[0][i as usize] = c }
        for k in 1..8 { for i in 0..256 { let c = t[k - 1][i]; t[k][i] = t[0][(c & 255) as usize] ^ (c >> 8) } }
        t
    });
    let mut c = !0u32;
    let mut it = d.chunks_exact(8);
    for b in &mut it {
        let a = c ^ u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        c = t[7][(a & 255) as usize] ^ t[6][(a >> 8 & 255) as usize] ^ t[5][(a >> 16 & 255) as usize] ^ t[4][(a >> 24) as usize]
            ^ t[3][b[4] as usize] ^ t[2][b[5] as usize] ^ t[1][b[6] as usize] ^ t[0][b[7] as usize];
    }
    for &b in it.remainder() { c = t[0][((c ^ b as u32) & 255) as usize] ^ (c >> 8) }
    !c
}
const MAGIC: &[u8] = b"RACSLIM1";

/// The whole file, the parts shared out among a few threads.
pub fn whole(d: &[u8], threads: usize) -> R<Vec<u8>> {
    if !d.starts_with(MAGIC) { return Ok(d.to_vec()) }
    let h = head(d).ok_or("the head is not whole")??;
    if h.size > 768 << 20 { return no("too large") }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out = Mutex::new((vec![0u8; h.size], None::<String>));
    let work = || {
        let mut t = Places::new();
        loop {
            let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some((kind, len, at)) = h.parts.get(k) else { break };
            let r = (|| -> R<()> {
                let body = d.get(*at..at + len).ok_or("the file ends too early")?;
                match kind {
                    Kind::Bytes(at, len) => {
                        if at + len > h.size { return no("wrong place") }
                        let mut v = vec![0u8; *len];
                        run(body, &mut v, &mut t)?;
                        out.lock().unwrap().0[*at..at + len].copy_from_slice(&v);
                    }
                    Kind::Picture(s) => {
                        if s.iter().any(|x| x.0 + x.2 > h.size) { return no("wrong place") }
                        let v = picture(body, s, &mut t)?;
                        let mut o = out.lock().unwrap();
                        for (x, v) in s.iter().zip(&v) { o.0[x.0..x.0 + x.2].copy_from_slice(v) }
                    }
                }
                Ok(())
            })();
            if let Err(e) = r { out.lock().unwrap().1 = Some(e); break }
        }
    };
    std::thread::scope(|s| { for _ in 1..threads.min(h.parts.len()) { s.spawn(work); } work() });
    let (v, bad) = out.into_inner().unwrap();
    if let Some(e) = bad { return Err(e) }
    if crc(&v) != h.sum { return no("the sum does not match") }
    Ok(v)
}

