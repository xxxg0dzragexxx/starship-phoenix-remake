//! RAC-RS 3 port, GPL-3.0. Adapted for Phoenix: bounded pieces, scoped workers, in-memory codec only.
//! Files of the installed game in a smaller form, without loss: NAME.rz stands for NAME. The reader takes NAME when it is there (an older
//! installation, a file somebody put there), else NAME.rz. Pictures are kept as pyramids (pyramid.rs), everything else in pieces (planes, lz.rs).
//! Head: magic, u64 size, u32 CRC of the whole, u32 number of pieces; then per piece kind and shape, u32 packed size; then the pieces.
mod lz;

mod pyramid;
mod rans;
#[cfg(target_arch = "x86_64")]
mod rows;


#[cfg(target_arch = "x86_64")]
mod sse;


#[cfg(target_arch = "x86_64")]
mod wide;
use std::io::{Error, ErrorKind, Read, Result};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

const MAGIC: &[u8; 8] = b"RACSLIM1";
const HEAD: usize = 24;
const BROKEN: &str = "the packed file is damaged";
const PIECE: usize = 1 << 20;
pub const END: &str = "rz";
/// A larger file stays as it is: neither packed nor read packed.
pub const LARGEST: u64 = 768 << 20;

/// What one piece holds: the levels of a picture (start in the file, width in pixels, bytes) or one run of bytes.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece { Bytes { at: usize, len: usize }, Picture(Vec<(usize, usize, usize)>) }

fn bad(w: &str) -> Error { Error::new(ErrorKind::InvalidData, w.to_string()) }
fn u32_at(d: &[u8], at: usize) -> Option<usize> { Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize) }

/// The name of the smaller form.
pub fn small(p: &Path) -> PathBuf {
	let mut s = p.as_os_str().to_owned();
	s.push(".");
	s.push(END);
	s.into()
}

fn bytes(from: usize, to: usize, out: &mut Vec<Piece>) {
	let mut at = from;
	while at < to { let len = (to - at).min(PIECE); out.push(Piece::Bytes { at, len }); at += len }
}
/// `count` pictures of w x h with their steps, one picture after the other (`mixed`: step after step, each over all pictures). A large picture is cut into
/// slices of about a megabyte, each with its part of the smaller steps, so that several threads can work on one picture.
fn pictures(from: usize, (w, h, steps): (usize, usize, usize), count: usize, mixed: bool, out: &mut Vec<Piece>) -> usize {
	let (wide, high) = (|k: usize| (w >> k).max(1), |k: usize| (h >> k).max(1));
	let size = |k: usize| wide(k) * high(k) * 4;
	let start = |n: usize, k: usize| if mixed { from + count * (0..k).map(size).sum::<usize>() + n * size(k) } else { from + n * (0..steps).map(size).sum::<usize>() + (0..k).map(size).sum::<usize>() };
	let rows = (1usize << 18).div_ceil(w).next_power_of_two();
	// steps in which a slice still has whole rows; the smaller ones make a piece of their own
	let cut = if h > rows { (0..steps).take_while(|&k| rows >> k > 0).count() } else { steps };
	for n in 0..count {
		for y in (0..h).step_by(rows) {
			out.push(Piece::Picture((0..cut).map(|k| {
				let (a, b) = if h > rows { ((y >> k).min(high(k)), if y + rows >= h { high(k) } else { y + rows >> k }) } else { (0, high(k)) };
				(start(n, k) + a * wide(k) * 4, wide(k), (b - a) * wide(k) * 4)
			}).filter(|l| l.2 > 0).collect()));
		}
		if cut < steps { out.push(Piece::Picture((cut..steps).map(|k| (start(n, k), wide(k), size(k))).collect())) }
	}
	from + count * (0..steps).map(size).sum::<usize>()
}
/// The shape of a file of `len` bytes, from its name and its first bytes `d`. What is not known is a run of bytes.
pub fn shape(name: &str, d: &[u8], len: usize) -> Vec<Piece> {
	let mut out = Vec::new();
	let four = |at| u32_at(d, at).unwrap_or(0);
	if let Some(w) = [("bank0.bin", 128usize), ("bank1.bin", 512), ("bank2.bin", 1280)].iter().find(|b| b.0 == name).map(|b| b.1) {
		let one: usize = (0..8).map(|k| (w >> k).pow(2) * 4).sum();
		if len > 0 && len % one == 0 { pictures(0, (w, w, 8), len / one, false, &mut out); return out }
	}
	if name.ends_with(".dds") && d.get(..4) == Some(b"DDS ") {
		let (h, w, steps) = (four(12), four(16), four(28).max(1));
		let (start, plain) = if d.get(84..88) == Some(b"DX10") { (148, matches!(four(128), 28 | 29 | 87 | 91)) } else { (128, four(80) & 0x40 != 0 && four(88) == 32) };
		if plain && (1..=16384).contains(&w) && (1..=16384).contains(&h) && steps <= 15 {
			let sum: usize = (0..steps).map(|k| (w >> k).max(1) * (h >> k).max(1) * 4).sum();
			if start + sum == len { bytes(0, start, &mut out); pictures(start, (w, h, steps), 1, false, &mut out); return out }
		}
	}
	let (w, h, z, m) = (four(0), four(4), four(8), four(12));
	if name == "surfaces.bin" && (1..=8192).contains(&w) && (1..=8192).contains(&h) && (1..=4096).contains(&z) && (1..=14).contains(&m) {
		let sum: usize = (0..m).map(|k| (w >> k).max(1) * (h >> k).max(1) * 4).sum();
		if 16 + sum * z == len { bytes(0, 16, &mut out); pictures(16, (w, h, m), z, true, &mut out); return out }
	}
	bytes(0, len, &mut out);
	out
}

