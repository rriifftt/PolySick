use crate::state::MAX_STEPS;

/// Zero-allocation stack-only Bjorklund Euclidean rhythm generator with rotation.
/// Produces canonical maximally even Euclidean patterns E(pulses, steps).
pub fn generate_euclidean(steps: usize, pulses: usize, rotation: usize) -> [bool; MAX_STEPS] {
    let mut out = [false; MAX_STEPS];
    let n = steps.clamp(1, MAX_STEPS);
    let k = pulses.min(n);
    if k == 0 {
        return out;
    }
    if k == n {
        for slot in out.iter_mut().take(n) {
            *slot = true;
        }
        return out;
    }

    let mut groups = [[false; MAX_STEPS]; MAX_STEPS];
    let mut lengths = [0usize; MAX_STEPS];
    for i in 0..n {
        groups[i][0] = i < k;
        lengths[i] = 1;
    }

    let mut head_count = k;
    let mut rem_count = n - k;

    while rem_count > 1 {
        let append_count = head_count.min(rem_count);
        for i in 0..append_count {
            let src_idx = head_count + rem_count - 1 - i;
            let src_len = lengths[src_idx];
            let dst_len = lengths[i];
            for j in 0..src_len {
                groups[i][dst_len + j] = groups[src_idx][j];
            }
            lengths[i] += src_len;
        }
        if head_count <= rem_count {
            rem_count -= head_count;
        } else {
            let new_rem = head_count - rem_count;
            head_count = rem_count;
            rem_count = new_rem;
        }
    }

    let mut flat = [false; MAX_STEPS];
    let mut pos = 0;
    for g in 0..(head_count + rem_count) {
        for &val in groups[g].iter().take(lengths[g]) {
            flat[pos] = val;
            pos += 1;
        }
    }

    let rot = rotation % n;
    for i in 0..n {
        out[(i + rot) % n] = flat[i];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bjorklund_tresillo_e3_8() {
        let pat = generate_euclidean(8, 3, 0);
        assert_eq!(
            &pat[..8],
            &[true, false, false, true, false, false, true, false]
        );
    }

    #[test]
    fn bjorklund_cinquillo_e5_8() {
        let pat = generate_euclidean(8, 5, 0);
        assert_eq!(
            &pat[..8],
            &[true, false, true, true, false, true, true, false]
        );
    }

    #[test]
    fn bjorklund_rotation() {
        let pat = generate_euclidean(8, 3, 1);
        assert_eq!(
            &pat[..8],
            &[false, true, false, false, true, false, false, true]
        );
    }

    #[test]
    fn bjorklund_edge_cases() {
        let zero = generate_euclidean(16, 0, 0);
        assert!(zero[..16].iter().all(|&b| !b));
        let full = generate_euclidean(5, 5, 2);
        assert!(full[..5].iter().all(|&b| b));
    }
}
