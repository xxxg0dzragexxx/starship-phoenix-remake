//! Byte entropy coder: blocks of one plane, each with its own table (static rANS, 12 bits, 16 states in turn, 16 bit steps).
//! A block: 0 + byte = all the same; 1 + the bytes themselves; 2 + table + u32 length + states and words. Symbols are folded differences (small = likely).
pub const BITS: u32 = 12;
pub const ONE: u32 = 1 << BITS;
const LOW: u32 = 1 << 16;
/// States in turn: two registers of eight for the AVX2 reader.
pub const N: usize = 16;
const HEAD: usize = 4 * N;

fn table(count: &[u32; 256], n: usize) -> [u16; 256] {
	let mut f = [0u16; 256];
	let mut sum = 0i32;
	for i in 0..256 {
		if count[i] > 0 {
			f[i] = ((u64::from(count[i]) * u64::from(ONE) + n as u64 / 2) / n as u64).max(1) as u16;
			sum += i32::from(f[i]);
		}
	}
	// the most frequent ones give or take what is missing to the whole
	while sum != ONE as i32 {
		let i = (0..256).max_by_key(|&i| f[i]).unwrap_or(0);
		let step = if sum < ONE as i32 { ONE as i32 - sum } else { -(sum - ONE as i32).min(i32::from(f[i]) / 4).max(1) };
		f[i] = (i32::from(f[i]) + step) as u16;
		sum += step;
	}
	f
}

/// How often each byte is there. Four counts in turn: with one, a run of equal bytes waits for itself.
fn tally(s: &[u8]) -> [u32; 256] {
	let mut c = [[0u32; 256]; 4];
	let (four, rest) = s.as_chunks::<4>();
	for b in four { for k in 0..4 { c[k][b[k] as usize] += 1 } }
	rest.iter().for_each(|&b| c[0][b as usize] += 1);
	std::array::from_fn(|i| c[0][i] + c[1][i] + c[2][i] + c[3][i])
}
/// Appends one block. `s` is not empty.
pub fn put(s: &[u8], out: &mut Vec<u8>) {
	let count = tally(s);
	if count[s[0] as usize] as usize == s.len() {
		out.extend([0, s[0]]);
		return;
	}
	let f = table(&count, s.len());
	let begin = out.len();
	out.push(2);
	let last = (0..256).rev().find(|&i| f[i] > 0).unwrap_or(0);
	out.push(last as u8);
	let mut i = 0;
	while i <= last {
		let v = f[i];
		if v == 0 {
			let run = (i..=last).take_while(|&k| f[k] == 0).count().min(255);
			out.extend([0, run as u8]);
			i += run;
			continue;
		}
		if v < 128 { out.push(v as u8) } else { out.extend([128 | (v >> 8) as u8, v as u8]) }
		i += 1;
	}
	// per byte: 2^44 / frequency rounded up (exact as a division, because a state is below 2^20 frequencies then), frequency, its first place
	let mut sym = [(0u64, 0u32, 0u32); 256];
	let mut start = 0;
	for (i, &f) in f.iter().enumerate() {
		if f > 0 { sym[i] = ((1u64 << 44).div_ceil(u64::from(f)), u32::from(f), start) }
		start += u32::from(f);
	}
	let mut x = [LOW; N];
	// from the back to the front; one word more than there can be, so that the write needs no question
	let mut words = vec![0u16; s.len() + 1];
	let mut at = s.len();
	let mut turn = |part: &[u8]| for (x, &b) in x.iter_mut().zip(part).rev() {
		let (r, f, start) = sym[b as usize];
		words[at] = *x as u16;
		let full = u64::from(*x) >= u64::from(f) << (32 - BITS);
		at -= usize::from(full);
		if full { *x >>= 16 }
		let q = ((u128::from(*x) * u128::from(r)) >> 44) as u32;
		*x = *x + start + q * (ONE - f);
	};
	s.chunks(N).rev().for_each(&mut turn);
	let words = &words[at + 1..];
	out.extend(((HEAD + words.len() * 2) as u32).to_le_bytes());
	x.iter().for_each(|x| out.extend(x.to_le_bytes()));
	words.iter().for_each(|w| out.extend(w.to_le_bytes()));
	if out.len() - begin > s.len() {
		out.truncate(begin);
		out.push(1);
		out.extend_from_slice(s);
	}
}

