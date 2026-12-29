//! wide.rs for a processor without AVX2, and the byte coder's reader (rans.rs `slow`) four states at a time: SSE4.1.
use super::{pyramid, rans};
use std::arch::x86_64::*;
super::rows::rows!("sse4.1");

/// Unfolds the planes, gives green back to red and blue, and puts the four together.
#[target_feature(enable = "sse4.1")]
fn open(p: &[u8], green: bool, out: &mut [[u8; 4]]) {
	let m = out.len();
	let (r, p) = p.split_at(m);
	let (g, p) = p.split_at(m);
	let (b, a) = p.split_at(m);
	let (one, seven, zero) = (_mm_set1_epi8(1), _mm_set1_epi8(0x7f), _mm_setzero_si128());
	let on = if green { _mm_set1_epi8(-1) } else { zero };
	let mut k = 0;
	while k + 16 <= m {
		// SAFETY: 16 bytes of each plane and 16 pixels from k on lie inside.
		unsafe {
			let get = |p: &[u8]| {
				let v = _mm_loadu_si128(p.as_ptr().add(k).cast());
				_mm_xor_si128(_mm_and_si128(_mm_srli_epi16::<1>(v), seven), _mm_sub_epi8(zero, _mm_and_si128(v, one)))
			};
			let (r, g, b, a) = (get(r), get(g), get(b), get(a));
			let e = _mm_and_si128(g, on);
			let (r, b) = (_mm_add_epi8(r, e), _mm_add_epi8(b, e));
			let (l, h, n, i) = (_mm_unpacklo_epi8(r, g), _mm_unpackhi_epi8(r, g), _mm_unpacklo_epi8(b, a), _mm_unpackhi_epi8(b, a));
			let o: *mut __m128i = out.as_mut_ptr().add(k).cast();
			_mm_storeu_si128(o, _mm_unpacklo_epi16(l, n));
			_mm_storeu_si128(o.add(1), _mm_unpackhi_epi16(l, n));
			_mm_storeu_si128(o.add(2), _mm_unpacklo_epi16(h, i));
			_mm_storeu_si128(o.add(3), _mm_unpackhi_epi16(h, i));
		}
		k += 16;
	}
	for k in k..m { out[k] = pyramid::unmix([r[k], g[k], b[k], a[k]], [0; 4], green) }
}

/// One row plus the average of its four pixels each in the two rows `big` of the larger step. Gives how many pixels it made.
#[target_feature(enable = "sse4.1")]
fn half(d: &[[u8; 4]], now: &mut [[u8; 4]], big: &[[u8; 4]]) -> usize {
	let w = now.len();
	let pairs = _mm_setr_epi8(0, 4, 1, 5, 2, 6, 3, 7, 8, 12, 9, 13, 10, 14, 11, 15);
	let (ones, two) = (_mm_set1_epi8(1), _mm_set1_epi16(2));
	let mut x = 0;
	while x + 4 <= w {
		// SAFETY: 4 pixels of the row and 8 of each of the two rows of 2 * w from 2 * x on lie inside.
		unsafe {
			let two_of = |x: usize| {
				let sum = |x: usize| _mm_maddubs_epi16(_mm_shuffle_epi8(_mm_loadu_si128(big.as_ptr().add(x).cast()), pairs), ones);
				_mm_srli_epi16::<2>(_mm_add_epi16(_mm_add_epi16(sum(x), sum(2 * w + x)), two))
			};
			let g = _mm_packus_epi16(two_of(2 * x), two_of(2 * x + 4));
			_mm_storeu_si128(now.as_mut_ptr().add(x).cast(), _mm_add_epi8(g, _mm_loadu_si128(d.as_ptr().add(x).cast())));
		}
		x += 4;
	}
	x
}

/// For a mask of states that take a word: which bytes each one takes, and how many bytes in all.
struct Lanes { take: [[u8; 16]; 16], bytes: [u8; 16] }
static LANES: Lanes = {
	let mut t = Lanes { take: [[0x80; 16]; 16], bytes: [0; 16] };
	let mut m = 0;
	while m < 16 {
		let mut i = 0;
		while i < 4 {
			if m >> i & 1 == 1 { t.take[m][4 * i] = t.bytes[m]; t.take[m][4 * i + 1] = t.bytes[m] + 1; t.bytes[m] += 2 }
			i += 1;
		}
		m += 1;
	}
	t
};
/// Four bytes out of four states. `$p` moves on over the words they take.
macro_rules! four { ($t:expr, $w:expr, $x:expr, $p:ident) => {{
	let at = _mm_and_si128($x, _mm_set1_epi32(rans::ONE as i32 - 1));
	let (i, j) = (_mm_cvtsi128_si64(at) as u64, _mm_extract_epi64::<1>(at) as u64);
	let get = |i: u64| *$t.as_ptr().add(i as usize) as i32;
	let e = _mm_cvtsi32_si128(get(i & 0xfff));
	let e = _mm_insert_epi32::<1>(e, get(i >> 32));
	let e = _mm_insert_epi32::<2>(e, get(j & 0xfff));
	let e = _mm_insert_epi32::<3>(e, get(j >> 32));
	let f = _mm_add_epi32(_mm_and_si128(_mm_srli_epi32::<8>(e), _mm_set1_epi32(0xfff)), _mm_set1_epi32(1));
	let v = _mm_add_epi32(_mm_mullo_epi32(f, _mm_srli_epi32::<{ rans::BITS as i32 }>($x)), _mm_srli_epi32::<20>(e));
	let need = _mm_cmpeq_epi32(_mm_srli_epi32::<16>(v), _mm_setzero_si128());
	let m = _mm_movemask_ps(_mm_castsi128_ps(need)) as usize;
	let words = _mm_shuffle_epi8(_mm_loadl_epi64($w.as_ptr().add($p).cast()), _mm_loadu_si128(LANES.take[m].as_ptr().cast()));
	$x = _mm_blendv_epi8(v, _mm_or_si128(_mm_slli_epi32::<16>(v), words), need);
	$p += usize::from(LANES.bytes[m]);
	_mm_and_si128(e, _mm_set1_epi32(0xff))
}} }
/// Whole turns of 16 as long as the words of a turn are certainly there. Gives (bytes made, bytes of `w` read).
#[target_feature(enable = "sse4.1")]
pub fn sixteen(t: &[u32; rans::ONE as usize], x: &mut [u32; rans::N], w: &[u8], out: &mut [u8]) -> (usize, usize) {
	let (mut pos, mut n) = (0usize, 0usize);
	// SAFETY: x holds 16 words. Table places are below 4096. Four states load 8 bytes of `w` at pos and move on by at most 8, so 32 bytes from pos on
	// are looked at per turn: checked by the loop, as is the room for 16 bytes in `out`.
	unsafe {
		let mut s: [__m128i; 4] = std::array::from_fn(|i| _mm_loadu_si128(x.as_ptr().add(4 * i).cast()));
		while n + 16 <= out.len() && pos + 32 <= w.len() {
			let (a, b) = (four!(t, w, s[0], pos), four!(t, w, s[1], pos));
			let (c, d) = (four!(t, w, s[2], pos), four!(t, w, s[3], pos));
			_mm_storeu_si128(out.as_mut_ptr().add(n).cast(), _mm_packus_epi16(_mm_packus_epi32(a, b), _mm_packus_epi32(c, d)));
			n += 16;
		}
		for (i, s) in s.into_iter().enumerate() { _mm_storeu_si128(x.as_mut_ptr().add(4 * i).cast(), s) }
	}
	(n, pos)
}
