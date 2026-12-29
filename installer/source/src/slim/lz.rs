//! Repeats in a run of bytes, for what is no picture: literals, lengths and distances, each as a stream of its own.
use super::rans;
const BLOCK: usize = 16384;
const MIN: usize = 4;
const TRIES: usize = 8;

fn stream(s: &[u8], out: &mut Vec<u8>) {
	out.extend((s.len() as u32).to_le_bytes());
	s.chunks(BLOCK).for_each(|c| rans::put(c, out));
}
fn unstream(d: &[u8], at: &mut usize, most: usize, v: &mut Vec<u8>, t: &mut [rans::Tab; 2]) -> Option<()> {
	let n = u32::from_le_bytes(d.get(*at..*at + 4)?.try_into().ok()?) as usize;
	*at += 4;
	if n > most { return None }
	v.resize(n, 0);
	rans::run(d, at, v, BLOCK, t)
}
fn number(mut n: usize, out: &mut Vec<u8>) {
	while n >= 255 { out.push(255); n -= 255 }
	out.push(n as u8);
}
fn unnumber(s: &[u8], at: &mut usize) -> Option<usize> {
	let mut n = 0;
	loop { let b = *s.get(*at)?; *at += 1; n += usize::from(b); if b != 255 { return Some(n) } }
}
/// How many bytes from `a` on are the same as from `b` on, a < b.
fn same(d: &[u8], a: usize, b: usize) -> usize {
	let (x, y) = (&d[b..], &d[a..][..d.len() - b]);
	for (i, (p, q)) in x.as_chunks::<8>().0.iter().zip(y.as_chunks::<8>().0).enumerate() {
		let v = u64::from_le_bytes(*p) ^ u64::from_le_bytes(*q);
		if v != 0 { return 8 * i + v.trailing_zeros() as usize / 8 }
	}
	let i = x.len() / 8 * 8;
	i + x[i..].iter().zip(&y[i..]).take_while(|(x, y)| x == y).count()
}

pub fn encode(d: &[u8], out: &mut Vec<u8>) {
	let hash = |i: usize| (u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]).wrapping_mul(0x9E37_79B1) >> 15) as usize;
	let (mut head, mut next) = (vec![u32::MAX; 1 << 17], vec![u32::MAX; d.len()]);
	let (mut lit, mut nums, mut far) = (Vec::new(), Vec::new(), [Vec::new(), Vec::new(), Vec::new()]);
	let (mut i, mut from, mut last, mut done) = (0, 0, 0usize, 0);
	let end = d.len().saturating_sub(MIN);
	let mut find = |i: usize, last: usize, done: &mut usize| {
		while *done < i { let h = hash(*done); next[*done] = head[h]; head[h] = *done as u32; *done += 1 }
		let mut best = (0, 0);
		if last > 0 && last <= i { best = (same(d, i - last, i), last) }
		let mut p = head[hash(i)];
		for _ in 0..TRIES {
			if p == u32::MAX { break }
			let q = p as usize;
			if i + best.0 < d.len() && d[q + best.0] == d[i + best.0] { let n = same(d, q, i); if n > best.0 + usize::from(best.1 == last) * 2 { best = (n, i - q) } }
			p = next[q];
		}
		best
	};
	while i < end {
		let mut m = find(i, last, &mut done);
		if m.0 < MIN + usize::from(m.1 > 1 << 14) { i += 1 + (i - from >> 6); continue }
		if m.0 < 64 && i + 1 < end { let n = find(i + 1, last, &mut done); if n.0 > m.0 + 1 { m = n; i += 1 } }
		number(i - from, &mut nums);
		number(m.0 - MIN, &mut nums);
		lit.extend_from_slice(&d[from..i]);
		if m.1 == last { far[2].push(255) } else { (0..3).for_each(|k| far[k].push((m.1 >> (8 * k)) as u8)) }
		last = m.1;
		i += m.0;
		from = i;
	}
	lit.extend_from_slice(&d[from..]);
	for s in [&lit, &nums, &far[0], &far[1], &far[2]] { stream(s, out) }
}

/// The streams of one run, kept from one to the next.
#[derive(Default)]
pub struct Room([Vec<u8>; 5]);

/// 16 bytes at a time: up to 15 more than `n` are written, so only where that many are left on both sides.
#[inline(always)]
fn ahead(from: &[u8], l: usize, out: &mut [u8], o: usize, n: usize) {
	let mut k = 0;
	while k < n { out[o + k..o + k + 16].copy_from_slice(&from[l + k..l + k + 16]); k += 16 }
}

/// A chunk is below 16 MB (distances have three bytes, 255 on top = the same distance again).
pub fn decode(d: &[u8], at: &mut usize, out: &mut [u8], room: &mut Room, t: &mut [rans::Tab; 2]) -> Option<()> {
	let n = out.len();
	for (v, most) in room.0.iter_mut().zip([n, 2 * n + 16, n, n, n]) { unstream(d, at, most, v, t)? }
	let [lit, nums, near, mid, tops] = &room.0;
	let (mut o, mut l, mut k, mut f, mut last) = (0usize, 0usize, 0usize, 0usize, 0usize);
	for &top in tops {
		let run = unnumber(nums, &mut k)?;
		let len = unnumber(nums, &mut k)? + MIN;
		if run > 0 {
			if run > n - o || run > lit.len() - l { return None }
			if o + run + 16 <= n && l + run + 16 <= lit.len() { ahead(lit, l, out, o, run) } else { out[o..o + run].copy_from_slice(&lit[l..l + run]) }
			o += run;
			l += run;
		}
		if top != 255 { last = usize::from(*near.get(f)?) | usize::from(*mid.get(f)?) << 8 | usize::from(top) << 16; f += 1 }
		if last == 0 || last > o || len > n - o { return None }
		if last >= 16 && o + len + 16 <= n {
			let mut i = 0;
			while i < len {
				let b: [u8; 16] = out[o + i - last..][..16].try_into().ok()?;
				out[o + i..][..16].copy_from_slice(&b);
				i += 16;
			}
		} else if last >= len { out.copy_within(o - last..o - last + len, o) } else { for i in o..o + len { out[i] = out[i - last] } }
		o += len;
	}
	let rest = lit.get(l..)?;
	(rest.len() == n - o).then(|| out[o..].copy_from_slice(rest))
}