const TASTE: usize = 128 << 10;
const STEPS: [usize; 20] = [1, 2, 4, 6, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 48, 52, 56, 64, 96, 128];
/// Every `s`-th byte together, as they are.
fn gather(d: &[u8], s: usize) -> Vec<u8> {
	let mut o = Vec::with_capacity(d.len());
	for c in 0..s.min(d.len()) { o.extend(d[c..].iter().step_by(s)) }
	o
}
/// The rows of `gather`; how 1 = difference to the one before (folded), 2 = what differs from it, 0 = as it is.
fn apart(g: &[u8], s: usize, how: u8, o: &mut Vec<u8>) {
	o.clear();
	o.extend_from_slice(g);
	if how == 0 { return }
	let (rows, more, mut at) = (g.len() / s, g.len() % s, 0);
	for c in 0..s.min(g.len()) {
		let n = rows + usize::from(c < more);
		let (o, g) = (&mut o[at..at + n], &g[at..at + n]);
		let one = |v: u8, last: u8| if how == 1 { let v = v.wrapping_sub(last) as i8; ((v << 1) ^ (v >> 7)) as u8 } else { v ^ last };
		o[0] = one(g[0], 0);
		for ((o, v), last) in o[1..].iter_mut().zip(&g[1..]).zip(g) { *o = one(*v, *last) }
		at += n;
	}
}
fn together(p: &[u8], s: usize, how: u8, d: &mut [u8]) {
	#[cfg(target_arch = "x86_64")]
	// SAFETY: the processor has AVX2, or SSE4.1.
	let done = if rans::avx2() { unsafe { wide::together(p, s, how, d) } } else if rans::sse4() { unsafe { sse::together(p, s, how, d) } } else { 0 };
	#[cfg(not(target_arch = "x86_64"))]
	let done = 0;
	// `done` whole rows are there already
	let (rows, more) = (d.len() / s, d.len() % s);
	for c in 0..s.min(d.len()) {
		let mut last = if done > 0 { d[(done - 1) * s + c] } else { 0 };
		let from = c * rows + c.min(more) + done;
		for (b, &v) in d.get_mut(done * s + c..).unwrap_or_default().iter_mut().step_by(s).zip(&p[from..]) {
			last = match how { 0 => v, 1 => last.wrapping_add((v >> 1) ^ (v & 1).wrapping_neg()), _ => last ^ v };
			*b = last;
		}
	}
}
/// A run of bytes: 0 = as repeats, 1 step how = apart, plain, 2 step how = apart, as repeats, 3 = as it is.
fn encode_bytes(d: &[u8], out: &mut Vec<u8>) {
	let from = d.len() / 2 / 768 * 768;
	let mut p = Vec::new();
	let part = |n: usize, s: usize| gather(&d[from..][..(d.len() - from).min(n)], s);
	let mut price = |g: &[u8], s: usize, h: u8| { apart(g, s, h, &mut p); p.chunks(16384).map(rans::cost).sum::<f32>() };
	let mut steps = STEPS.map(|s| (price(&part(24576, s), s, 1), s));
	steps.sort_by(|a, b| a.0.total_cmp(&b.0));
	let (mut best, mut how) = (f32::MAX, (1, 0));
	for (_, s) in steps[..5].iter().copied().chain([(0., 1), (0., 4)]) {
		let g = part(98304, s);
		for h in 0..3 {
			let c = price(&g, s, h);
			if c < best { best = c; how = (s, h) }
		}
	}
	apart(&gather(d, how.0), how.0, how.1, &mut p);
	let make = |way: u8, d: &[u8], p: &[u8]| {
		let mut o = if way == 0 { vec![0] } else { vec![way, how.0 as u8, how.1] };
		match way { 1 => p.chunks(16384).for_each(|c| rans::put(c, &mut o)), 0 => lz::encode(d, &mut o), _ => lz::encode(p, &mut o) }
		o
	};
	// looking for repeats takes the most time by far: a part from the middle says which of the two ways is worth it for the whole
	let (n, at) = (d.len().min(TASTE), (d.len() - d.len().min(TASTE)) / 2);
	let best = if n < d.len() {
		let part = &d[at..at + n];
		let mut q = Vec::new();
		apart(&gather(part, how.0), how.0, how.1, &mut q);
		if make(0, part, &q).len() < make(2, part, &q).len() { 0 } else { 2 }
	} else { 3 };
	let t = [0, 1, 2].into_iter().filter(|&w| w == 1 || best == 3 || w == best).map(|w| make(w, d, &p)).min_by_key(Vec::len).unwrap_or_default();
	if t.len() > d.len() { out.push(3); out.extend_from_slice(d) } else { out.extend_from_slice(&t) }
}
/// Room for the steps in between, kept by each thread: fresh memory costs more than the work on it.
#[derive(Default)]
struct Room { packed: Vec<u8>, planes: Vec<u8>, lz: lz::Room, tab: Box<[rans::Tab; 2]> }
thread_local! { static ROOM: std::cell::RefCell<Room> = std::cell::RefCell::default(); }

