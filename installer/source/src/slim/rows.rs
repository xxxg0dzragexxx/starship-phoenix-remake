//! What wide.rs (AVX2) and sse.rs (SSE4.1) have in common after the byte coder: 128 bits at a time, the same text coded twice, so that no road mixes the
//! two kinds of instructions. Same results as `pyramid::row`. Each side brings its own `open` and `half`.
macro_rules! rows { ($f:literal) => {
/// `planes` = four planes of folded differences, `y` = the first row they belong to.
#[target_feature(enable = $f)]
#[allow(clippy::too_many_arguments)]
pub fn undo(planes: &[u8], green: bool, delta: &mut [[u8; 4]], img: &mut [[u8; 4]], w: usize, y: usize, big: Option<&[[u8; 4]]>, kind: u8) {
	open(planes, green, delta);
	let rows = delta.len() / w;
	let mut k = 0;
	while k < rows {
		let y = y + k;
		if big.is_none() && kind == 2 && y > 0 && w >= 8 && k + 4 <= rows {
			let (up, now) = img[(y - 1) * w..][..5 * w].split_at_mut(w);
			middle4(&delta[k * w..][..4 * w], now, up);
			k += 4;
			continue;
		}
		let d = &delta[k * w..][..w];
		k += 1;
		if let Some(big) = big { let x = half(d, &mut img[y * w..][..w], &big[4 * y * w..][..4 * w]); pyramid::row(d, img, w, y, x, Some(big), kind); continue }
		if y == 0 || w < 8 { pyramid::row(d, img, w, y, 0, None, kind); continue }
		let (up, now) = img[(y - 1) * w..][..2 * w].split_at_mut(w);
		match kind {
			0 => left(d, now, up[0]),
			1 => average(d, now, up),
			2 => middle(d, now, up),
			_ => above(d, now, up),
		}
	}
}

#[target_feature(enable = $f)]
fn above(d: &[[u8; 4]], now: &mut [[u8; 4]], up: &[[u8; 4]]) {
	for ((o, d), u) in now.as_flattened_mut().iter_mut().zip(d.as_flattened()).zip(up.as_flattened()) { *o = d.wrapping_add(*u) }
}

#[inline(always)] fn word(p: [u8; 4]) -> i32 { i32::from_le_bytes(p) }

/// The first pixel leans on the one above it.
#[target_feature(enable = $f)]
fn left(d: &[[u8; 4]], now: &mut [[u8; 4]], first: [u8; 4]) {
	let mut last = _mm_set1_epi32(word(first));
	let (a, b) = d.as_chunks::<4>();
	let (o, r) = now.as_chunks_mut::<4>();
	for (d, o) in a.iter().zip(o) {
		// SAFETY: four pixels are 16 bytes.
		let v = unsafe { _mm_loadu_si128(d.as_ptr().cast()) };
		let v = _mm_add_epi8(v, _mm_slli_si128::<4>(v));
		let v = _mm_add_epi8(_mm_add_epi8(v, _mm_slli_si128::<8>(v)), last);
		// SAFETY: as above.
		unsafe { _mm_storeu_si128(o.as_mut_ptr().cast(), v) };
		last = _mm_shuffle_epi32::<0xff>(v);
	}
	for (d, o) in b.iter().zip(r) { last = _mm_add_epi8(last, _mm_cvtsi32_si128(word(*d))); *o = _mm_cvtsi128_si32(last).to_le_bytes() }
}

#[target_feature(enable = $f)]
fn average(d: &[[u8; 4]], now: &mut [[u8; 4]], up: &[[u8; 4]]) {
	let mut a = _mm_cvtsi32_si128(word(up[0]));
	for ((d, o), u) in d.iter().zip(now).zip(up) {
		a = _mm_add_epi8(_mm_avg_epu8(a, _mm_cvtsi32_si128(word(*u))), _mm_cvtsi32_si128(word(*d)));
		*o = _mm_cvtsi128_si32(a).to_le_bytes();
	}
}

/// The middle one of left, above and left + above - corner, plus the difference.
#[target_feature(enable = $f)]
#[inline]
fn med(a: __m128i, b: __m128i, c: __m128i, d: __m128i) -> __m128i {
	let (lo, hi) = (_mm_min_epu8(a, b), _mm_max_epu8(a, b));
	let g = _mm_sub_epi8(_mm_add_epi8(a, b), c);
	let g = _mm_blendv_epi8(g, hi, _mm_cmpeq_epi8(_mm_min_epu8(c, lo), c));
	let g = _mm_blendv_epi8(g, lo, _mm_cmpeq_epi8(_mm_max_epu8(c, hi), c));
	_mm_add_epi8(g, d)
}
/// Four rows at once, each one pixel behind the one above it: what a pixel needs was made one step before.
#[target_feature(enable = $f)]
fn middle4(d: &[[u8; 4]], now: &mut [[u8; 4]], up: &[[u8; 4]]) {
	let w = up.len();
	assert!(w >= 8 && d.len() == 4 * w && now.len() == 4 * w);
	let one = |now: &mut [[u8; 4]], r: usize, x: usize| {
		let above = |now: &[[u8; 4]], x: usize| _mm_cvtsi32_si128(word(if r == 0 { up[x] } else { now[(r - 1) * w + x] }));
		let b = above(now, x);
		let (a, c) = if x > 0 { (_mm_cvtsi32_si128(word(now[r * w + x - 1])), above(now, x - 1)) } else { (b, b) };
		now[r * w + x] = _mm_cvtsi128_si32(med(a, b, c, _mm_cvtsi32_si128(word(d[r * w + x])))).to_le_bytes();
	};
	for r in 0..4 { for x in 0..4 - r { one(now, r, x) } }
	let mut a = _mm_setr_epi32(word(now[3]), word(now[w + 2]), word(now[2 * w + 1]), word(now[3 * w]));
	let mut c = _mm_setr_epi32(word(up[3]), word(now[2]), word(now[w + 1]), word(now[2 * w]));
	// SAFETY: row r is at x = s - r, 1 <= x < w: inside of `d`, `now` and `up`, whose lengths are looked at above.
	unsafe {
		let (d, o) = (d.as_ptr().cast::<i32>(), now.as_mut_ptr().cast::<i32>());
		for s in 4..w {
			let v = _mm_cvtsi32_si128(d.add(s).read_unaligned());
			let v = _mm_insert_epi32::<1>(v, d.add(w + s - 1).read_unaligned());
			let v = _mm_insert_epi32::<2>(v, d.add(2 * w + s - 2).read_unaligned());
			let v = _mm_insert_epi32::<3>(v, d.add(3 * w + s - 3).read_unaligned());
			let b = _mm_insert_epi32::<0>(_mm_slli_si128::<4>(a), word(up[s]));
			a = med(a, b, c, v);
			c = b;
			o.add(s).write_unaligned(_mm_extract_epi32::<0>(a));
			o.add(w + s - 1).write_unaligned(_mm_extract_epi32::<1>(a));
			o.add(2 * w + s - 2).write_unaligned(_mm_extract_epi32::<2>(a));
			o.add(3 * w + s - 3).write_unaligned(_mm_extract_epi32::<3>(a));
		}
	}
	for r in 1..4 { for x in w - r..w { one(now, r, x) } }
}
#[target_feature(enable = $f)]
fn middle(d: &[[u8; 4]], now: &mut [[u8; 4]], up: &[[u8; 4]]) {
	let mut a = _mm_cvtsi32_si128(word(up[0]));
	let mut c = a;
	for ((d, o), u) in d.iter().zip(now).zip(up) {
		let b = _mm_cvtsi32_si128(word(*u));
		a = med(a, b, c, _mm_cvtsi32_si128(word(*d)));
		*o = _mm_cvtsi128_si32(a).to_le_bytes();
		c = b;
	}
}

/// Planes back to rows of `s` bytes with the differences between the rows undone (`slim::together`), for a step that is a multiple of 4: 16 rows at
/// a time, 16 or 4 planes side by side. Gives how many whole rows it made.
#[target_feature(enable = $f)]
pub fn together(p: &[u8], s: usize, how: u8, d: &mut [u8]) -> usize {
	let (rows, more) = (d.len() / s, d.len() % s);
	let done = rows & !15;
	if !s.is_multiple_of(4) || p.len() != d.len() { return 0 }
	let plane = |c: usize| c * rows + c.min(more);
	let (one, seven, zero) = (_mm_set1_epi8(1), _mm_set1_epi8(0x7f), _mm_setzero_si128());
	let open = |v| if how == 1 { _mm_xor_si128(_mm_and_si128(_mm_srli_epi16::<1>(v), seven), _mm_sub_epi8(zero, _mm_and_si128(v, one))) } else { v };
	let next = |last, v| match how { 0 => v, 1 => _mm_add_epi8(last, v), _ => _mm_xor_si128(last, v) };
	let mut c = 0;
	while c < s {
		let wide = s - c >= 16;
		let mut last = zero;
		for y in (0..done).step_by(16) {
			// SAFETY: plane(c) + rows <= p.len() and y + 16 <= rows; 16 (or 4) bytes from column c on lie inside a row of `s`.
			unsafe {
				let get = |k: usize| _mm_loadu_si128(p.as_ptr().add(plane(c + k) + y).cast());
				if wide {
					let (mut v, mut u) = ([zero; 16], [zero; 16]);
					for k in 0..16 { v[k] = get(k) }
					// four times: plane i beside plane i + 8
					for _ in 0..2 {
						for i in 0..8 { u[2 * i] = _mm_unpacklo_epi8(v[i], v[i + 8]); u[2 * i + 1] = _mm_unpackhi_epi8(v[i], v[i + 8]) }
						for i in 0..8 { v[2 * i] = _mm_unpacklo_epi8(u[i], u[i + 8]); v[2 * i + 1] = _mm_unpackhi_epi8(u[i], u[i + 8]) }
					}
					for k in 0..16 {
						last = next(last, open(v[k]));
						_mm_storeu_si128(d.as_mut_ptr().add((y + k) * s + c).cast(), last);
					}
					continue;
				}
				let (a, b) = (_mm_unpacklo_epi8(get(0), get(1)), _mm_unpackhi_epi8(get(0), get(1)));
				let (e, f) = (_mm_unpacklo_epi8(get(2), get(3)), _mm_unpackhi_epi8(get(2), get(3)));
				let v = [_mm_unpacklo_epi16(a, e), _mm_unpackhi_epi16(a, e), _mm_unpacklo_epi16(b, f), _mm_unpackhi_epi16(b, f)];
				for k in 0..4 {
					// four rows: each on top of the ones before it
					let v = open(v[k]);
					let v = match how {
						0 => v,
						1 => { let v = _mm_add_epi8(v, _mm_slli_si128::<4>(v)); _mm_add_epi8(_mm_add_epi8(v, _mm_slli_si128::<8>(v)), last) }
						_ => { let v = _mm_xor_si128(v, _mm_slli_si128::<4>(v)); _mm_xor_si128(_mm_xor_si128(v, _mm_slli_si128::<8>(v)), last) }
					};
					last = _mm_shuffle_epi32::<0xff>(v);
					let o = d.as_mut_ptr().add((y + 4 * k) * s + c);
					if s == 4 { _mm_storeu_si128(o.cast(), v); continue }
					o.cast::<i32>().write_unaligned(_mm_extract_epi32::<0>(v));
					o.add(s).cast::<i32>().write_unaligned(_mm_extract_epi32::<1>(v));
					o.add(2 * s).cast::<i32>().write_unaligned(_mm_extract_epi32::<2>(v));
					o.add(3 * s).cast::<i32>().write_unaligned(_mm_extract_epi32::<3>(v));
				}
			}
		}
		c += if wide { 16 } else { 4 };
	}
	done
}
}}
pub(super) use rows;
