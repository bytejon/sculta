//! Dependency-free PNG encoder (8-bit gray, RGB or RGBA) and a matching decoder.
//!
//! The encoder picks the best of the five PNG row filters per row, finds repeats with a
//! hash-chain LZ77 pass and writes one dynamic-Huffman deflate block, so smooth procedural
//! textures and constant channels (a roughness map's R and B) come out small. Output is a
//! pure function of the pixels: the same image always gives the same bytes.
//!
//! The decoder reads 8-bit, non-interlaced PNGs with any filter, which covers everything the
//! encoder writes. It exists so tests and checks can read pixels back; it is not a general
//! image library.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Pixels read back from a PNG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    pub width: u32,
    pub height: u32,
    /// 1 (gray), 3 (RGB) or 4 (RGBA) bytes per pixel.
    pub channels: u8,
    /// Row-major, tightly packed.
    pub pixels: Vec<u8>,
}

/// Encode 8-bit `pixels` (`width * height * channels` bytes, row-major) as a PNG.
/// `channels` is 1 (gray), 3 (RGB) or 4 (RGBA).
pub fn encode_png(width: u32, height: u32, channels: u8, pixels: &[u8]) -> Result<Vec<u8>, String> {
    let color_type = match channels {
        1 => 0u8,
        3 => 2,
        4 => 6,
        other => return Err(format!("PNG channels must be 1, 3 or 4, got {other}")),
    };
    if width == 0 || height == 0 {
        return Err("PNG size must be at least 1x1".into());
    }
    let row_len = width as usize * channels as usize;
    let expected = row_len
        .checked_mul(height as usize)
        .ok_or("PNG dimensions overflow")?;
    if pixels.len() != expected {
        return Err(format!(
            "PNG {width}x{height}x{channels} needs {expected} bytes of pixels, got {}",
            pixels.len()
        ));
    }

    let filtered = filter_rows(pixels, row_len, channels as usize, height as usize);
    let mut zlib = vec![0x78, 0xDA];
    zlib.extend_from_slice(&deflate(&filtered));
    zlib.extend_from_slice(&adler32(&filtered).to_be_bytes());

    let mut out = SIGNATURE.to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, color_type, 0, 0, 0]);
    write_chunk(&mut out, b"IHDR", &ihdr);
    write_chunk(&mut out, b"IDAT", &zlib);
    write_chunk(&mut out, b"IEND", &[]);
    Ok(out)
}

/// Image size from a PNG's header, or `None` if the bytes are not a PNG.
pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || bytes[..8] != SIGNATURE || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    Some((w, h))
}