fn decode_bytes(d: &[u8], out: &mut [u8]) -> Option<()> { ROOM.with_borrow_mut(|r| decode_run(d, out, &mut r.planes, &mut r.lz, &mut r.tab)) }
fn decode_run(d: &[u8], out: &mut [u8], planes: &mut Vec<u8>, room: &mut lz::Room, t: &mut [rans::Tab; 2]) -> Option<()> {
	match *d.first()? {
		0 => lz::decode(d, &mut 1, out, room, t),
		3 => { let d = &d[1..]; (d.len() == out.len()).then(|| out.copy_from_slice(d)) }
		k @ (1 | 2) => {
			let (s, how, mut at) = (usize::from(*d.get(1)?), *d.get(2)?, 3);
			if s == 0 || how > 2 { return None }
			if planes.len() < out.len() { planes.resize(out.len(), 0) }
			let p = &mut planes[..out.len()];
			if k == 1 { rans::run(d, &mut at, p, 16384, t)? } else { lz::decode(d, &mut at, p, room, t)? }
			together(p, s, how, out);
			Some(())
		}
		_ => None,
	}
}

fn team(jobs: usize, most: usize, work: impl Fn(usize) + Sync) {
	let next = AtomicUsize::new(0);
	let run = || loop { let i = next.fetch_add(1, Relaxed); if i >= jobs { break } work(i) };
	let n = most.min(jobs);
	if n < 2 { return run() }
	std::thread::scope(|s| { for _ in 1..n { let _ = std::thread::Builder::new().name("slim".into()).spawn_scoped(s, run); } run() });
}

