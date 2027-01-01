//! Positions that sort between two others, for ordered lists synced as records (bookmark folders' children).

const DIGITS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const BASE: usize = 62;

#[inline]
fn digit(c: Option<u8>) -> usize {
    match c {
        Some(b @ b'0'..=b'9') => (b - b'0') as usize,
        Some(b @ b'A'..=b'Z') => (b - b'A') as usize + 10,
        Some(b @ b'a'..=b'z') => (b - b'a') as usize + 36,
        _ => 0,
    }
}

#[inline]
fn is_valid_position(position: &str) -> bool {
    !position.is_empty()
        && !position.ends_with('0')
        && position.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// A position after `a` and before `b` (or anywhere after `a` when `b` is none).
pub fn position_between(a: &str, b: Option<&str>) -> String {
    let a_bytes = a.as_bytes();
    let b_bytes = b.map(str::as_bytes);
    let mut out = String::with_capacity(a_bytes.len().max(b_bytes.map_or(0, <[u8]>::len)) + 2);
    let mut a_slice = a_bytes;

    if let Some(b_str) = b {
        let b_bytes = b_str.as_bytes();
        assert!(a_bytes < b_bytes, "position_between: {a} >= {b_str}");

        let mut n = 0;
        while n < b_bytes.len() && a_bytes.get(n).copied().unwrap_or(b'0') == b_bytes[n] {
            n += 1;
        }
        assert!(
            n < b_bytes.len(),
            "position_between: no position between {a} and {b_str}"
        );
        if n > 0 {
            if b_str.is_char_boundary(n) {
                out.push_str(&b_str[..n]);
            } else {
                out.push_str(&String::from_utf8_lossy(&b_bytes[..n]));
            }
        }

        let rest_a = a_bytes.get(n..).unwrap_or(&[]);
        let rest_b = &b_bytes[n..];
        let da = digit(rest_a.first().copied());
        let db = digit(rest_b.first().copied());
        if db > da + 1 {
            out.push(DIGITS[(da + db).div_ceil(2).min(BASE - 1)] as char);
            return out;
        }
        if rest_b.len() > 1 {
            out.push(rest_b[0] as char);
            return out;
        }
        out.push(DIGITS[da] as char);
        a_slice = rest_a.get(1..).unwrap_or(&[]);
    }

    let zs = a_slice.iter().take_while(|&&c| c == b'z').count();
    if zs > 0 {
        let start = a_bytes.len() - a_slice.len();
        out.push_str(&a[start..start + zs]);
        a_slice = &a_slice[zs..];
    }
    let da = digit(a_slice.first().copied());
    out.push(DIGITS[(da + BASE).div_ceil(2).min(BASE - 1)] as char);
    out
}

/// Fills `out` with strictly increasing positions between `lo` and `hi` using midpoint bisection,
/// keeping key lengths logarithmic (`O(log_62(len))`) instead of linear.
fn fill_balanced(out: &mut [String], lo: &str, hi: Option<&str>) {
    if out.is_empty() {
        return;
    }
    let mid = out.len() / 2;
    let (left, mid_and_right) = out.split_at_mut(mid);
    let (mid_slot, right) = mid_and_right.split_at_mut(1);
    mid_slot[0] = position_between(lo, hi);
    let mid_ref = mid_slot[0].as_str();
    fill_balanced(left, lo, Some(mid_ref));
    fill_balanced(right, mid_ref, hi);
}

/// Positions for a list in its order, keeping as many of the known ones as stay in order (the longest increasing run)
/// and placing the rest between their neighbours. A known position ending in 0 or containing non-base-62 bytes isn't
/// kept: nothing sorts before it.
pub fn assign_positions(existing: &[Option<String>]) -> Vec<String> {
    let mut tails: Vec<(usize, &str)> = Vec::new();
    let mut previous: Vec<Option<usize>> = Vec::new();
    for (i, position) in existing.iter().enumerate() {
        let Some(position) = position.as_deref().filter(|p| is_valid_position(p)) else {
            continue;
        };
        if previous.is_empty() {
            previous.resize(existing.len(), None);
        }
        if let Some(&(last_idx, last_pos)) = tails.last()
            && last_pos < position
        {
            previous[i] = Some(last_idx);
            tails.push((i, position));
            continue;
        }
        let lo = tails.partition_point(|&(_, tail)| tail < position);
        if lo > 0 {
            previous[i] = Some(tails[lo - 1].0);
        }
        if lo == tails.len() {
            tails.push((i, position));
        } else {
            tails[lo] = (i, position);
        }
    }

    let mut kept = Vec::with_capacity(tails.len());
    let mut at = tails.last().map(|&(i, _)| i);
    while let Some(i) = at {
        kept.push(i);
        at = previous[i];
    }
    kept.reverse();

    let mut out = vec![String::new(); existing.len()];
    let mut run_start = 0;
    let mut left_bound = "";
    for &k in &kept {
        let right_bound = existing[k].as_deref().unwrap_or("");
        out[k] = right_bound.to_owned();
        if run_start < k {
            fill_balanced(&mut out[run_start..k], left_bound, Some(right_bound));
        }
        left_bound = right_bound;
        run_start = k + 1;
    }
    if run_start < existing.len() {
        fill_balanced(&mut out[run_start..], left_bound, None);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_strictly_ordered_valid(positions: &[String]) {
        for p in positions {
            assert!(is_valid_position(p), "invalid position generated: {p:?}");
        }
        for pair in positions.windows(2) {
            assert!(
                pair[0] < pair[1],
                "positions not strictly increasing: {:?} >= {:?}",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn positions_sort_between_their_neighbours() {
        for (a, b) in [
            ("", None),
            ("1", Some("2")),
            ("A", Some("B")),
            ("Az", Some("B")),
            ("5", None),
            ("", Some("1")),
            ("1", Some("101")),
            ("1", Some("12")),
            ("1", Some("111")),
            ("15", Some("161")),
            ("15", Some("2")),
            ("10", Some("102")),
            ("", Some("01")),
            ("", Some("011")),
            ("zzz", None),
            ("zz5", None),
        ] {
            let p = position_between(a, b);
            assert!(
                is_valid_position(&p),
                "invalid position {p:?} for ({a:?}, {b:?})"
            );
            assert!(p.as_str() > a, "{p} after {a}");
            if let Some(b) = b {
                assert!(p.as_str() < b, "{p} before {b}");
            }
        }
        assert_eq!(position_between("", None), "V");
        assert_eq!(position_between("1", Some("2")), "1V");
        assert_eq!(position_between("Az", Some("B")), "AzV");
        assert_eq!(position_between("1", Some("101")), "100V");
        assert_eq!(position_between("1", Some("21")), "2");
        assert_eq!(position_between("zzz", None), "zzzV");
    }

    #[test]
    fn assign_positions_keeps_lis_and_balances_gaps() {
        let known = |list: &[Option<&str>]| {
            list.iter()
                .map(|p| p.map(str::to_owned))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            assign_positions(&known(&[None, None, None])),
            ["G", "V", "l"]
        );
        assert_eq!(
            assign_positions(&known(&[Some("V"), None, Some("X")])),
            ["V", "W", "X"]
        );
        assert_eq!(
            assign_positions(&known(&[Some("X"), Some("V"), Some("Y")])),
            ["G", "V", "Y"]
        );
        assert!(assign_positions(&[]).is_empty());
    }

    #[test]
    fn assign_positions_large_unpositioned_runs_stay_short_and_ordered() {
        for n in [1_000, 5_000, 10_000, 50_000] {
            let input: Vec<Option<String>> = vec![None; n];
            let positions = assign_positions(&input);
            assert_eq!(positions.len(), n);
            assert_strictly_ordered_valid(&positions);
            let max_len = positions.iter().map(String::len).max().unwrap_or(0);
            assert!(
                max_len <= 8,
                "N={n}: expected logarithmic key length <= 8, got {max_len}"
            );
        }
    }

    #[test]
    fn assign_positions_tight_intervals_stay_short_and_ordered() {
        for (lo, hi, max_allowed) in [("a", "b", 8), ("zzzzz", "zzzzz1", 12)] {
            let n = 5_000;
            let mut input: Vec<Option<String>> = Vec::with_capacity(n + 2);
            input.push(Some(lo.to_owned()));
            input.resize(n + 1, None);
            input.push(Some(hi.to_owned()));

            let positions = assign_positions(&input);
            assert_eq!(positions.len(), n + 2);
            assert_eq!(positions[0], lo);
            assert_eq!(positions[n + 1], hi);
            assert_strictly_ordered_valid(&positions);
            let max_len = positions.iter().map(String::len).max().unwrap_or(0);
            assert!(
                max_len <= max_allowed,
                "interval ({lo}..{hi}): expected max_len <= {max_allowed}, got {max_len}"
            );
        }
    }

    #[test]
    fn position_between_handles_pathological_legacy_keys_without_stack_overflow() {
        let legacy = "z".repeat(20_000);
        let after = position_between(&legacy, None);
        assert!(is_valid_position(&after));
        assert!(after.as_str() > legacy.as_str());
        assert_eq!(after.len(), 20_001);
        assert!(after.ends_with('V'));

        let upper = format!("{legacy}1");
        let between = position_between(&legacy, Some(&upper));
        assert!(is_valid_position(&between));
        assert!(between.as_str() > legacy.as_str());
        assert!(between.as_str() < upper.as_str());

        let upper_z = format!("{legacy}z");
        let between_z = position_between(&legacy, Some(&upper_z));
        assert!(is_valid_position(&between_z));
        assert!(between_z.as_str() > legacy.as_str());
        assert!(between_z.as_str() < upper_z.as_str());
    }

    #[test]
    fn assign_positions_preserves_lis_across_mixed_runs_and_invalid_keys() {
        let existing: Vec<Option<String>> = vec![
            None,
            None,
            Some("Z".to_owned()), // out of order vs B, D, F, H
            Some("B".to_owned()), // kept (LIS)
            Some("0".to_owned()), // invalid: ends in 0
            None,
            Some("D".to_owned()),  // kept (LIS)
            Some("".to_owned()),   // invalid: empty
            Some("E0".to_owned()), // invalid: ends in 0
            Some("!".to_owned()),  // invalid: non-base-62
            None,
            None,
            Some("F".to_owned()), // kept (LIS)
            Some("C".to_owned()), // out of order
            Some("H".to_owned()), // kept (LIS)
            None,
            None,
            None,
        ];
        let assigned = assign_positions(&existing);
        assert_eq!(assigned.len(), existing.len());
        assert_strictly_ordered_valid(&assigned);
        assert_eq!(assigned[3], "B");
        assert_eq!(assigned[6], "D");
        assert_eq!(assigned[12], "F");
        assert_eq!(assigned[14], "H");
    }

    #[test]
    #[should_panic]
    fn position_between_panics_when_a_not_less_than_b() {
        let _ = position_between("B", Some("A"));
    }

    #[test]
    #[should_panic]
    fn position_between_panics_when_b_is_zero_padded_a() {
        let _ = position_between("1", Some("10"));
    }
}