/// Decode an 8-bit, non-interlaced gray / RGB / RGBA PNG.
pub fn decode_png(bytes: &[u8]) -> Result<Decoded, String> {
    if bytes.len() < 8 || bytes[..8] != SIGNATURE {
        return Err("not a PNG (bad signature)".into());
    }
    let mut pos = 8;
    let mut header: Option<(u32, u32, u8)> = None;
    let mut idat = Vec::new();
    let mut seen_end = false;
    while pos + 12 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]) as usize;
        let kind: [u8; 4] = [bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]];
        let body = bytes
            .get(pos + 8..pos + 8 + len)
            .ok_or("PNG chunk runs past the end of the file")?;
        let stored_crc = bytes
            .get(pos + 8 + len..pos + 12 + len)
            .ok_or("PNG chunk is missing its CRC")?;
        let mut crc_input = kind.to_vec();
        crc_input.extend_from_slice(body);
        if stored_crc != crc32(&crc_input).to_be_bytes() {
            return Err(format!("PNG chunk {} has a bad CRC", String::from_utf8_lossy(&kind)));
        }
        match &kind {
            b"IHDR" => {
                if body.len() != 13 {
                    return Err("PNG IHDR must be 13 bytes".into());
                }
                let w = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
                let h = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
                if body[8] != 8 || body[12] != 0 || body[10] != 0 || body[11] != 0 {
                    return Err("only 8-bit, non-interlaced PNGs are supported".into());
                }
                let channels = match body[9] {
                    0 => 1,
                    2 => 3,
                    6 => 4,
                    other => return Err(format!("unsupported PNG color type {other}")),
                };
                header = Some((w, h, channels));
            }
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => {
                seen_end = true;
                break;
            }
            _ => {}
        }
        pos += 12 + len;
    }
    let (width, height, channels) = header.ok_or("PNG has no IHDR")?;
    if !seen_end {
        return Err("PNG has no IEND".into());
    }
    if idat.len() < 6 || idat[0] & 0x0F != 8 || (u32::from(idat[0]) * 256 + u32::from(idat[1])) % 31 != 0 {
        return Err("PNG image data is not a zlib stream".into());
    }
    let raw = inflate(&idat[2..idat.len() - 4])?;
    if idat[idat.len() - 4..] != adler32(&raw).to_be_bytes() {
        return Err("PNG image data fails its Adler-32 check".into());
    }
    let bpp = channels as usize;
    let row_len = width as usize * bpp;
    if raw.len() != (row_len + 1) * height as usize {
        return Err(format!(
            "PNG image data is {} bytes, expected {}",
            raw.len(),
            (row_len + 1) * height as usize
        ));
    }
    let mut pixels = vec![0u8; row_len * height as usize];
    for y in 0..height as usize {
        let filter = raw[y * (row_len + 1)];
        let src = &raw[y * (row_len + 1) + 1..(y + 1) * (row_len + 1)];
        let (done, rest) = pixels.split_at_mut(y * row_len);
        let prev = if y == 0 { None } else { Some(&done[(y - 1) * row_len..]) };
        let cur = &mut rest[..row_len];
        for i in 0..row_len {
            let a = if i >= bpp { cur[i - bpp] } else { 0 };
            let b = prev.map_or(0, |p| p[i]);
            let c = if i >= bpp { prev.map_or(0, |p| p[i - bpp]) } else { 0 };
            let predicted = match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                4 => paeth(a, b, c),
                other => return Err(format!("unknown PNG row filter {other}")),
            };
            cur[i] = src[i].wrapping_add(predicted);
        }
    }
    Ok(Decoded { width, height, channels, pixels })
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (ia, ib, ic) = (i32::from(a), i32::from(b), i32::from(c));
    let p = ia + ib - ic;
    let (pa, pb, pc) = ((p - ia).abs(), (p - ib).abs(), (p - ic).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Filter every row, keeping whichever of the five filters gives the smallest sum of
/// absolute (signed) residuals, the usual heuristic for compressible output.
fn filter_rows(pixels: &[u8], row_len: usize, bpp: usize, height: usize) -> Vec<u8> {
    let zero_row = vec![0u8; row_len];
    let mut out = Vec::with_capacity((row_len + 1) * height);
    let mut candidate = vec![0u8; row_len];
    let mut best = vec![0u8; row_len];
    for y in 0..height {
        let cur = &pixels[y * row_len..(y + 1) * row_len];
        let prev = if y == 0 { &zero_row[..] } else { &pixels[(y - 1) * row_len..y * row_len] };
        let mut best_filter = 0u8;
        let mut best_score = u64::MAX;
        for filter in 0..5u8 {
            for i in 0..row_len {
                let a = if i >= bpp { cur[i - bpp] } else { 0 };
                let b = prev[i];
                let c = if i >= bpp { prev[i - bpp] } else { 0 };
                let predicted = match filter {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                    _ => paeth(a, b, c),
                };
                candidate[i] = cur[i].wrapping_sub(predicted);
            }
            let score: u64 = candidate.iter().map(|&v| u64::from((v as i8).unsigned_abs())).sum();
            if score < best_score {
                best_score = score;
                best_filter = filter;
                best.copy_from_slice(&candidate);
            }
        }
        out.push(best_filter);
        out.extend_from_slice(&best);
    }
    out
}

fn write_chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    const fn table() -> [u32; 256] {
        let mut t = [0u32; 256];
        let mut n = 0;
        while n < 256 {
            let mut c = n as u32;
            let mut k = 0;
            while k < 8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
                k += 1;
            }
            t[n] = c;
            n += 1;
        }
        t
    }
    const TABLE: [u32; 256] = table();
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c = TABLE[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8);
    }
    c ^ 0xFFFF_FFFF
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &byte in chunk {
            a += u32::from(byte);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

// ---- deflate (RFC 1951) ----

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145,
    8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13,
];
const CL_ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
const WINDOW: usize = 32768;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
const CHAIN_DEPTH: usize = 32;
const HASH_BITS: u32 = 15;

#[derive(Clone, Copy)]
enum Token {
    Lit(u8),
    Match { len: u16, dist: u16 },
}