pub struct Tab([u32; ONE as usize]);
impl Default for Tab { fn default() -> Self { Tab([0; ONE as usize]) } }

/// The states and words of a block, its table is in `Tab`.
type Coded<'a> = ([u32; N], &'a [u8]);
/// Head and table of the block at `at`, which moves on behind it. None = damaged, Some(None) = simple one, `out` is there already.
fn begin<'a>(d: &'a [u8], at: &mut usize, out: &mut [u8], t: &mut Tab) -> Option<Option<Coded<'a>>> {
	let mut p = *at;
	let mut byte = || { let b = d.get(p).copied(); p += 1; b };
	match byte()? {
		0 => { out.fill(byte()?); *at = p; return Some(None) }
		1 => { out.copy_from_slice(d.get(p..p.checked_add(out.len())?)?); *at = p + out.len(); return Some(None) }
		2 => {}
		_ => return None,
	}
	let last = usize::from(byte()?);
	let (mut i, mut start) = (0, 0u32);
	while i <= last {
		let b = u32::from(byte()?);
		if b == 0 { i += usize::from(byte()?).max(1); continue }
		let f = if b < 128 { b } else { (b & 127) << 8 | u32::from(byte()?) };
		let slots = t.0.get_mut(start as usize..(start + f) as usize)?;
		// symbol, frequency, place in it
		for (k, s) in slots.iter_mut().enumerate() { *s = i as u32 | (f - 1) << 8 | (k as u32) << 20 }
		start += f;
		i += 1;
	}
	if start != ONE { return None }
	let len = u32::from_le_bytes(d.get(p..p + 4)?.try_into().ok()?) as usize;
	let d = d.get(p + 4..(p + 4).checked_add(len)?)?;
	*at = p + 4 + len;
	let (head, w) = d.split_at_checked(HEAD)?;
	Some(Some((std::array::from_fn(|i| u32::from_le_bytes(head[4 * i..4 * i + 4].try_into().unwrap_or_default())), w)))
}
/// The rest of a block of which `n` bytes are made and `pos` of its words used.
fn end(t: &Tab, (mut x, w): Coded, out: &mut [u8], (n, pos): (usize, usize)) -> Option<()> {
	let (w, out) = (w.get(pos..)?, &mut out[n..]);
	#[cfg(target_arch = "x86_64")]
	// SAFETY: only on a processor with AVX2 (and POPCNT, which every one of them has), or with SSE4.1.
	let (n, pos) = if avx2() { unsafe { sixteen(&t.0, &mut x, w, out) } } else if sse4() { unsafe { super::sse::sixteen(&t.0, &mut x, w, out) } } else { (0, 0) };
	#[cfg(not(target_arch = "x86_64"))]
	let (n, pos) = (0, 0);
	slow(&t.0, &mut x, &w[pos..], &mut out[n..])
}
/// Reads the block at `at` of `d` into `out`; None = damaged.
pub fn get(d: &[u8], at: &mut usize, out: &mut [u8], t: &mut Tab) -> Option<()> {
	match begin(d, at, out, t)? { Some(c) => end(t, c, out, (0, 0)), None => Some(()) }
}
/// Blocks of `size` bytes one after the other until `out` is full, two at a time: one alone leaves the processor waiting for its next state.
pub fn run(d: &[u8], at: &mut usize, out: &mut [u8], size: usize, t: &mut [Tab; 2]) -> Option<()> {
	let [t, u] = t;
	for two in out.chunks_mut(2 * size) {
		let (a, b) = two.split_at_mut(size.min(two.len()));
		if b.is_empty() { get(d, at, a, t)?; continue }
		let (x, y) = (begin(d, at, a, t)?, begin(d, at, b, u)?);
		#[cfg(target_arch = "x86_64")]
		if let (Some(mut x), Some(mut y), true) = (x, y, avx2()) {
			// SAFETY: the processor has AVX2.
			let (n, p, q) = unsafe { pair((&t.0, &mut x.0, x.1, a), (&u.0, &mut y.0, y.1, b)) };
			end(t, x, a, (n, p))?;
			end(u, y, b, (n, q))?;
			continue;
		}
		if let Some(x) = x { end(t, x, a, (0, 0))? }
		if let Some(y) = y { end(u, y, b, (0, 0))? }
	}
	Some(())
}

