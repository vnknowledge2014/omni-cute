/// Exact Cauchy GF(2^8) Reed-Solomon erasure coding for Omni-Cute v7.0 UDP video.
///
/// Field parameters (frozen wire contract):
/// - Primitive polynomial: `0x11D` (`x^8 + x^4 + x^3 + x^2 + 1`)
/// - Generator: `2`
/// - `1 <= fec_count <= 4`, `1 <= data_count <= 250`
/// - Cauchy matrix: `M[p][d] = gf_inv(p ^ (4 + d))`
/// - Parity shard `p` layout: `[hi(enc_len), lo(enc_len), ...encoded_bytes]`
///   where `enc_len` encodes each data shard's original byte length (`len_d`)
///   and shorter shards are zero-padded to `max_data_len`.

pub const GF256_POLY: u16 = 0x11D;
pub const GF256_GEN: u8 = 2;
pub const RS_MAX_DATA_SHARDS: usize = 250;
pub const RS_MAX_FEC_SHARDS: usize = 4;

struct GfTables {
    exp: [u8; 512],
    log: [u8; 256],
}

const fn build_gf_tables() -> GfTables {
    let mut exp = [0u8; 512];
    let mut log = [0u8; 256];
    let mut x: u16 = 1;
    let mut i = 0usize;
    while i < 255 {
        let b = x as u8;
        exp[i] = b;
        exp[i + 255] = b;
        log[b as usize] = i as u8;
        x <<= 1;
        if (x & 0x100) != 0 {
            x ^= GF256_POLY;
        }
        i += 1;
    }
    exp[510] = exp[0];
    exp[511] = exp[1];
    GfTables { exp, log }
}

const GF_TABLES: GfTables = build_gf_tables();

#[inline]
pub fn gf_mul(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        0
    } else {
        GF_TABLES.exp[(GF_TABLES.log[a as usize] as usize) + (GF_TABLES.log[b as usize] as usize)]
    }
}

#[inline]
pub fn gf_inv(a: u8) -> u8 {
    if a == 0 {
        0
    } else {
        GF_TABLES.exp[255 - (GF_TABLES.log[a as usize] as usize)]
    }
}

#[inline]
pub fn gf_div(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        0
    } else {
        gf_mul(a, gf_inv(b))
    }
}

/// Returns Cauchy encoding matrix entry `M[p][d] = gf_inv(p ^ (4 + d))`.
#[inline]
pub fn cauchy_coeff(parity_idx: usize, data_idx: usize) -> u8 {
    debug_assert!(parity_idx < RS_MAX_FEC_SHARDS);
    debug_assert!(data_idx < RS_MAX_DATA_SHARDS);
    let denom = (parity_idx as u8) ^ ((4 + data_idx) as u8);
    gf_inv(denom)
}

#[inline]
fn build_mul_row(coeff: u8) -> [u8; 256] {
    let mut row = [0u8; 256];
    if coeff == 0 {
        return row;
    }
    if coeff == 1 {
        let mut x = 0usize;
        while x < 256 {
            row[x] = x as u8;
            x += 1;
        }
        return row;
    }
    let lc = GF_TABLES.log[coeff as usize] as usize;
    let mut x = 1usize;
    while x < 256 {
        row[x] = GF_TABLES.exp[lc + (GF_TABLES.log[x] as usize)];
        x += 1;
    }
    row
}

#[inline]
fn xor_mul_into(dst: &mut [u8], src: &[u8], coeff: u8) {
    if coeff == 0 || src.is_empty() {
        return;
    }
    let len = dst.len().min(src.len());
    if coeff == 1 {
        for (d, &s) in dst[..len].iter_mut().zip(&src[..len]) {
            *d ^= s;
        }
        return;
    }
    let table = build_mul_row(coeff);
    for (d, &s) in dst[..len].iter_mut().zip(&src[..len]) {
        *d ^= table[s as usize];
    }
}

/// Validates RS geometry (`1 <= data_count <= 250`, `1 <= fec_count <= 4`).
pub fn validate_params(data_count: usize, fec_count: usize) -> Result<(), String> {
    if data_count == 0 || data_count > RS_MAX_DATA_SHARDS {
        return Err(format!(
            "RS data_count={data_count} out of range 1..={RS_MAX_DATA_SHARDS}"
        ));
    }
    if fec_count == 0 || fec_count > RS_MAX_FEC_SHARDS {
        return Err(format!(
            "RS fec_count={fec_count} out of range 1..={RS_MAX_FEC_SHARDS}"
        ));
    }
    Ok(())
}