fn lz77(data: &[u8]) -> Vec<Token> {
    let n = data.len();
    let mut head = vec![u32::MAX; 1 << HASH_BITS];
    let mut prev = vec![u32::MAX; n];
    let hash = |i: usize| -> usize {
        let v = (u32::from(data[i]) << 16) | (u32::from(data[i + 1]) << 8) | u32::from(data[i + 2]);
        (v.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    };
    let mut tokens = Vec::with_capacity(n / 2 + 16);
    let mut i = 0;
    while i < n {
        let mut best_len = 0;
        let mut best_dist = 0;
        if i + MIN_MATCH <= n {
            let max_len = MAX_MATCH.min(n - i);
            let mut cand = head[hash(i)];
            let mut steps = 0;
            while cand != u32::MAX && steps < CHAIN_DEPTH {
                let c = cand as usize;
                let dist = i - c;
                if dist > WINDOW {
                    break;
                }
                let mut len = 0;
                while len < max_len && data[c + len] == data[i + len] {
                    len += 1;
                }
                if len > best_len {
                    best_len = len;
                    best_dist = dist;
                    if len == max_len {
                        break;
                    }
                }
                cand = prev[c];
                steps += 1;
            }
        }
        let advance = if best_len >= MIN_MATCH {
            tokens.push(Token::Match { len: best_len as u16, dist: best_dist as u16 });
            best_len
        } else {
            tokens.push(Token::Lit(data[i]));
            1
        };
        for (j, link) in prev.iter_mut().enumerate().skip(i).take(advance) {
            if j + MIN_MATCH <= n {
                let h = hash(j);
                *link = head[h];
                head[h] = j as u32;
            }
        }
        i += advance;
    }
    tokens
}

/// Code length for each symbol of a Huffman code over `freqs`, none longer than `max_bits`.
/// Always a complete prefix code: fewer than two used symbols get dummy partners.
fn code_lengths(freqs: &[u32], max_bits: u8) -> Vec<u8> {
    let mut weights: Vec<u64> = freqs.iter().map(|&f| u64::from(f)).collect();
    let mut used = weights.iter().filter(|&&w| w > 0).count();
    let mut filler = 0;
    while used < 2 && filler < weights.len() {
        if weights[filler] == 0 {
            weights[filler] = 1;
            used += 1;
        }
        filler += 1;
    }
    loop {
        let lengths = huffman_depths(&weights);
        if lengths.iter().all(|&l| l <= max_bits) {
            return lengths;
        }
        for w in weights.iter_mut().filter(|w| **w > 0) {
            *w = (*w).div_ceil(2);
        }
    }
}

fn huffman_depths(weights: &[u64]) -> Vec<u8> {
    let mut nodes: Vec<(usize, usize)> = Vec::new();
    let mut heap = BinaryHeap::new();
    let leaves: Vec<usize> = (0..weights.len()).filter(|&s| weights[s] > 0).collect();
    for (id, &s) in leaves.iter().enumerate() {
        nodes.push((usize::MAX, usize::MAX));
        heap.push(Reverse((weights[s], id)));
    }
    while heap.len() > 1 {
        let (Some(Reverse((wa, a))), Some(Reverse((wb, b)))) = (heap.pop(), heap.pop()) else {
            break;
        };
        let id = nodes.len();
        nodes.push((a, b));
        heap.push(Reverse((wa + wb, id)));
    }
    let mut depth = vec![0u8; nodes.len()];
    for id in (leaves.len()..nodes.len()).rev() {
        let (a, b) = nodes[id];
        depth[a] = depth[id].saturating_add(1);
        depth[b] = depth[id].saturating_add(1);
    }
    let mut out = vec![0u8; weights.len()];
    for (id, &s) in leaves.iter().enumerate() {
        out[s] = depth[id];
    }
    out
}

/// Canonical Huffman codes (MSB-first values) for `lengths`.
fn canonical_codes(lengths: &[u8]) -> Vec<u16> {
    let mut count = [0u16; 16];
    for &l in lengths {
        count[l as usize] += 1;
    }
    count[0] = 0;
    let mut next = [0u16; 16];
    let mut code = 0u16;
    for bits in 1..16 {
        code = (code + count[bits - 1]) << 1;
        next[bits] = code;
    }
    lengths
        .iter()
        .map(|&l| {
            if l == 0 {
                0
            } else {
                let c = next[l as usize];
                next[l as usize] += 1;
                c
            }
        })
        .collect()
}

struct BitWriter {
    out: Vec<u8>,
    acc: u64,
    bits: u32,
}

impl BitWriter {
    fn new() -> Self {
        Self { out: Vec::new(), acc: 0, bits: 0 }
    }
    /// Write the low `n` bits of `value`, least significant first.
    fn put(&mut self, value: u32, n: u32) {
        self.acc |= u64::from(value) << self.bits;
        self.bits += n;
        while self.bits >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.bits -= 8;
        }
    }
    /// Write a Huffman code, most significant bit first.
    fn put_code(&mut self, code: u16, len: u8) {
        let mut reversed = 0u32;
        for i in 0..len {
            reversed |= u32::from((code >> i) & 1) << (len - 1 - i);
        }
        self.put(reversed, u32::from(len));
    }
    fn finish(mut self) -> Vec<u8> {
        if self.bits > 0 {
            self.out.push(self.acc as u8);
        }
        self.out
    }
}