fn head(size: usize, crc: u32, pieces: &[Piece], packed: &[usize]) -> Vec<u8> {
	let mut out = MAGIC.to_vec();
	out.extend((size as u64).to_le_bytes());
	out.extend(crc.to_le_bytes());
	out.extend((pieces.len() as u32).to_le_bytes());
	for (p, n) in pieces.iter().zip(packed) {
		match p {
			Piece::Bytes { at, len } => { out.push(0); out.extend((*at as u64).to_le_bytes()); out.extend((*len as u32).to_le_bytes()) }
			Piece::Picture(l) => { out.push(l.len() as u8); for &(at, w, n) in l { out.extend((at as u64).to_le_bytes()); out.extend((w as u32).to_le_bytes()); out.extend((n as u32).to_le_bytes()) } }
		}
		out.extend((*n as u32).to_le_bytes());
	}
	out
}
/// Packs one piece, `get` = the bytes of a place, and unpacks it again: None = not the same, or it could not be read.
fn piece(p: &Piece, get: &(dyn Fn(usize, usize) -> Option<Vec<u8>> + Sync)) -> Option<Vec<u8>> {
	let mut o = Vec::new();
	match p {
		Piece::Bytes { at, len } => {
			let d = get(*at, *len)?;
			encode_bytes(&d, &mut o);
			let mut back = vec![0; *len];
			decode_bytes(&o, &mut back)?;
			(back == d).then_some(o)
		}
		Piece::Picture(l) => {
			let d: Vec<Vec<u8>> = l.iter().map(|&(at, _, n)| get(at, n)).collect::<Option<_>>()?;
			let wide = || l.iter().map(|x| x.1);
			pyramid::encode(&d.iter().map(|d| &d[..]).zip(wide()).collect::<Vec<_>>(), &mut o, None);
			let mut back: Vec<Vec<u8>> = l.iter().map(|x| vec![0; x.2]).collect();
			pyramid::decode(&o, &mut 0, &mut back.iter_mut().map(|d| &mut d[..]).zip(wide()).collect::<Vec<_>>())?;
			(back == d).then_some(o)
		}
	}
}
/// The smaller form of a file, piece by piece, so that a file of a gigabyte needs little memory. `most` = threads. `get` that gives nothing ends it.
pub fn encode(name: &str, size: usize, most: usize, get: &(dyn Fn(usize, usize) -> Option<Vec<u8>> + Sync)) -> Option<Vec<u8>> {
	let pieces = shape(name, &get(0, size.min(176))?, size);
	let done: Vec<Mutex<Option<Vec<u8>>>> = pieces.iter().map(|_| Mutex::default()).collect();
	let crc = Mutex::new(Some(crc32fast::Hasher::new()));
	// the last job is the sum over the whole
	team(pieces.len() + 1, most, |i| {
		if i > 0 { *done[i - 1].lock().unwrap() = piece(&pieces[i - 1], get); return }
		let mut c = crc.lock().unwrap();
		for at in (0..size).step_by(4 << 20) {
			let Some(d) = get(at, (size - at).min(4 << 20)) else { *c = None; return };
			if let Some(c) = c.as_mut() { c.update(&d) }
		}
	});
	let done: Vec<Vec<u8>> = done.into_iter().map(|m| m.into_inner().unwrap()).collect::<Option<_>>()?;
	let mut out = head(size, crc.into_inner().unwrap()?.finalize(), &pieces, &done.iter().map(Vec::len).collect::<Vec<_>>());
	done.iter().for_each(|o| out.extend_from_slice(o));
	Some(out)
}

type Place = (Piece, usize, usize);
/// Size, CRC and the pieces with their places in the packed file.
fn list(f: &mut dyn Read) -> Result<(usize, u32, Vec<Place>)> {
	let mut long = |k: usize| { let mut b = [0; 8]; f.read_exact(&mut b[..k])?; Ok::<_, Error>(u64::from_le_bytes(b) as usize) };
	if long(8)? != u64::from_le_bytes(*MAGIC) as usize { return Err(bad(BROKEN)) }
	let (size, crc, n) = (long(8)?, long(4)? as u32, long(4)?);
	if n > 100000 || size as u64 > LARGEST { return Err(bad(BROKEN)) }
	let (mut v, mut at) = (Vec::new(), HEAD);
	for _ in 0..n {
		let k = long(1)?;
		at += 5 + if k == 0 { 12 } else { 16 * k };
		let piece = if k == 0 { Piece::Bytes { at: long(8)?, len: long(4)? } } else { Piece::Picture((0..k).map(|_| Ok((long(8)?, long(4)?, long(4)?))).collect::<Result<_>>()?) };
		let packed = long(4)?; if packed > 16<<20 { return Err(bad(BROKEN)) } v.push((piece, 0, packed));
	}
	for x in &mut v { x.1 = at; at += x.2 }
	Ok((size, crc, v))
}

