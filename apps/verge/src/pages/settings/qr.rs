//! Lightweight pure-Rust ISO/IEC 18004 QR code generator (Versions 1–6, Byte mode, ECC level M)
//! with a GPUI vector canvas renderer. Zero external dependencies.

use gpui_kit::{
    AnyElement, Bounds, Hsla, IntoElement as _, Pixels, Styled as _, canvas, fill, point, px, rgb,
    size,
};

const QUIET_ZONE_MODULES: usize = 4;
const FORMAT_MASK: u16 = 0x5412;
const FORMAT_POLY: u16 = 0x0537;
/// ECC level M format indicator (`00` in ISO/IEC 18004 Table 12).
const ECC_LEVEL_M_BITS: u16 = 0b00;

struct VersionSpec {
    size: usize,
    total_data_codewords: usize,
    ec_codewords_per_block: usize,
    num_blocks: usize,
    alignment_center: Option<usize>,
    remainder_bits: usize,
}

/// ISO/IEC 18004 Table 9 parameters for ECC level M, Versions 1–6 (up to 106 byte payload).
const VERSION_SPECS: [VersionSpec; 6] = [
    VersionSpec {
        size: 21,
        total_data_codewords: 16,
        ec_codewords_per_block: 10,
        num_blocks: 1,
        alignment_center: None,
        remainder_bits: 0,
    },
    VersionSpec {
        size: 25,
        total_data_codewords: 28,
        ec_codewords_per_block: 16,
        num_blocks: 1,
        alignment_center: Some(18),
        remainder_bits: 7,
    },
    VersionSpec {
        size: 29,
        total_data_codewords: 44,
        ec_codewords_per_block: 26,
        num_blocks: 1,
        alignment_center: Some(22),
        remainder_bits: 7,
    },
    VersionSpec {
        size: 33,
        total_data_codewords: 64,
        ec_codewords_per_block: 18,
        num_blocks: 2,
        alignment_center: Some(26),
        remainder_bits: 7,
    },
    VersionSpec {
        size: 37,
        total_data_codewords: 86,
        ec_codewords_per_block: 24,
        num_blocks: 2,
        alignment_center: Some(30),
        remainder_bits: 7,
    },
    VersionSpec {
        size: 41,
        total_data_codewords: 108,
        ec_codewords_per_block: 16,
        num_blocks: 4,
        alignment_center: Some(34),
        remainder_bits: 7,
    },
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct QrCode {
    size: usize,
    modules: Vec<bool>,
}

impl QrCode {
    /// Encodes a UTF-8 / ASCII string (up to 106 bytes) in ISO/IEC 18004 Byte mode at ECC level M.
    pub(super) fn encode_str(text: &str) -> Option<Self> {
        Self::encode(text.as_bytes())
    }

    /// Encodes raw bytes (up to 106 bytes) in ISO/IEC 18004 Byte mode at ECC level M.
    pub(super) fn encode(data: &[u8]) -> Option<Self> {
        let spec = select_version(data.len())?;
        let data_codewords = encode_byte_mode_codewords(data, spec.total_data_codewords);
        let final_bits = build_interleaved_bitstream(&data_codewords, spec);

        let mut base = Matrix::new(spec.size);
        place_function_patterns(&mut base, spec);
        place_data_bits(&mut base, &final_bits);

        let mut best_modules: Option<Vec<bool>> = None;
        let mut best_penalty = usize::MAX;
        for mask in 0u8..8 {
            let mut candidate = base.clone();
            apply_mask(&mut candidate, mask);
            place_format_info(&mut candidate, format_info_bits(mask));
            let penalty = penalty_score(&candidate);
            if penalty < best_penalty {
                best_penalty = penalty;
                best_modules = Some(candidate.modules);
            }
        }

        Some(Self {
            size: spec.size,
            modules: best_modules?,
        })
    }

    #[cfg(test)]
    pub(super) fn version(&self) -> u8 {
        ((self.size - 17) / 4) as u8
    }

    pub(super) fn size(&self) -> usize {
        self.size
    }

    pub(super) fn is_dark(&self, row: usize, col: usize) -> bool {
        debug_assert!(row < self.size && col < self.size);
        self.modules[row * self.size + col]
    }
}

/// Renders a scannable QR code onto a GPUI canvas with a standard 4-module white quiet zone.
pub(super) fn render_qr_canvas(qr: QrCode, side: Pixels) -> AnyElement {
    let white: Hsla = rgb(0xffffff).into();
    let black: Hsla = rgb(0x000000).into();
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let width = f32::from(bounds.size.width);
            let height = f32::from(bounds.size.height);
            if width <= 0.0 || height <= 0.0 {
                return;
            }
            window.paint_quad(fill(bounds, white));

            let side_px = width.min(height);
            let origin_x = f32::from(bounds.left()) + (width - side_px) * 0.5;
            let origin_y = f32::from(bounds.top()) + (height - side_px) * 0.5;
            let grid_size = qr.size();
            let total_modules = (grid_size + QUIET_ZONE_MODULES * 2) as f32;
            let module_px = side_px / total_modules;

            for row in 0..grid_size {
                let y0 = (origin_y + (row + QUIET_ZONE_MODULES) as f32 * module_px).floor();
                let y1 = (origin_y + (row + QUIET_ZONE_MODULES + 1) as f32 * module_px).floor();
                let cell_h = (y1 - y0).max(1.0);
                for col in 0..grid_size {
                    if !qr.is_dark(row, col) {
                        continue;
                    }
                    let x0 = (origin_x + (col + QUIET_ZONE_MODULES) as f32 * module_px).floor();
                    let x1 = (origin_x + (col + QUIET_ZONE_MODULES + 1) as f32 * module_px).floor();
                    let cell_w = (x1 - x0).max(1.0);
                    let cell_bounds =
                        Bounds::new(point(px(x0), px(y0)), size(px(cell_w), px(cell_h)));
                    window.paint_quad(fill(cell_bounds, black));
                }
            }
        },
    )
    .w(side)
    .h(side)
    .into_any_element()
}