/// Encodes a single parity shard `parity_idx` (`0 <= parity_idx < RS_MAX_FEC_SHARDS`)
/// into `out` (`[hi(enc_len), lo(enc_len), ...encoded_bytes]`).
pub fn encode_parity_shard_into(
    data_shards: &[&[u8]],
    parity_idx: usize,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    let data_count = data_shards.len();
    if data_count == 0 || data_count > RS_MAX_DATA_SHARDS {
        return Err(format!(
            "RS data_count={data_count} out of range 1..={RS_MAX_DATA_SHARDS}"
        ));
    }
    if parity_idx >= RS_MAX_FEC_SHARDS {
        return Err(format!(
            "RS parity_idx={parity_idx} out of range 0..{RS_MAX_FEC_SHARDS}"
        ));
    }
    let max_len = data_shards.iter().map(|s| s.len()).max().unwrap_or(0);
    if max_len > u16::MAX as usize {
        return Err(format!("RS shard length {max_len} exceeds u16::MAX"));
    }

    out.clear();
    out.resize(2 + max_len, 0);

    for (d, shard) in data_shards.iter().enumerate() {
        let coeff = cauchy_coeff(parity_idx, d);
        let len_u16 = shard.len() as u16;
        out[0] ^= gf_mul(coeff, (len_u16 >> 8) as u8);
        out[1] ^= gf_mul(coeff, (len_u16 & 0xFF) as u8);
        xor_mul_into(&mut out[2..], shard, coeff);
    }
    Ok(())
}

/// Encodes `fec_count` parity shards (`1..=4`) for `data_shards` (`1..=250`).
pub fn encode_shards(data_shards: &[&[u8]], fec_count: usize) -> Result<Vec<Vec<u8>>, String> {
    validate_params(data_shards.len(), fec_count)?;
    let mut parities = Vec::with_capacity(fec_count);
    for p in 0..fec_count {
        let mut buf = Vec::new();
        encode_parity_shard_into(data_shards, p, &mut buf)?;
        parities.push(buf);
    }
    Ok(parities)
}

/// Inverts a `k x k` (`1 <= k <= 4`) matrix over `GF(2^8)` via Gauss-Jordan elimination.
fn invert_gf256_matrix(mat: &mut [[u8; RS_MAX_FEC_SHARDS]; RS_MAX_FEC_SHARDS], k: usize) -> Result<[[u8; RS_MAX_FEC_SHARDS]; RS_MAX_FEC_SHARDS], String> {
    let mut inv = [[0u8; RS_MAX_FEC_SHARDS]; RS_MAX_FEC_SHARDS];
    for i in 0..k {
        inv[i][i] = 1;
    }

    for col in 0..k {
        let mut pivot_row = None;
        for row in col..k {
            if mat[row][col] != 0 {
                pivot_row = Some(row);
                break;
            }
        }
        let piv = pivot_row.ok_or_else(|| "Singular GF(2^8) RS decode matrix".to_string())?;
        if piv != col {
            mat.swap(col, piv);
            inv.swap(col, piv);
        }

        let scale = gf_inv(mat[col][col]);
        if scale != 1 {
            for j in 0..k {
                mat[col][j] = gf_mul(mat[col][j], scale);
                inv[col][j] = gf_mul(inv[col][j], scale);
            }
        }

        for row in 0..k {
            if row == col {
                continue;
            }
            let factor = mat[row][col];
            if factor != 0 {
                for j in 0..k {
                    mat[row][j] ^= gf_mul(factor, mat[col][j]);
                    inv[row][j] ^= gf_mul(factor, inv[col][j]);
                }
            }
        }
    }

    Ok(inv)
}