#[cfg(target_arch = "x86_64")]
pub fn avx2() -> bool { std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("popcnt") && OLD.load(std::sync::atomic::Ordering::Relaxed) == 0 }
/// Asked only where there is no AVX2.
#[cfg(target_arch = "x86_64")]
pub fn sse4() -> bool { std::arch::is_x86_feature_detected!("sse4.1") && OLD.load(std::sync::atomic::Ordering::Relaxed) < 2 }
/// For the comparison of the readers: 1 = as without AVX2, 2 = as without SSE4.1 either.
pub static OLD: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// What the AVX2 or SSE4.1 reader leaves, or everything on a processor without them. Starts with state 0.
fn slow(t: &[u32; ONE as usize], x: &mut [u32; N], w: &[u8], out: &mut [u8]) -> Option<()> {
	let mut pos = 0usize;
	for turn in out.chunks_mut(N) {
		for (b, x) in turn.iter_mut().zip(x.iter_mut()) {
			let e = t[(*x & (ONE - 1)) as usize];
			*x = ((e >> 8 & 0xfff) + 1).wrapping_mul(*x >> BITS).wrapping_add(e >> 20);
			if *x < LOW {
				let a = w.get(pos..pos + 2)?;
				*x = *x << 16 | u32::from(u16::from_le_bytes([a[0], a[1]]));
				pos += 2;
			}
			*b = e as u8;
		}
	}
	Some(())
}

/// For a mask of lanes that take a word: which word each lane takes.
#[cfg(target_arch = "x86_64")]
static LANES: [[u32; 8]; 256] = {
	let mut t = [[0u32; 8]; 256];
	let mut m = 0;
	while m < 256 {
		let (mut i, mut n) = (0, 0);
		while i < 8 { if m >> i & 1 == 1 { t[m][i] = n; n += 1 } i += 1 }
		m += 1;
	}
	t
};

/// Half a turn: eight bytes out of eight states. `$p` moves on over the words they take.
#[cfg(target_arch = "x86_64")]
macro_rules! half { ($t:expr, $w:expr, $x:ident, $p:ident) => {{
	let e = _mm256_i32gather_epi32::<4>($t.as_ptr().cast(), _mm256_and_si256($x, _mm256_set1_epi32(ONE as i32 - 1)));
	let f = _mm256_add_epi32(_mm256_and_si256(_mm256_srli_epi32::<8>(e), _mm256_set1_epi32(0xfff)), _mm256_set1_epi32(1));
	let v = _mm256_add_epi32(_mm256_mullo_epi32(f, _mm256_srli_epi32::<{ BITS as i32 }>($x)), _mm256_srli_epi32::<20>(e));
	let need = _mm256_cmpeq_epi32(_mm256_srli_epi32::<16>(v), _mm256_setzero_si256());
	let m = _mm256_movemask_ps(_mm256_castsi256_ps(need)) as usize;
	let words = _mm256_cvtepu16_epi32(_mm_loadu_si128($w.as_ptr().add($p).cast()));
	let words = _mm256_permutevar8x32_epi32(words, _mm256_loadu_si256(LANES[m].as_ptr().cast()));
	$x = _mm256_blendv_epi8(v, _mm256_or_si256(_mm256_slli_epi32::<16>(v), words), need);
	$p += 2 * _popcnt32(m as i32) as usize;
	_mm256_and_si256(e, _mm256_set1_epi32(0xff))
}} }
/// A whole turn: 16 bytes to `$o`.
#[cfg(target_arch = "x86_64")]
macro_rules! turn { ($t:expr, $w:expr, $a:ident, $b:ident, $p:ident, $o:expr) => {{
	let (e, f) = (half!($t, $w, $a, $p), half!($t, $w, $b, $p));
	let s = _mm256_permute4x64_epi64::<0xd8>(_mm256_packus_epi32(e, f));
	_mm_storeu_si128($o.cast(), _mm_packus_epi16(_mm256_castsi256_si128(s), _mm256_extracti128_si256::<1>(s)));
}} }