fn select_version(byte_len: usize) -> Option<&'static VersionSpec> {
    // Byte mode header for Versions 1–9 is 4-bit mode indicator + 8-bit character count = 12 bits.
    let needed_bits = 12 + byte_len.checked_mul(8)?;
    VERSION_SPECS
        .iter()
        .find(|spec| needed_bits <= spec.total_data_codewords * 8)
}

fn encode_byte_mode_codewords(data: &[u8], capacity_codewords: usize) -> Vec<u8> {
    let capacity_bits = capacity_codewords * 8;
    let mut bits: Vec<bool> = Vec::with_capacity(capacity_bits);
    // Byte mode indicator: 0100.
    push_bits(&mut bits, 0b0100, 4);
    // 8-bit character count indicator (Versions 1–9).
    push_bits(&mut bits, data.len() as u32, 8);
    for &byte in data {
        push_bits(&mut bits, u32::from(byte), 8);
    }
    // Up to 4 terminator zero bits.
    let terminator = (capacity_bits - bits.len()).min(4);
    push_bits(&mut bits, 0, terminator);
    // Pad to next byte boundary.
    while !bits.len().is_multiple_of(8) {
        bits.push(false);
    }

    let mut codewords = Vec::with_capacity(capacity_codewords);
    for chunk in bits.as_chunks::<8>().0 {
        let mut byte = 0u8;
        for &bit in chunk {
            byte = (byte << 1) | u8::from(bit);
        }
        codewords.push(byte);
    }
    // Alternate standard pad codewords 0xEC and 0x11.
    const PAD_BYTES: [u8; 2] = [0xEC, 0x11];
    let mut pad_index = 0;
    while codewords.len() < capacity_codewords {
        codewords.push(PAD_BYTES[pad_index & 1]);
        pad_index += 1;
    }
    codewords
}

fn push_bits(bits: &mut Vec<bool>, value: u32, width: usize) {
    for shift in (0..width).rev() {
        bits.push(((value >> shift) & 1) != 0);
    }
}

fn build_interleaved_bitstream(data_codewords: &[u8], spec: &VersionSpec) -> Vec<bool> {
    let block_data_len = spec.total_data_codewords / spec.num_blocks;
    debug_assert_eq!(block_data_len * spec.num_blocks, spec.total_data_codewords);

    let generator = rs_generator_poly(spec.ec_codewords_per_block);
    let mut data_blocks: Vec<&[u8]> = Vec::with_capacity(spec.num_blocks);
    let mut ec_blocks: Vec<Vec<u8>> = Vec::with_capacity(spec.num_blocks);
    for block_idx in 0..spec.num_blocks {
        let start = block_idx * block_data_len;
        let block = &data_codewords[start..start + block_data_len];
        data_blocks.push(block);
        ec_blocks.push(rs_remainder(block, &generator));
    }

    let total_codewords = spec.total_data_codewords + spec.num_blocks * spec.ec_codewords_per_block;
    let mut bits = Vec::with_capacity(total_codewords * 8 + spec.remainder_bits);
    for i in 0..block_data_len {
        for block in &data_blocks {
            push_bits(&mut bits, u32::from(block[i]), 8);
        }
    }
    for i in 0..spec.ec_codewords_per_block {
        for block in &ec_blocks {
            push_bits(&mut bits, u32::from(block[i]), 8);
        }
    }
    bits.extend(std::iter::repeat_n(false, spec.remainder_bits));
    bits
}

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut product = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            product ^= a;
        }
        let carry = a & 0x80;
        a <<= 1;
        if carry != 0 {
            a ^= 0x1D;
        }
        b >>= 1;
    }
    product
}