fn length_symbol(len: usize) -> usize {
    (0..29).rev().find(|&i| usize::from(LEN_BASE[i]) <= len).unwrap_or(0)
}

fn dist_symbol(dist: usize) -> usize {
    (0..30).rev().find(|&i| usize::from(DIST_BASE[i]) <= dist).unwrap_or(0)
}

/// A single dynamic-Huffman deflate block holding all of `data`.
fn deflate(data: &[u8]) -> Vec<u8> {
    let tokens = lz77(data);
    let mut lit_freq = vec![0u32; 286];
    let mut dist_freq = vec![0u32; 30];
    for t in &tokens {
        match *t {
            Token::Lit(b) => lit_freq[usize::from(b)] += 1,
            Token::Match { len, dist } => {
                lit_freq[257 + length_symbol(usize::from(len))] += 1;
                dist_freq[dist_symbol(usize::from(dist))] += 1;
            }
        }
    }
    lit_freq[256] = 1;
    let lit_len = code_lengths(&lit_freq, 15);
    let dist_len = code_lengths(&dist_freq, 15);
    let lit_codes = canonical_codes(&lit_len);
    let dist_codes = canonical_codes(&dist_len);

    let hlit = (257..=286).rev().find(|&n| lit_len[n - 1] != 0).unwrap_or(257);
    let hdist = (1..=30).rev().find(|&n| dist_len[n - 1] != 0).unwrap_or(1);
    let mut lengths: Vec<u8> = lit_len[..hlit].to_vec();
    lengths.extend_from_slice(&dist_len[..hdist]);

    // Run-length encode the code lengths with symbols 16 (repeat), 17 and 18 (zero runs).
    let mut cl_syms: Vec<(usize, u32, u32)> = Vec::new();
    let mut i = 0;
    while i < lengths.len() {
        let v = lengths[i];
        let run = lengths[i..].iter().take_while(|&&x| x == v).count();
        if v == 0 && run >= 3 {
            let take = run.min(138);
            if take >= 11 {
                cl_syms.push((18, (take - 11) as u32, 7));
            } else {
                cl_syms.push((17, (take - 3) as u32, 3));
            }
            i += take;
        } else if v != 0 && run >= 4 {
            cl_syms.push((usize::from(v), 0, 0));
            let take = (run - 1).min(6);
            cl_syms.push((16, (take - 3) as u32, 2));
            i += 1 + take;
        } else {
            cl_syms.push((usize::from(v), 0, 0));
            i += 1;
        }
    }
    let mut cl_freq = vec![0u32; 19];
    for &(s, _, _) in &cl_syms {
        cl_freq[s] += 1;
    }
    let cl_len = code_lengths(&cl_freq, 7);
    let cl_codes = canonical_codes(&cl_len);
    let hclen = (4..=19).rev().find(|&n| cl_len[CL_ORDER[n - 1]] != 0).unwrap_or(4);

    let mut w = BitWriter::new();
    w.put(1, 1); // final block
    w.put(2, 2); // dynamic Huffman
    w.put((hlit - 257) as u32, 5);
    w.put((hdist - 1) as u32, 5);
    w.put((hclen - 4) as u32, 4);
    for &o in &CL_ORDER[..hclen] {
        w.put(u32::from(cl_len[o]), 3);
    }
    for &(s, extra, extra_bits) in &cl_syms {
        w.put_code(cl_codes[s], cl_len[s]);
        if extra_bits > 0 {
            w.put(extra, extra_bits);
        }
    }
    for t in &tokens {
        match *t {
            Token::Lit(b) => w.put_code(lit_codes[usize::from(b)], lit_len[usize::from(b)]),
            Token::Match { len, dist } => {
                let ls = length_symbol(usize::from(len));
                w.put_code(lit_codes[257 + ls], lit_len[257 + ls]);
                if LEN_EXTRA[ls] > 0 {
                    w.put(u32::from(len - LEN_BASE[ls]), u32::from(LEN_EXTRA[ls]));
                }
                let ds = dist_symbol(usize::from(dist));
                w.put_code(dist_codes[ds], dist_len[ds]);
                if DIST_EXTRA[ds] > 0 {
                    w.put(u32::from(dist - DIST_BASE[ds]), u32::from(DIST_EXTRA[ds]));
                }
            }
        }
    }
    w.put_code(lit_codes[256], lit_len[256]);
    w.finish()
}

