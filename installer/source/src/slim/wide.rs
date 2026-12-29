//! The AVX2 form of what pyramid.rs does after the byte coder: planes to differences, differences to pixels (rows.rs). Same results as `pyramid::row`.
use super::pyramid;
use std::arch::x86_64::*;
super::rows::rows!("avx2");

/// Unfolds the planes, gives green back to red and blue, and puts the four together.
#[target_feature(enable = "avx2")]
fn open(p: &[u8], green: bool, out: &mut [[u8; 4]]) {
	let m = out.len();
	let (r, p) = p.split_at(m);
	let (g, p) = p.split_at(m);
	let (b, a) = p.split_at(m);
	let (one, seven, zero) = (_mm256_set1_epi8(1), _mm256_set1_epi8(0x7f), _mm256_setzero_si256());
	let on = if green { _mm256_set1_epi8(-1) } else { zero };
	let mut k = 0;
	while k + 32 <= m {
		// SAFETY: 32 bytes of each plane and 32 pixels from k on lie inside.
		unsafe {
			let get = |p: &[u8]| {
				let v = _mm256_loadu_si256(p.as_ptr().add(k).cast());
				_mm256_xor_si256(_mm256_and_si256(_mm256_srli_epi16::<1>(v), seven), _mm256_sub_epi8(zero, _mm256_and_si256(v, one)))
			};
			let (r, g, b, a) = (get(r), get(g), get(b), get(a));
			let e = _mm256_and_si256(g, on);
			let (r, b) = (_mm256_add_epi8(r, e), _mm256_add_epi8(b, e));
			let (l, h, n, i) = (_mm256_unpacklo_epi8(r, g), _mm256_unpackhi_epi8(r, g), _mm256_unpacklo_epi8(b, a), _mm256_unpackhi_epi8(b, a));
			let v = [_mm256_unpacklo_epi16(l, n), _mm256_unpackhi_epi16(l, n), _mm256_unpacklo_epi16(h, i), _mm256_unpackhi_epi16(h, i)];
			let o: *mut __m256i = out.as_mut_ptr().add(k).cast();
			_mm256_storeu_si256(o, _mm256_permute2x128_si256::<0x20>(v[0], v[1]));
			_mm256_storeu_si256(o.add(1), _mm256_permute2x128_si256::<0x20>(v[2], v[3]));
			_mm256_storeu_si256(o.add(2), _mm256_permute2x128_si256::<0x31>(v[0], v[1]));
			_mm256_storeu_si256(o.add(3), _mm256_permute2x128_si256::<0x31>(v[2], v[3]));
		}
		k += 32;
	}
	for k in k..m { out[k] = pyramid::unmix([r[k], g[k], b[k], a[k]], [0; 4], green) }
}

/// One row plus the average of its four pixels each in the two rows `big` of the larger step. Gives how many pixels it made.
#[target_feature(enable = "avx2")]
fn half(d: &[[u8; 4]], now: &mut [[u8; 4]], big: &[[u8; 4]]) -> usize {
	let w = now.len();
	let pairs = _mm256_broadcastsi128_si256(_mm_setr_epi8(0, 4, 1, 5, 2, 6, 3, 7, 8, 12, 9, 13, 10, 14, 11, 15));
	let (ones, two) = (_mm256_set1_epi8(1), _mm256_set1_epi16(2));
	let mut x = 0;
	while x + 8 <= w {
		// SAFETY: 8 pixels of the row and 16 of each of the two rows of 2 * w from 2 * x on lie inside.
		unsafe {
			let four = |x: usize| {
				let p: *const __m256i = big.as_ptr().add(x).cast();
				let q: *const __m256i = big.as_ptr().add(2 * w + x).cast();
				let sum = |p| _mm256_maddubs_epi16(_mm256_shuffle_epi8(_mm256_loadu_si256(p), pairs), ones);
				_mm256_srli_epi16::<2>(_mm256_add_epi16(_mm256_add_epi16(sum(p), sum(q)), two))
			};
			let g = _mm256_permute4x64_epi64::<0xd8>(_mm256_packus_epi16(four(2 * x), four(2 * x + 8)));
			_mm256_storeu_si256(now.as_mut_ptr().add(x).cast(), _mm256_add_epi8(g, _mm256_loadu_si256(d.as_ptr().add(x).cast())));
		}
		x += 8;
	}
	x
}