fn rs_generator_poly(degree: usize) -> Vec<u8> {
    let mut poly = vec![1u8];
    let mut root = 1u8;
    for _ in 0..degree {
        let mut next = vec![0u8; poly.len() + 1];
        for (i, &coeff) in poly.iter().enumerate() {
            next[i] ^= coeff;
            next[i + 1] ^= gf_mul(coeff, root);
        }
        poly = next;
        root = gf_mul(root, 2);
    }
    poly
}

fn rs_remainder(data: &[u8], generator: &[u8]) -> Vec<u8> {
    let ec_len = generator.len() - 1;
    let mut rem = vec![0u8; ec_len];
    for &byte in data {
        let factor = byte ^ rem[0];
        rem.copy_within(1.., 0);
        rem[ec_len - 1] = 0;
        for i in 0..ec_len {
            rem[i] ^= gf_mul(generator[i + 1], factor);
        }
    }
    rem
}

#[derive(Clone)]
struct Matrix {
    size: usize,
    modules: Vec<bool>,
    is_function: Vec<bool>,
}

impl Matrix {
    fn new(size: usize) -> Self {
        Self {
            size,
            modules: vec![false; size * size],
            is_function: vec![false; size * size],
        }
    }

    fn set_function(&mut self, row: usize, col: usize, dark: bool) {
        let idx = row * self.size + col;
        self.modules[idx] = dark;
        self.is_function[idx] = true;
    }

    fn get(&self, row: usize, col: usize) -> bool {
        self.modules[row * self.size + col]
    }
}

fn place_function_patterns(matrix: &mut Matrix, spec: &VersionSpec) {
    let size = spec.size;
    // Finder patterns (7x7) + 1-module white separator around each.
    place_finder(matrix, 0, 0);
    place_finder(matrix, 0, size - 7);
    place_finder(matrix, size - 7, 0);

    // Alignment pattern (5x5) for Versions 2–6.
    if let Some(center) = spec.alignment_center {
        place_alignment(matrix, center, center);
    }

    // Timing patterns along row 6 and col 6.
    for i in 8..(size - 8) {
        let dark = i % 2 == 0;
        matrix.set_function(6, i, dark);
        matrix.set_function(i, 6, dark);
    }

    // Reserve format information slots around top-left, bottom-left, and top-right.
    for i in 0..=8 {
        if i != 6 {
            matrix.set_function(8, i, false);
            matrix.set_function(i, 8, false);
        }
    }
    for i in (size - 8)..size {
        matrix.set_function(8, i, false);
    }
    for i in (size - 7)..size {
        matrix.set_function(i, 8, false);
    }

    // Fixed dark module at (4 * version + 9, 8) == (size - 8, 8).
    matrix.set_function(size - 8, 8, true);
}

fn place_finder(matrix: &mut Matrix, top: usize, left: usize) {
    let size = matrix.size as isize;
    for dr in -1isize..=7 {
        let r = top as isize + dr;
        if r < 0 || r >= size {
            continue;
        }
        for dc in -1isize..=7 {
            let c = left as isize + dc;
            if c < 0 || c >= size {
                continue;
            }
            let in_box = (0..=6).contains(&dr) && (0..=6).contains(&dc);
            let dark = in_box
                && (dr == 0
                    || dr == 6
                    || dc == 0
                    || dc == 6
                    || ((2..=4).contains(&dr) && (2..=4).contains(&dc)));
            matrix.set_function(r as usize, c as usize, dark);
        }
    }
}

fn place_alignment(matrix: &mut Matrix, center_row: usize, center_col: usize) {
    for dr in -2isize..=2 {
        for dc in -2isize..=2 {
            let dist = dr.abs().max(dc.abs());
            let dark = dist != 1;
            matrix.set_function(
                (center_row as isize + dr) as usize,
                (center_col as isize + dc) as usize,
                dark,
            );
        }
    }
}