/// Memory that is zero without being touched: its pages are made by the threads that fill it.
fn zeros(n: usize) -> Result<Vec<u8>> {
	if n == 0 { return Ok(Vec::new()) }
	let l = std::alloc::Layout::array::<u8>(n).map_err(|_| bad(BROKEN))?;
	// SAFETY: n > 0; the vector takes over n zero bytes of the global allocator with the layout it frees them with.
	unsafe {
		let p = std::alloc::alloc_zeroed(l);
		if p.is_null() { return Err(Error::from(ErrorKind::OutOfMemory)) }
		Ok(Vec::from_raw_parts(p, n, n))
	}
}
/// The CRC-32 of the whole, by several threads.
pub fn sum(d: &[u8]) -> u32 {
	const PART: usize = 4 << 20;
	if d.len() < 2 * PART { return crc32fast::hash(d) }
	let parts: Vec<Mutex<crc32fast::Hasher>> = d.chunks(PART).map(|_| Mutex::default()).collect();
	team(parts.len(), crate::threads(), |i| parts[i].lock().unwrap().update(&d[i * PART..d.len().min((i + 1) * PART)]));
	let mut all = crc32fast::Hasher::new();
	parts.into_iter().for_each(|p| all.combine(&p.into_inner().unwrap()));
	all.finalize()
}

/// The whole file and its CRC.
pub fn decode(d: &[u8]) -> Result<(Vec<u8>, u32)> { unpack(&mut &d[..], d.len()) }
/// The same while the packed form (`packed` bytes) is still being read: whoever is free takes the next piece, one after the other as they lie in the file.
fn unpack(f: &mut (dyn Read + Send), packed: usize) -> Result<(Vec<u8>, u32)> {
	let (size, crc, pieces) = list(f)?;
	// no size out of a damaged head is asked for: the pieces must fill it without a gap, and the packed ones the file
	let sum: usize = pieces.iter().map(|p| match &p.0 { Piece::Bytes { len, .. } => *len, Piece::Picture(l) => l.iter().map(|x| x.2).sum() }).sum();
	if sum != size || size as u64 > LARGEST || pieces.last().map_or(HEAD, |p| p.1 + p.2) != packed { return Err(bad(BROKEN)) }
	let mut out = zeros(size)?;
	// every piece gets its own places of the whole; they lie side by side without a gap
	let mut places: Vec<(usize, usize, usize, usize)> = pieces.iter().enumerate().flat_map(|(i, p)| match &p.0 {
		Piece::Bytes { at, len } => vec![(*at, *len, i, 0)],
		Piece::Picture(l) => l.iter().map(|&(at, w, n)| (at, n, i, w)).collect(),
	}).collect();
	places.sort_unstable();
	let mut mine: Vec<Vec<(usize, &mut [u8], usize)>> = pieces.iter().map(|_| Vec::new()).collect();
	let (mut rest, mut at) = (&mut out[..], 0);
	for (from, n, i, w) in places {
		if from != at || n > rest.len() || (w == 0) != matches!(pieces[i].0, Piece::Bytes { .. }) || w > 0 && n % (4 * w) != 0 { return Err(bad(BROKEN)) }
		let (a, b) = rest.split_at_mut(n);
		mine[i].push((from, a, w));
		rest = b;
		at += n;
	}
	if !rest.is_empty() { return Err(bad(BROKEN)) }
	let mine: Vec<Mutex<Vec<(usize, &mut [u8], usize)>>> = mine.into_iter().map(Mutex::new).collect();
	let wrong = AtomicBool::new(false);
	let next = Mutex::new((0, f, None::<Error>));
	team(pieces.len(), crate::threads(), |_| {
		let mut buf = ROOM.with_borrow_mut(|r| std::mem::take(&mut r.packed));
		let i = {
			let mut n = next.lock().unwrap();
			let i = n.0;
			n.0 += 1;
			if n.2.is_some() { return }
			let need = pieces[i].2;
			if buf.len() < need { buf.resize(need, 0) }
			if let Err(e) = n.1.read_exact(&mut buf[..need]) { n.2 = Some(e); return }
			i
		};
		let from = &buf[..pieces[i].2];
		let mut m = mine[i].lock().unwrap();
		let ok = match &pieces[i].0 {
			Piece::Bytes { .. } => decode_bytes(from, m[0].1),
			Piece::Picture(_) => pyramid::decode(from, &mut 0, &mut m.iter_mut().map(|x| (&mut *x.1, x.2)).collect::<Vec<_>>()),
		};
		if ok.is_none() { wrong.store(true, Relaxed) }
		ROOM.with_borrow_mut(|r| r.packed = buf);
	});
	drop(mine);
	if let Some(e) = next.into_inner().unwrap().2 { return Err(e) }
	if wrong.load(Relaxed) { return Err(bad(BROKEN)) }
	Ok((out, crc))
}


