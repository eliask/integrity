//! Pure-Rust SHA-256 (FIPS 180-4). The library, the `text-inspect` command, the tests and the
//! debugger all include this one file; it is not part of the public API.

use std::fmt;

const SHA256_INIT: [u32; 8] = [
    0x6a09_e667,
    0xbb67_ae85,
    0x3c6e_f372,
    0xa54f_f53a,
    0x510e_527f,
    0x9b05_688c,
    0x1f83_d9ab,
    0x5be0_cd19,
];

const SHA256_K: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];

/// Streaming pure-Rust SHA-256 hasher (FIPS 180-4).
#[derive(Clone, Debug)]
pub struct Sha256 {
    state: [u32; 8],
    total_bytes: u64,
    buffer: [u8; 64],
    buffer_len: usize,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    /// Create a new SHA-256 hasher state.
    pub const fn new() -> Self {
        Self {
            state: SHA256_INIT,
            total_bytes: 0,
            buffer: [0u8; 64],
            buffer_len: 0,
        }
    }

    /// Feed bytes into the hasher.
    pub fn update(&mut self, mut data: &[u8]) {
        self.total_bytes = self
            .total_bytes
            .wrapping_add(u64::try_from(data.len()).unwrap_or(u64::MAX));

        if self.buffer_len > 0 {
            let need = 64 - self.buffer_len;
            if data.len() < need {
                if let Some(dst) = self
                    .buffer
                    .get_mut(self.buffer_len..self.buffer_len + data.len())
                {
                    dst.copy_from_slice(data);
                    self.buffer_len += data.len();
                }
                return;
            }
            if let (Some(head), Some(dst)) =
                (data.get(..need), self.buffer.get_mut(self.buffer_len..64))
            {
                dst.copy_from_slice(head);
            }
            let block = self.buffer;
            compress_block(&mut self.state, &block);
            self.buffer_len = 0;
            data = data.get(need..).unwrap_or(&[]);
        }

        let mut chunks = data.chunks_exact(64);
        for chunk in &mut chunks {
            if let Ok(block) = <[u8; 64]>::try_from(chunk) {
                compress_block(&mut self.state, &block);
            }
        }

        let rem = chunks.remainder();
        if !rem.is_empty()
            && let Some(dst) = self.buffer.get_mut(..rem.len())
        {
            dst.copy_from_slice(rem);
            self.buffer_len = rem.len();
        }
    }