fn place_data_bits(matrix: &mut Matrix, bits: &[bool]) {
    let size = matrix.size;
    let mut bit_idx = 0usize;
    let mut upward = true;
    let mut col = size as isize - 1;

    while col > 0 {
        if col == 6 {
            col -= 1;
        }
        for step in 0..size {
            let row = if upward { size - 1 - step } else { step };
            for offset in 0..2 {
                let c = (col - offset) as usize;
                let idx = row * size + c;
                if !matrix.is_function[idx] {
                    matrix.modules[idx] = bits.get(bit_idx).copied().unwrap_or(false);
                    bit_idx += 1;
                }
            }
        }
        upward = !upward;
        col -= 2;
    }
    debug_assert_eq!(bit_idx, bits.len());
}

fn apply_mask(matrix: &mut Matrix, mask: u8) {
    let size = matrix.size;
    for row in 0..size {
        for col in 0..size {
            let idx = row * size + col;
            if matrix.is_function[idx] {
                continue;
            }
            let invert = match mask {
                0 => (row + col) % 2 == 0,
                1 => row % 2 == 0,
                2 => col % 3 == 0,
                3 => (row + col) % 3 == 0,
                4 => ((row / 2) + (col / 3)) % 2 == 0,
                5 => (row * col) % 2 + (row * col) % 3 == 0,
                6 => ((row * col) % 2 + (row * col) % 3) % 2 == 0,
                7 => ((row + col) % 2 + (row * col) % 3) % 2 == 0,
                _ => false,
            };
            if invert {
                matrix.modules[idx] = !matrix.modules[idx];
            }
        }
    }
}

fn format_info_bits(mask: u8) -> u16 {
    let data = (ECC_LEVEL_M_BITS << 3) | u16::from(mask & 0b111);
    let mut rem = data << 10;
    for bit in (10..=14).rev() {
        if ((rem >> bit) & 1) != 0 {
            rem ^= FORMAT_POLY << (bit - 10);
        }
    }
    ((data << 10) | rem) ^ FORMAT_MASK
}

fn place_format_info(matrix: &mut Matrix, format_bits: u16) {
    let size = matrix.size;
    let bit = |pos: u32| ((format_bits >> pos) & 1) != 0;

    // Copy 1 around top-left finder (MSB bit 14 -> LSB bit 0).
    let copy1 = [
        (8, 0),
        (8, 1),
        (8, 2),
        (8, 3),
        (8, 4),
        (8, 5),
        (8, 7),
        (8, 8),
        (7, 8),
        (5, 8),
        (4, 8),
        (3, 8),
        (2, 8),
        (1, 8),
        (0, 8),
    ];
    for (i, &(r, c)) in copy1.iter().enumerate() {
        matrix.set_function(r, c, bit(14 - i as u32));
    }

    // Copy 2 split along bottom-left (bits 14..=8) and top-right (bits 7..=0).
    for i in 0..7 {
        matrix.set_function(size - 1 - i, 8, bit(14 - i as u32));
    }
    for i in 0..8 {
        matrix.set_function(8, size - 8 + i, bit(7 - i as u32));
    }
}

fn penalty_score(matrix: &Matrix) -> usize {
    let size = matrix.size;
    let mut penalty = 0usize;

    // N1: adjacent same-color runs >= 5 in rows and columns.
    for row in 0..size {
        penalty += line_run_penalty((0..size).map(|col| matrix.get(row, col)));
    }
    for col in 0..size {
        penalty += line_run_penalty((0..size).map(|row| matrix.get(row, col)));
    }

    // N2: 2x2 blocks of the same color.
    for row in 0..(size - 1) {
        for col in 0..(size - 1) {
            let color = matrix.get(row, col);
            if color == matrix.get(row, col + 1)
                && color == matrix.get(row + 1, col)
                && color == matrix.get(row + 1, col + 1)
            {
                penalty += 3;
            }
        }
    }

    // N3: finder-like 1:1:3:1:1 patterns preceded or followed by 4 light modules.
    const PATTERN_A: [bool; 11] = [
        true, false, true, true, true, false, true, false, false, false, false,
    ];
    const PATTERN_B: [bool; 11] = [
        false, false, false, false, true, false, true, true, true, false, true,
    ];
    for row in 0..size {
        for start in 0..=(size - 11) {
            let matches_a = (0..11).all(|k| matrix.get(row, start + k) == PATTERN_A[k]);
            let matches_b = (0..11).all(|k| matrix.get(row, start + k) == PATTERN_B[k]);
            if matches_a || matches_b {
                penalty += 40;
            }
        }
    }
    for col in 0..size {
        for start in 0..=(size - 11) {
            let matches_a = (0..11).all(|k| matrix.get(start + k, col) == PATTERN_A[k]);
            let matches_b = (0..11).all(|k| matrix.get(start + k, col) == PATTERN_B[k]);
            if matches_a || matches_b {
                penalty += 40;
            }
        }
    }

    // N4: dark module balance deviation from 50% in 5% steps.
    let dark = matrix.modules.iter().filter(|&&m| m).count();
    let total = size * size;
    let k = (dark * 20).abs_diff(total * 10) / total;
    penalty + k * 10
}