/// Whole turns of 16 as long as the words of a turn are certainly there. Gives (bytes made, bytes of `w` read).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,popcnt")]
fn sixteen(t: &[u32; ONE as usize], x: &mut [u32; N], w: &[u8], out: &mut [u8]) -> (usize, usize) {
	use std::arch::x86_64::*;
	let (mut pos, mut n) = (0usize, 0usize);
	// SAFETY: x holds 16 words. Table places are masked to 12 bits. A half turn loads 16 bytes of `w` at pos and moves on by at most 16, so 32 bytes from pos on
	// are looked at per turn: checked by the loop, as is the room for 16 bytes in `out`.
	unsafe {
		let mut a = _mm256_loadu_si256(x.as_ptr().cast());
		let mut b = _mm256_loadu_si256(x.as_ptr().add(8).cast());
		while n + 16 <= out.len() && pos + 32 <= w.len() {
			turn!(t, w, a, b, pos, out.as_mut_ptr().add(n));
			n += 16;
		}
		_mm256_storeu_si256(x.as_mut_ptr().cast(), a);
		_mm256_storeu_si256(x.as_mut_ptr().add(8).cast(), b);
	}
	(n, pos)
}

/// `sixteen` for two blocks in turn, as long as both have enough: the steps of one fill the waits of the other. Gives (bytes made of each, words read).
#[cfg(target_arch = "x86_64")]
type Half<'a> = (&'a [u32; ONE as usize], &'a mut [u32; N], &'a [u8], &'a mut [u8]);
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,popcnt")]
fn pair((t, x, v, o): Half, (u, y, w, q): Half) -> (usize, usize, usize) {
	use std::arch::x86_64::*;
	let (mut i, mut j, mut n) = (0usize, 0usize, 0usize);
	// SAFETY: as in `sixteen`, for each of the two.
	unsafe {
		let mut a = _mm256_loadu_si256(x.as_ptr().cast());
		let mut b = _mm256_loadu_si256(x.as_ptr().add(8).cast());
		let mut c = _mm256_loadu_si256(y.as_ptr().cast());
		let mut d = _mm256_loadu_si256(y.as_ptr().add(8).cast());
		while n + 16 <= o.len().min(q.len()) && i + 32 <= v.len() && j + 32 <= w.len() {
			turn!(t, v, a, b, i, o.as_mut_ptr().add(n));
			turn!(u, w, c, d, j, q.as_mut_ptr().add(n));
			n += 16;
		}
		_mm256_storeu_si256(x.as_mut_ptr().cast(), a);
		_mm256_storeu_si256(x.as_mut_ptr().add(8).cast(), b);
		_mm256_storeu_si256(y.as_mut_ptr().cast(), c);
		_mm256_storeu_si256(y.as_mut_ptr().add(8).cast(), d);
	}
	(n, i, j)
}

/// About how many bytes `put` would need for `s`.
pub fn cost(s: &[u8]) -> f32 {
	let count = tally(s);
	let n = s.len() as f32;
	let c: f32 = count.iter().filter(|&&c| c > 0).map(|&c| c as f32 * (n / c as f32).log2()).sum();
	c / 8. + count.iter().filter(|&&c| c > 0).count() as f32
}