// ---- inflate ----

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    acc: u32,
    bits: u32,
}

impl<'a> BitReader<'a> {
    fn bits(&mut self, n: u32) -> Result<u32, String> {
        while self.bits < n {
            let byte = *self.data.get(self.pos).ok_or("deflate stream ends early")?;
            self.pos += 1;
            self.acc |= u32::from(byte) << self.bits;
            self.bits += 8;
        }
        let v = self.acc & ((1u32 << n) - 1);
        self.acc >>= n;
        self.bits -= n;
        Ok(v)
    }
}

/// Canonical Huffman decoding table: symbol counts per length and symbols in code order.
struct Huffman {
    count: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Self, String> {
        let mut count = [0u16; 16];
        for &l in lengths {
            count[l as usize] += 1;
        }
        count[0] = 0;
        let mut left = 1i32;
        for &c in &count[1..] {
            left = (left << 1) - i32::from(c);
            if left < 0 {
                return Err("over-subscribed Huffman code".into());
            }
        }
        let mut offsets = [0u16; 16];
        for bits in 1..15 {
            offsets[bits + 1] = offsets[bits] + count[bits];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (s, &l) in lengths.iter().enumerate() {
            if l != 0 {
                symbols[usize::from(offsets[l as usize])] = s as u16;
                offsets[l as usize] += 1;
            }
        }
        Ok(Self { count, symbols })
    }

    fn decode(&self, r: &mut BitReader) -> Result<usize, String> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= r.bits(1)? as i32;
            let count = i32::from(self.count[len]);
            if code - count < first {
                return Ok(usize::from(self.symbols[(index + (code - first)) as usize]));
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err("invalid Huffman code".into())
    }
}

fn inflate(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut r = BitReader { data, pos: 0, acc: 0, bits: 0 };
    let mut out: Vec<u8> = Vec::new();
    loop {
        let last = r.bits(1)? == 1;
        match r.bits(2)? {
            0 => {
                r.acc = 0;
                r.bits = 0;
                let head = data.get(r.pos..r.pos + 4).ok_or("stored block header cut off")?;
                let len = usize::from(u16::from_le_bytes([head[0], head[1]]));
                let body = data.get(r.pos + 4..r.pos + 4 + len).ok_or("stored block cut off")?;
                out.extend_from_slice(body);
                r.pos += 4 + len;
            }
            kind @ (1 | 2) => {
                let (lit, dist) = if kind == 1 {
                    let mut l = [8u8; 288];
                    l[144..256].fill(9);
                    l[256..280].fill(7);
                    (Huffman::new(&l)?, Huffman::new(&[5u8; 30])?)
                } else {
                    let hlit = r.bits(5)? as usize + 257;
                    let hdist = r.bits(5)? as usize + 1;
                    let hclen = r.bits(4)? as usize + 4;
                    let mut cl = [0u8; 19];
                    for &o in &CL_ORDER[..hclen] {
                        cl[o] = r.bits(3)? as u8;
                    }
                    let cl_code = Huffman::new(&cl)?;
                    let mut lengths: Vec<u8> = Vec::with_capacity(hlit + hdist);
                    while lengths.len() < hlit + hdist {
                        match cl_code.decode(&mut r)? {
                            s @ 0..=15 => lengths.push(s as u8),
                            16 => {
                                let prev = *lengths.last().ok_or("repeat with no previous length")?;
                                let n = 3 + r.bits(2)? as usize;
                                lengths.extend(std::iter::repeat_n(prev, n));
                            }
                            17 => {
                                let n = 3 + r.bits(3)? as usize;
                                lengths.extend(std::iter::repeat_n(0, n));
                            }
                            _ => {
                                let n = 11 + r.bits(7)? as usize;
                                lengths.extend(std::iter::repeat_n(0, n));
                            }
                        }
                    }
                    if lengths.len() != hlit + hdist {
                        return Err("code lengths overrun the block header".into());
                    }
                    (Huffman::new(&lengths[..hlit])?, Huffman::new(&lengths[hlit..])?)
                };
                loop {
                    let sym = lit.decode(&mut r)?;
                    if sym < 256 {
                        out.push(sym as u8);
                    } else if sym == 256 {
                        break;
                    } else {
                        let ls = sym - 257;
                        if ls >= 29 {
                            return Err("invalid length symbol".into());
                        }
                        let len = usize::from(LEN_BASE[ls]) + r.bits(u32::from(LEN_EXTRA[ls]))? as usize;
                        let ds = dist.decode(&mut r)?;
                        if ds >= 30 {
                            return Err("invalid distance symbol".into());
                        }
                        let d = usize::from(DIST_BASE[ds]) + r.bits(u32::from(DIST_EXTRA[ds]))? as usize;
                        if d > out.len() {
                            return Err("match reaches before the start of the data".into());
                        }
                        for _ in 0..len {
                            out.push(out[out.len() - d]);
                        }
                    }
                }
            }
            _ => return Err("invalid deflate block type".into()),
        }
        if last {
            return Ok(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(w: u32, h: u32, channels: u8) -> Vec<u8> {
        let mut px = Vec::new();
        for y in 0..h {
            for x in 0..w {
                for c in 0..channels {
                    px.push(((x * 3 + y * 5 + u32::from(c) * 41) % 251) as u8);
                }
            }
        }
        px
    }

    #[test]
    fn round_trips_every_channel_count() {
        for channels in [1u8, 3, 4] {
            let px = gradient(37, 23, channels);
            let png = encode_png(37, 23, channels, &px).expect("encode");
            let back = decode_png(&png).expect("decode");
            assert_eq!((back.width, back.height, back.channels), (37, 23, channels));
            assert_eq!(back.pixels, px, "{channels} channels");
        }
    }

    #[test]
    fn round_trips_noise_and_constants() {
        let mut state = 0x1234_5678u32;
        let noise: Vec<u8> = (0..64 * 64 * 3)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 24) as u8
            })
            .collect();
        let png = encode_png(64, 64, 3, &noise).expect("encode noise");
        assert_eq!(decode_png(&png).expect("decode noise").pixels, noise);

        let flat = vec![200u8; 300 * 300];
        let png = encode_png(300, 300, 1, &flat).expect("encode flat");
        assert!(png.len() < 1000, "a flat 90 KB image is under a kilobyte, got {}", png.len());
        assert_eq!(decode_png(&png).expect("decode flat").pixels, flat);
    }

    #[test]
    fn one_pixel_and_single_symbol_images_are_valid() {
        for px in [vec![7u8], vec![0u8]] {
            let png = encode_png(1, 1, 1, &px).expect("encode");
            assert_eq!(decode_png(&png).expect("decode").pixels, px);
        }
    }

    #[test]
    fn output_is_deterministic_and_well_formed() {
        let px = gradient(50, 40, 3);
        let a = encode_png(50, 40, 3, &px).expect("encode");
        let b = encode_png(50, 40, 3, &px).expect("encode");
        assert_eq!(a, b);
        assert_eq!(&a[..8], &SIGNATURE);
        assert_eq!(png_size(&a), Some((50, 40)));
        assert_eq!(&a[a.len() - 12..a.len() - 8], &[0, 0, 0, 0], "IEND has no body");
        assert_eq!(&a[a.len() - 8..a.len() - 4], b"IEND");
    }

    #[test]
    fn rejects_bad_input() {
        assert!(encode_png(2, 2, 2, &[0; 8]).is_err());
        assert!(encode_png(0, 2, 1, &[]).is_err());
        assert!(encode_png(2, 2, 3, &[0; 5]).is_err());
        assert!(decode_png(b"not a png at all").is_err());
        let mut png = encode_png(4, 4, 1, &[9; 16]).expect("encode");
        let mid = png.len() / 2;
        png[mid] ^= 0xFF;
        assert!(decode_png(&png).is_err(), "a flipped byte breaks a CRC");
    }

    #[test]
    fn smooth_images_compress() {
        let px = gradient(128, 128, 3);
        let png = encode_png(128, 128, 3, &px).expect("encode");
        assert!(png.len() < px.len() / 2, "{} bytes for {} raw", png.len(), px.len());
    }
}