fn line_run_penalty(mut iter: impl Iterator<Item = bool>) -> usize {
    let Some(mut prev) = iter.next() else {
        return 0;
    };
    let mut run = 1usize;
    let mut score = 0usize;
    for current in iter {
        if current == prev {
            run += 1;
        } else {
            if run >= 5 {
                score += 3 + (run - 5);
            }
            prev = current;
            run = 1;
        }
    }
    if run >= 5 {
        score += 3 + (run - 5);
    }
    score
}

#[cfg(test)]
mod tests {
    use super::{QrCode, format_info_bits, rs_generator_poly, rs_remainder};

    fn assert_finder_pattern(qr: &QrCode, top: usize, left: usize) {
        for dr in 0..7 {
            for dc in 0..7 {
                let expected = dr == 0
                    || dr == 6
                    || dc == 0
                    || dc == 6
                    || ((2..=4).contains(&dr) && (2..=4).contains(&dc));
                assert_eq!(
                    qr.is_dark(top + dr, left + dc),
                    expected,
                    "finder mismatch at ({}, {})",
                    top + dr,
                    left + dc
                );
            }
        }
    }

    #[test]
    fn encodes_ca_download_url_as_valid_version_2_matrix() {
        let url = "http://tap.local/ca.crt";
        assert_eq!(url.len(), 23);
        let qr = QrCode::encode_str(url).expect("URL should encode");
        assert_eq!(qr.version(), 2);
        assert_eq!(qr.size(), 25);

        assert_finder_pattern(&qr, 0, 0);
        assert_finder_pattern(&qr, 0, 18);
        assert_finder_pattern(&qr, 18, 0);

        // Fixed dark module at (size - 8, 8).
        assert!(qr.is_dark(17, 8));

        // Timing patterns along row 6 and col 6 between separators.
        for i in 8..17 {
            assert_eq!(qr.is_dark(6, i), i % 2 == 0);
            assert_eq!(qr.is_dark(i, 6), i % 2 == 0);
        }

        // Alignment pattern centered at (18, 18).
        assert!(qr.is_dark(18, 18));
        assert!(!qr.is_dark(17, 18));
        assert!(qr.is_dark(16, 18));
    }

    #[test]
    fn selects_expected_versions_across_payload_sizes() {
        let v1 = QrCode::encode_str("http://a.io").unwrap();
        assert_eq!(v1.version(), 1);
        assert_eq!(v1.size(), 21);

        let v3 = QrCode::encode_str("http://192.168.1.100:54809/ca.crt?v=1").unwrap();
        assert_eq!(v3.version(), 3);
        assert_eq!(v3.size(), 29);

        let v4 = QrCode::encode(&[b'a'; 60]).unwrap();
        assert_eq!(v4.version(), 4);
        assert_eq!(v4.size(), 33);

        let v6 = QrCode::encode(&[b'b'; 100]).unwrap();
        assert_eq!(v6.version(), 6);
        assert_eq!(v6.size(), 41);

        assert!(QrCode::encode(&[b'x'; 107]).is_none());
    }

    #[test]
    fn format_info_and_reed_solomon_match_iso_vectors() {
        // ISO/IEC 18004 Table C.1: ECC level M with mask 0 and mask 1.
        assert_eq!(format_info_bits(0), 0b101_0100_0001_0010);
        assert_eq!(format_info_bits(1), 0b101_0001_0010_0101);

        // Standard Version 1-M "HELLO WORLD" (or known 16-byte RS(26,16)) check:
        // Verify RS remainder produces exact 10 ECC bytes for a known Version 1-M codeword stream.
        let generator = rs_generator_poly(10);
        assert_eq!(generator.len(), 11);
        let data = [
            0x20, 0x5B, 0x0B, 0x78, 0xD1, 0x72, 0xDC, 0x4D, 0x43, 0x40, 0xEC, 0x11, 0xEC, 0x11,
            0xEC, 0x11,
        ];
        let ec = rs_remainder(&data, &generator);
        assert_eq!(
            ec,
            vec![0xC4, 0x23, 0x27, 0x77, 0xEB, 0xD7, 0xE7, 0xE2, 0x5D, 0x17]
        );
    }
}