    /// Finalize the hash and return the 32-byte digest.
    pub fn finalize(mut self) -> [u8; 32] {
        let total_bits = u128::from(self.total_bytes).wrapping_mul(8);
        let [_, _, _, _, _, _, _, _, b0, b1, b2, b3, b4, b5, b6, b7] = total_bits.to_be_bytes();
        let len_bytes = [b0, b1, b2, b3, b4, b5, b6, b7];

        if let Some(slot) = self.buffer.get_mut(self.buffer_len) {
            *slot = 0x80;
            self.buffer_len += 1;
        }

        if self.buffer_len > 56 {
            if let Some(rest) = self.buffer.get_mut(self.buffer_len..64) {
                rest.fill(0);
            }
            let block = self.buffer;
            compress_block(&mut self.state, &block);
            self.buffer_len = 0;
        }

        if let Some(pad) = self.buffer.get_mut(self.buffer_len..56) {
            pad.fill(0);
        }
        if let Some(len_dst) = self.buffer.get_mut(56..64) {
            len_dst.copy_from_slice(&len_bytes);
        }
        let block = self.buffer;
        compress_block(&mut self.state, &block);

        let mut out = [0u8; 32];
        for (word, chunk) in self.state.iter().zip(out.chunks_exact_mut(4)) {
            chunk.copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

impl fmt::Write for Sha256 {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.update(s.as_bytes());
        Ok(())
    }
}

#[allow(clippy::indexing_slicing)] // All indices are compile-time constants within `[u32; 16]`, `[u32; 64]`, and `[u8; 64]`.
fn compress_block(state: &mut [u32; 8], block: &[u8; 64]) {
    // Sixteen rounds per pass over a 16-word schedule, each naming the working variables one
    // place further round, so no variable moves: all 64 unrolled took 7.8 KB of the WebAssembly
    // engines.
    let mut w = [0u32; 16];
    let (chunks, _) = block.as_chunks::<4>();
    for (slot, chunk) in w.iter_mut().zip(chunks) {
        *slot = u32::from_be_bytes(*chunk);
    }

    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    let (constants, _) = SHA256_K.as_chunks::<16>();
    let [first, rest @ ..] = constants else {
        return;
    };
    macro_rules! round {
        ($a:ident, $b:ident, $c:ident, $d:ident, $e:ident, $f:ident, $g:ident, $h:ident, $k:expr, $w:expr) => {{
            let s1 = $e.rotate_right(6) ^ $e.rotate_right(11) ^ $e.rotate_right(25);
            let ch = ($e & $f) ^ ((!$e) & $g);
            let temp1 = $h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add($k)
                .wrapping_add($w);
            let s0 = $a.rotate_right(2) ^ $a.rotate_right(13) ^ $a.rotate_right(22);
            let maj = ($a & $b) ^ ($a & $c) ^ ($b & $c);
            $d = $d.wrapping_add(temp1);
            $h = temp1.wrapping_add(s0.wrapping_add(maj));
        }};
    }
    macro_rules! r16 {
        ($a:ident, $b:ident, $c:ident, $d:ident, $e:ident, $f:ident, $g:ident, $h:ident, $i:expr) => {
            round!($a, $b, $c, $d, $e, $f, $g, $h, first[$i], w[$i])
        };
    }
    r16!(a, b, c, d, e, f, g, h, 0);
    r16!(h, a, b, c, d, e, f, g, 1);
    r16!(g, h, a, b, c, d, e, f, 2);
    r16!(f, g, h, a, b, c, d, e, 3);
    r16!(e, f, g, h, a, b, c, d, 4);
    r16!(d, e, f, g, h, a, b, c, 5);
    r16!(c, d, e, f, g, h, a, b, 6);
    r16!(b, c, d, e, f, g, h, a, 7);
    r16!(a, b, c, d, e, f, g, h, 8);
    r16!(h, a, b, c, d, e, f, g, 9);
    r16!(g, h, a, b, c, d, e, f, 10);
    r16!(f, g, h, a, b, c, d, e, 11);
    r16!(e, f, g, h, a, b, c, d, 12);
    r16!(d, e, f, g, h, a, b, c, 13);
    r16!(c, d, e, f, g, h, a, b, 14);
    r16!(b, c, d, e, f, g, h, a, 15);
    for k in rest {
        // Word t takes the slot of word t - 16.
        macro_rules! r_ext {
            ($a:ident, $b:ident, $c:ident, $d:ident, $e:ident, $f:ident, $g:ident, $h:ident, $i:expr) => {{
                let w15 = w[($i + 1) & 15];
                let w2 = w[($i + 14) & 15];
                let s0 = w15.rotate_right(7) ^ w15.rotate_right(18) ^ (w15 >> 3);
                let s1 = w2.rotate_right(17) ^ w2.rotate_right(19) ^ (w2 >> 10);
                w[$i] = w[$i]
                    .wrapping_add(s0)
                    .wrapping_add(w[($i + 9) & 15])
                    .wrapping_add(s1);
                round!($a, $b, $c, $d, $e, $f, $g, $h, k[$i], w[$i]);
            }};
        }
        r_ext!(a, b, c, d, e, f, g, h, 0);
        r_ext!(h, a, b, c, d, e, f, g, 1);
        r_ext!(g, h, a, b, c, d, e, f, 2);
        r_ext!(f, g, h, a, b, c, d, e, 3);
        r_ext!(e, f, g, h, a, b, c, d, 4);
        r_ext!(d, e, f, g, h, a, b, c, 5);
        r_ext!(c, d, e, f, g, h, a, b, 6);
        r_ext!(b, c, d, e, f, g, h, a, 7);
        r_ext!(a, b, c, d, e, f, g, h, 8);
        r_ext!(h, a, b, c, d, e, f, g, 9);
        r_ext!(g, h, a, b, c, d, e, f, 10);
        r_ext!(f, g, h, a, b, c, d, e, 11);
        r_ext!(e, f, g, h, a, b, c, d, 12);
        r_ext!(d, e, f, g, h, a, b, c, 13);
        r_ext!(c, d, e, f, g, h, a, b, 14);
        r_ext!(b, c, d, e, f, g, h, a, 15);
    }

    let [s0, s1, s2, s3, s4, s5, s6, s7] = *state;
    *state = [
        s0.wrapping_add(a),
        s1.wrapping_add(b),
        s2.wrapping_add(c),
        s3.wrapping_add(d),
        s4.wrapping_add(e),
        s5.wrapping_add(f),
        s6.wrapping_add(g),
        s7.wrapping_add(h),
    ];
}

/// Compute standard SHA-256 over `data`.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize()
}

/// Format a 32-byte digest as 64 lowercase hexadecimal characters.
pub fn hex_digest(digest: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &byte in digest {
        let hi = usize::from(byte >> 4);
        let lo = usize::from(byte & 0x0f);
        if let (Some(&c_hi), Some(&c_lo)) = (HEX.get(hi), HEX.get(lo)) {
            out.push(char::from(c_hi));
            out.push(char::from(c_lo));
        }
    }
    out
}

/// Compute standard SHA-256 over `data` as a 64-character lowercase hex string.
pub fn sha256_hex(data: &[u8]) -> String {
    hex_digest(&sha256(data))
}