/// Zero-copy slice-based RS decoder returning `(missing_data_idx, recovered_bytes)` pairs.
///
/// Recovers `1 <= missing <= fec_count` missing data shards when at least `missing`
/// parity shards are present (`parity_shards[p]` has `[hi(enc_len), lo(enc_len), ...data]`).
pub fn decode_missing_shards_in_place<'a, F>(
    data_count: usize,
    fec_count: usize,
    get_data: F,
    parity_shards: &[Option<&[u8]>],
) -> Result<Vec<(usize, Vec<u8>)>, String>
where
    F: Fn(usize) -> Option<&'a [u8]>,
{
    validate_params(data_count, fec_count)?;
    if parity_shards.len() < fec_count {
        return Err(format!(
            "parity_shards slice len {} < fec_count {}",
            parity_shards.len(),
            fec_count
        ));
    }

    let mut missing = Vec::with_capacity(fec_count);
    for d in 0..data_count {
        if get_data(d).is_none() {
            missing.push(d);
        }
    }
    if missing.is_empty() {
        return Ok(Vec::new());
    }
    if missing.len() > fec_count {
        return Err(format!(
            "Too many missing shards ({}) for fec_count ({fec_count})",
            missing.len()
        ));
    }

    let mut avail_parities: Vec<(usize, &[u8])> = Vec::with_capacity(fec_count);
    for (p, slot) in parity_shards.iter().take(fec_count).enumerate() {
        if let Some(bytes) = slot {
            if bytes.len() >= 2 {
                avail_parities.push((p, *bytes));
            }
        }
    }
    let k = missing.len();
    if avail_parities.len() < k {
        return Err(format!(
            "Insufficient RS parities: need {k}, have {}",
            avail_parities.len()
        ));
    }
    avail_parities.truncate(k);

    let max_parity_data_len = avail_parities
        .iter()
        .map(|(_, b)| b.len() - 2)
        .max()
        .unwrap_or(0);
    let mut work_len = max_parity_data_len;
    for d in 0..data_count {
        if let Some(shard) = get_data(d) {
            work_len = work_len.max(shard.len());
        }
    }

    // Build residual rows R[r] = parity[p_r] - sum_{present d} M[p_r][d] * padded(data[d])
    let mut residuals: Vec<Vec<u8>> = Vec::with_capacity(k);
    for &(_, p_bytes) in &avail_parities {
        let mut row = vec![0u8; 2 + work_len];
        let copy_len = p_bytes.len().min(row.len());
        row[..copy_len].copy_from_slice(&p_bytes[..copy_len]);
        residuals.push(row);
    }

    for d in 0..data_count {
        if let Some(shard) = get_data(d) {
            let len_u16 = shard.len() as u16;
            let len_hi = (len_u16 >> 8) as u8;
            let len_lo = (len_u16 & 0xFF) as u8;
            for (r, &(p, _)) in avail_parities.iter().enumerate() {
                let coeff = cauchy_coeff(p, d);
                residuals[r][0] ^= gf_mul(coeff, len_hi);
                residuals[r][1] ^= gf_mul(coeff, len_lo);
                xor_mul_into(&mut residuals[r][2..], shard, coeff);
            }
        }
    }

    // Build k x k Cauchy submatrix M[p_r][missing[c]] and invert it
    let mut submat = [[0u8; RS_MAX_FEC_SHARDS]; RS_MAX_FEC_SHARDS];
    for (r, &(p, _)) in avail_parities.iter().enumerate() {
        for (c, &m_idx) in missing.iter().enumerate() {
            submat[r][c] = cauchy_coeff(p, m_idx);
        }
    }
    let inv = invert_gf256_matrix(&mut submat, k)?;

    // Solve X[c] = sum_{r=0..k} inv[c][r] * residuals[r]
    let mut recovered = Vec::with_capacity(k);
    for (c, &m_idx) in missing.iter().enumerate() {
        let mut len_hi = 0u8;
        let mut len_lo = 0u8;
        for r in 0..k {
            let coeff = inv[c][r];
            len_hi ^= gf_mul(coeff, residuals[r][0]);
            len_lo ^= gf_mul(coeff, residuals[r][1]);
        }
        let orig_len = ((len_hi as usize) << 8) | (len_lo as usize);
        if orig_len > work_len {
            return Err(format!(
                "RS decoded invalid shard length {orig_len} > work_len {work_len} for shard {m_idx}"
            ));
        }
        let mut out = vec![0u8; orig_len];
        for r in 0..k {
            xor_mul_into(&mut out, &residuals[r][2..2 + orig_len], inv[c][r]);
        }
        recovered.push((m_idx, out));
    }

    Ok(recovered)
}

