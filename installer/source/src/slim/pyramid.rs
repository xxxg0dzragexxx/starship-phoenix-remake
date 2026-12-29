//! One picture (RGBA8) with its smaller steps: a step that is the average of the one before it costs next to nothing.
use super::rans;
pub const BLOCK: usize = 16384;
/// Whole rows, about BLOCK pixels: what one block of each plane holds.
fn rows_of(w: usize) -> usize { (BLOCK / w).max(1) }
#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
pub enum Kind { Left, Avg, Med, Up }
pub const KINDS: [Kind; 4] = [Kind::Left, Kind::Avg, Kind::Med, Kind::Up];
#[inline(always)] fn fold(v: u8) -> u8 { let v = v as i8; ((v << 1) ^ (v >> 7)) as u8 }
#[inline(always)] fn open(v: u8) -> u8 { (v >> 1) ^ (v & 1).wrapping_neg() }
#[inline(always)]
fn guess(k: Kind, a: [u8; 4], b: [u8; 4], c: [u8; 4]) -> [u8; 4] {
	std::array::from_fn(|i| { let (a, b, c) = (a[i], b[i], c[i]); match k {
		Kind::Left => a,
		Kind::Up => b,
		Kind::Avg => ((u16::from(a) + u16::from(b) + 1) >> 1) as u8, // as the processor's own average
		Kind::Med => { let (lo, hi) = (a.min(b), a.max(b)); if c >= hi { lo } else if c <= lo { hi } else { a.wrapping_add(b).wrapping_sub(c) } }
	}})
}
#[inline(always)] pub fn unmix(s: [u8; 4], g: [u8; 4], green: bool) -> [u8; 4] {
	let d = s.map(open); let e = if green { d[1] } else { 0 };
	[g[0].wrapping_add(d[0]).wrapping_add(e), g[1].wrapping_add(d[1]), g[2].wrapping_add(d[2]).wrapping_add(e), g[3].wrapping_add(d[3])]
}
fn px(d: &[u8]) -> &[[u8; 4]] { d.as_chunks::<4>().0 }
/// the average of four pixels, halves upwards
#[inline(always)] fn half(big: &[[u8; 4]], bw: usize, x: usize, y: usize) -> [u8; 4] {
	let i = 2 * y * bw + 2 * x; let (a, b, c, d) = (big[i], big[i + 1], big[i + bw], big[i + bw + 1]);
	std::array::from_fn(|k| ((u16::from(a[k]) + u16::from(b[k]) + u16::from(c[k]) + u16::from(d[k]) + 2) >> 2) as u8)
}
/// The four values of the pixels, each on its own.
type Planes = [Vec<u8>; 4];
fn split(d: &[u8], out: &mut Planes) {
	for (c, o) in out.iter_mut().enumerate() { o.clear(); o.extend(px(d).iter().map(|p| p[c])) }
}
/// Red and blue against green, then small numbers first.
fn finish(p: &mut Planes, green: bool) {
	let [r, g, b, _] = p;
	if green { for v in [r, b] { v.iter_mut().zip(&*g).for_each(|(v, g)| *v = v.wrapping_sub(*g)) } }
	for v in p { v.iter_mut().for_each(|v| *v = fold(*v)) }
}
/// What `guess` leaves of one value, not folded.
fn residual(img: &[u8], w: usize, k: Kind, out: &mut Vec<u8>) {
	out.clear();
	out.resize(img.len(), 0);
	for (y, (o, row)) in out.chunks_mut(w).zip(img.chunks(w)).enumerate() {
		let up = if y > 0 { &img[(y - 1) * w..][..w] } else { row };
		if y == 0 {
			// left stands for everything that is not there
			o[0] = row[0];
			for x in 1..w { let l = row[x - 1]; o[x] = row[x].wrapping_sub(guess1(k, l, l, l)) }
			continue;
		}
		o[0] = row[0].wrapping_sub(up[0]);
		let (o, now, a, b, c) = (&mut o[1..], &row[1..], &row[..w - 1], &up[1..], &up[..w - 1]);
		let n = w - 1;
		let (o, now, a, b, c) = (&mut o[..n], &now[..n], &a[..n], &b[..n], &c[..n]);
		match k {
			Kind::Left => for i in 0..n { o[i] = now[i].wrapping_sub(a[i]) },
			Kind::Up => for i in 0..n { o[i] = now[i].wrapping_sub(b[i]) },
			Kind::Avg => for i in 0..n { o[i] = now[i].wrapping_sub((a[i] | b[i]) - ((a[i] ^ b[i]) >> 1)) },
			// the middle one of a, b and a + b - c: no question, so that many go at once
			Kind::Med => for i in 0..n {
				let (lo, hi) = (a[i].min(b[i]), a[i].max(b[i]));
				let c = c[i].clamp(lo, hi);
				o[i] = now[i].wrapping_sub(lo.wrapping_add(hi).wrapping_sub(c));
			},
		}
	}
}
fn guess1(k: Kind, a: u8, b: u8, c: u8) -> u8 { guess(k, [a; 4], [b; 4], [c; 4])[0] }
/// What the average of the step before leaves of one value, not folded.
fn halved(img: &[u8], big: &[u8], w: usize, out: &mut Vec<u8>) {
	out.clear();
	out.resize(img.len(), 0);
	for ((o, row), two) in out.chunks_mut(w).zip(img.chunks(w)).zip(big.chunks(4 * w)) {
		let (a, b) = (two[..2 * w].as_chunks::<2>().0, two[2 * w..].as_chunks::<2>().0);
		for (((o, v), a), b) in o.iter_mut().zip(row).zip(a).zip(b) {
			*o = v.wrapping_sub(((u16::from(a[0]) + u16::from(a[1]) + u16::from(b[0]) + u16::from(b[1]) + 2) >> 2) as u8);
		}
	}
}
fn write(p: &Planes, w: usize, out: &mut Vec<u8>) {
	let n = p[0].len(); let mut i = 0;
	while i < n { let e = (i + rows_of(w) * w).min(n); for c in p { rans::put(&c[i..e], out) } i = e }
}
pub fn encode(levels: &[(&[u8], usize)], out: &mut Vec<u8>, only: Option<(Kind, bool)>) {
	let (mut now, mut before, mut raw, mut p) = (Planes::default(), Planes::default(), Planes::default(), Planes::default());
	for (n, &(d, w)) in levels.iter().enumerate() {
		std::mem::swap(&mut now, &mut before);
		split(d, &mut now);
		let h = now[0].len() / w;
		if n > 0 {
			let (big, bw) = levels[n - 1]; let bh = big.len() / 4 / bw;
			if bw == 2 * w && bh == 2 * h {
				for c in 0..4 { halved(&now[c], &before[c], w, &mut raw[c]) }
				p.clone_from(&raw);
				finish(&mut p, false);
				let c0: f32 = p.iter().map(|p| rans::cost(p)).sum();
				if c0 < d.len() as f32 * 0.35 { out.push(255); write(&p, w, out) }
				else { finish(&mut raw, true); out.push(254); write(&raw, w, out) }
				continue;
			}
		}
		let best = only.unwrap_or_else(|| {
			// a sample: 64 rows from the middle
			let rows = h.min(64); let from = (h - rows) / 2 * w;
			let mut best = (f32::MAX, Kind::Left, false);
			for k in KINDS {
				for c in 0..4 { residual(&now[c][from..from + rows * w], w, k, &mut raw[c]) }
				for g in [false, true] {
					p.clone_from(&raw);
					finish(&mut p, g);
					let c: f32 = p.iter().map(|p| p.chunks(BLOCK).map(rans::cost).sum::<f32>()).sum::<f32>() * if k == Kind::Left { 0.985 } else { 1. }; if c < best.0 { best = (c, k, g) }
				}
			}
			(best.1, best.2)
		});
		for c in 0..4 { residual(&now[c], w, best.0, &mut p[c]) }
		finish(&mut p, best.1);
		out.push(best.0 as u8 | u8::from(best.1) << 2);
		write(&p, w, out);
	}
}
pub fn decode(d: &[u8], at: &mut usize, levels: &mut [(&mut [u8], usize)]) -> Option<()> {
	let mut t = Box::<[rans::Tab; 2]>::default();
	let most = levels.iter().map(|l| (rows_of(l.1) * l.1).min(l.0.len() / 4)).max()?;
	let mut planes = vec![0u8; 4 * most];
	let mut delta = vec![[0u8; 4]; most];
	for n in 0..levels.len() {
		let (before, now) = levels.split_at_mut(n);
		let (img, w) = &mut now[0];
		let (w, img) = (*w, img.as_chunks_mut::<4>().0);
		let tag = *d.get(*at)?;
		*at += 1;
		let big = if tag >= 254 { let (big, bw) = before.last()?; if *bw != 2 * w || big.len() != 16 * img.len() { return None } Some(px(big)) } else { None };
		for y in (0..img.len() / w).step_by(rows_of(w)) {
			let m = (img.len() - y * w).min(rows_of(w) * w);
			rans::run(d, at, &mut planes[..4 * m], m, &mut t)?;
			let (planes, delta, green) = (&planes[..4 * m], &mut delta[..m], if big.is_some() { tag == 254 } else { tag & 4 != 0 });
			#[cfg(target_arch = "x86_64")]
			if rans::avx2() {
				// SAFETY: the processor has AVX2.
				unsafe { super::wide::undo(planes, green, delta, img, w, y, big, tag & 3) };
				continue;
			}
			#[cfg(target_arch = "x86_64")]
			if rans::sse4() {
				// SAFETY: the processor has SSE4.1.
				unsafe { super::sse::undo(planes, green, delta, img, w, y, big, tag & 3) };
				continue;
			}
			for (k, o) in delta.iter_mut().enumerate() { *o = unmix([planes[k], planes[m + k], planes[2 * m + k], planes[3 * m + k]], [0; 4], green) }
			undo(delta, img, w, y, big, tag & 3);
		}
	}
	Some(())
}
fn plus(a: [u8; 4], b: [u8; 4]) -> [u8; 4] { std::array::from_fn(|i| a[i].wrapping_add(b[i])) }
/// Pixels x0.. of row y out of their differences `d` (of the whole row), one by one.
pub fn row(d: &[[u8; 4]], img: &mut [[u8; 4]], w: usize, y: usize, x0: usize, big: Option<&[[u8; 4]]>, kind: u8) {
	for x in x0..w {
		let i = y * w + x;
		let g = if let Some(big) = big { half(big, 2 * w, x, y) } else {
			let up = if y > 0 { img[i - w] } else if x > 0 { img[i - 1] } else { [0; 4] };
			let left = if x > 0 { img[i - 1] } else { up };
			let corner = if y > 0 && x > 0 { img[i - w - 1] } else { up };
			guess(KINDS[usize::from(kind)], left, up, corner)
		};
		img[i] = plus(d[x], g);
	}
}
fn undo(d: &[[u8; 4]], img: &mut [[u8; 4]], w: usize, y: usize, big: Option<&[[u8; 4]]>, kind: u8) {
	for (k, d) in d.chunks(w).enumerate() { row(d, img, w, y + k, 0, big, kind) }
}