/// Decodes missing entries in `data_shards` in-place using `parity_shards`,
/// returning the number of shards recovered.
pub fn decode_missing_shards(
    data_shards: &mut [Option<Vec<u8>>],
    parity_shards: &[Option<&[u8]>],
) -> Result<usize, String> {
    let data_count = data_shards.len();
    let fec_count = parity_shards.len();
    let recovered = decode_missing_shards_in_place(
        data_count,
        fec_count,
        |idx| data_shards[idx].as_deref(),
        parity_shards,
    )?;
    let count = recovered.len();
    for (idx, bytes) in recovered {
        data_shards[idx] = Some(bytes);
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gf256_field_and_cauchy_matrix_sanity() {
        assert_eq!(gf_mul(0, 123), 0);
        assert_eq!(gf_mul(1, 0xAB), 0xAB);
        assert_eq!(gf_inv(0), 0);
        for a in 1u8..=255 {
            let inv = gf_inv(a);
            assert_ne!(inv, 0);
            assert_eq!(gf_mul(a, inv), 1, "failed inverse for {a}");
            assert_eq!(gf_div(a, a), 1);
        }
        for p in 0..RS_MAX_FEC_SHARDS {
            for d in 0..RS_MAX_DATA_SHARDS {
                assert_ne!(cauchy_coeff(p, d), 0);
            }
        }
    }

    #[test]
    fn rs_recovers_1_to_4_consecutive_burst_losses_and_short_tail() {
        let mut shards: Vec<Vec<u8>> = (0..16)
            .map(|i| {
                let len = match i {
                    15 => 19,  // short tail shard
                    7 => 777,  // variable-length middle shard
                    _ => 1340, // full MTU video chunk
                };
                (0..len)
                    .map(|b| ((b * 37 + i * 53 + 11) & 0xFF) as u8)
                    .collect()
            })
            .collect();
        let shard_refs: Vec<&[u8]> = shards.iter().map(|s| s.as_slice()).collect();
        let parities = encode_shards(&shard_refs, 4).unwrap();
        assert_eq!(parities.len(), 4);
        for p in &parities {
            assert_eq!(p.len(), 2 + 1340);
        }

        // Test 1, 2, 3, and 4 consecutive burst losses across start, middle, and tail
        let burst_cases: &[&[usize]] = &[
            &[0],
            &[15],
            &[4, 5],
            &[14, 15],
            &[6, 7, 8],
            &[13, 14, 15],
            &[0, 1, 2, 3],
            &[5, 6, 7, 8],
            &[12, 13, 14, 15],
        ];

        for lost in burst_cases {
            let mut rx: Vec<Option<Vec<u8>>> = shards.iter().cloned().map(Some).collect();
            for &idx in *lost {
                rx[idx] = None;
            }
            let p_refs: Vec<Option<&[u8]>> = parities.iter().map(|p| Some(p.as_slice())).collect();
            let recovered_n = decode_missing_shards(&mut rx, &p_refs).unwrap();
            assert_eq!(recovered_n, lost.len());
            for (i, got) in rx.iter().enumerate() {
                assert_eq!(got.as_ref().unwrap(), &shards[i], "mismatch at shard {i} for lost={lost:?}");
            }
        }

        // Also test non-consecutive losses when 1 parity shard itself was also dropped
        let mut rx: Vec<Option<Vec<u8>>> = shards.iter().cloned().map(Some).collect();
        for idx in [1, 7, 15] {
            rx[idx] = None;
        }
        let p_refs = vec![
            Some(parities[0].as_slice()),
            None, // parity 1 lost!
            Some(parities[2].as_slice()),
            Some(parities[3].as_slice()),
        ];
        let recovered_n = decode_missing_shards(&mut rx, &p_refs).unwrap();
        assert_eq!(recovered_n, 3);
        for (i, got) in rx.iter().enumerate() {
            assert_eq!(got.as_ref().unwrap(), &shards[i]);
        }
        shards.clear();
    }

    #[test]
    fn rs_max_250_shards_with_1_byte_tail_and_boundary_errors() {
        let shards: Vec<Vec<u8>> = (0..RS_MAX_DATA_SHARDS)
            .map(|i| {
                let len = if i == RS_MAX_DATA_SHARDS - 1 { 1 } else { 64 };
                (0..len).map(|b| ((i * 19 + b * 7 + 3) & 0xFF) as u8).collect()
            })
            .collect();
        let refs: Vec<&[u8]> = shards.iter().map(|s| s.as_slice()).collect();
        let parities = encode_shards(&refs, 4).unwrap();

        // Lose last 4 consecutive shards (246, 247, 248, 249 where 249 is 1-byte tail)
        let mut rx: Vec<Option<Vec<u8>>> = shards.iter().cloned().map(Some).collect();
        for idx in 246..250 {
            rx[idx] = None;
        }
        let p_refs: Vec<Option<&[u8]>> = parities.iter().map(|p| Some(p.as_slice())).collect();
        assert_eq!(decode_missing_shards(&mut rx, &p_refs).unwrap(), 4);
        for idx in 246..250 {
            assert_eq!(rx[idx].as_ref().unwrap(), &shards[idx]);
        }

        // Single-shard edge case (data_count = 1, fec_count = 1)
        let one = vec![b"hello-tail".to_vec()];
        let one_p = encode_shards(&[one[0].as_slice()], 1).unwrap();
        let mut one_rx = vec![None];
        assert_eq!(decode_missing_shards(&mut one_rx, &[Some(one_p[0].as_slice())]).unwrap(), 1);
        assert_eq!(one_rx[0].as_ref().unwrap(), &one[0]);

        // Parameter & insufficient parity errors
        assert!(encode_shards(&[], 1).is_err());
        assert!(encode_shards(&refs, 5).is_err());
        let too_many: Vec<&[u8]> = vec![b"x"; 251];
        assert!(encode_shards(&too_many, 2).is_err());

        let mut fail_rx: Vec<Option<Vec<u8>>> = shards.iter().cloned().map(Some).collect();
        for idx in 0..4 {
            fail_rx[idx] = None;
        }
        let only_3_parities = vec![
            Some(parities[0].as_slice()),
            Some(parities[1].as_slice()),
            None,
            Some(parities[3].as_slice()),
        ];
        assert!(decode_missing_shards(&mut fail_rx, &only_3_parities).is_err());
    }
}
