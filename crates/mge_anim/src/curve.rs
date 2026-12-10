use mge_format::{Interp, ScalarCurve, ScalarKey, TangentMode};

/// Value of a curve at a time, `None` without keys. Holds the first and last key outside.
pub fn eval(curve: &ScalarCurve, t: f32) -> Option<f32> {
    let keys = &curve.keys;
    let (first, last) = (keys.first()?, keys.last()?);
    // a time that is no number holds the first key
    if t.is_nan() || t <= first.t {
        return Some(first.v);
    }
    if t >= last.t {
        return Some(last.v);
    }
    let next = keys
        .partition_point(|key| key.t <= t)
        .clamp(1, keys.len() - 1);
    Some(between(&keys[next - 1], &keys[next], t))
}

fn between(a: &ScalarKey, b: &ScalarKey, t: f32) -> f32 {
    let span = b.t - a.t;
    if span <= f32::EPSILON {
        return b.v;
    }
    let s = (t - a.t) / span;
    match a.interp {
        Interp::Step => a.v,
        Interp::Linear => a.v + (b.v - a.v) * s,
        Interp::Cubic => {
            let (s2, s3) = (s * s, s * s * s);
            (2.0 * s3 - 3.0 * s2 + 1.0) * a.v
                + (s3 - 2.0 * s2 + s) * span * a.tan_out
                + (-2.0 * s3 + 3.0 * s2) * b.v
                + (s3 - s2) * span * b.tan_in
        }
    }
}

/// Recomputes the slopes of the keys that do not have theirs set by hand.
pub fn update_tangents(curve: &mut ScalarCurve) {
    let keys = &mut curve.keys;
    for index in 0..keys.len() {
        let slope = match keys[index].tangent {
            TangentMode::Free | TangentMode::Broken => continue,
            TangentMode::Flat => 0.0,
            TangentMode::Auto => {
                let before = index.checked_sub(1).map(|i| keys[i]);
                let after = keys.get(index + 1).copied();
                auto_slope(before, keys[index], after)
            }
        };
        keys[index].tan_in = slope;
        keys[index].tan_out = slope;
    }
}

// through the neighbours, flat at a peak so the curve never overshoots a key
fn auto_slope(before: Option<ScalarKey>, key: ScalarKey, after: Option<ScalarKey>) -> f32 {
    let slope = |a: ScalarKey, b: ScalarKey| {
        let span = b.t - a.t;
        if span <= f32::EPSILON {
            0.0
        } else {
            (b.v - a.v) / span
        }
    };
    match (before, after) {
        (Some(before), Some(after)) => {
            let (left, right) = (slope(before, key), slope(key, after));
            if left * right <= 0.0 {
                0.0
            } else {
                slope(before, after)
            }
        }
        (Some(before), None) => slope(before, key),
        (None, Some(after)) => slope(key, after),
        (None, None) => 0.0,
    }
}

/// Sets a key at a time, replacing one that is already there. Returns its index.
pub fn set_key(curve: &mut ScalarCurve, t: f32, v: f32) -> usize {
    const SAME: f32 = 1e-4;
    let index = curve.keys.partition_point(|key| key.t < t - SAME);
    match curve.keys.get_mut(index) {
        Some(key) if (key.t - t).abs() <= SAME => key.v = v,
        _ => curve.keys.insert(index, ScalarKey::new(t, v)),
    }
    update_tangents(curve);
    index
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curve(keys: &[(f32, f32)]) -> ScalarCurve {
        let mut curve = ScalarCurve {
            keys: keys.iter().map(|&(t, v)| ScalarKey::new(t, v)).collect(),
        };
        update_tangents(&mut curve);
        curve
    }

    #[test]
    fn a_time_that_is_no_number_holds_the_first_key() {
        let curve = curve(&[(0.0, 1.0), (1.0, 2.0), (2.0, 3.0)]);
        assert_eq!(eval(&curve, f32::NAN), Some(1.0));
    }

    #[test]
    fn a_curve_passes_through_its_keys_and_holds_the_ends() {
        let curve = curve(&[(0.0, 1.0), (1.0, 3.0), (2.0, 2.0)]);
        assert_eq!(eval(&curve, -1.0), Some(1.0));
        assert_eq!(eval(&curve, 0.0), Some(1.0));
        assert!((eval(&curve, 1.0).unwrap() - 3.0).abs() < 1e-5);
        assert_eq!(eval(&curve, 5.0), Some(2.0));
        assert_eq!(eval(&ScalarCurve::default(), 0.0), None);
    }

    #[test]
    fn auto_tangents_do_not_overshoot() {
        let curve = curve(&[(0.0, 0.0), (1.0, 1.0), (2.0, 0.0)]);
        for step in 0..=40 {
            let value = eval(&curve, step as f32 * 0.05).unwrap();
            assert!((-1e-5..=1.0 + 1e-5).contains(&value), "{value}");
        }
    }

    #[test]
    fn two_keys_on_auto_run_straight() {
        let curve = curve(&[(0.0, 0.0), (2.0, 4.0)]);
        assert!((eval(&curve, 0.5).unwrap() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn step_and_linear_keys() {
        let mut curve = curve(&[(0.0, 0.0), (1.0, 2.0), (2.0, 4.0)]);
        curve.keys[0].interp = Interp::Step;
        curve.keys[1].interp = Interp::Linear;
        assert_eq!(eval(&curve, 0.9), Some(0.0));
        assert!((eval(&curve, 1.5).unwrap() - 3.0).abs() < 1e-5);
    }

    #[test]
    fn hand_set_slopes_are_kept() {
        let mut curve = curve(&[(0.0, 0.0), (1.0, 0.0)]);
        curve.keys[0].tangent = TangentMode::Broken;
        curve.keys[0].tan_out = 3.0;
        update_tangents(&mut curve);
        assert_eq!(curve.keys[0].tan_out, 3.0);
        assert!(eval(&curve, 0.3).unwrap() > 0.1);
    }

    #[test]
    fn a_key_is_set_in_order_or_replaced() {
        let mut curve = curve(&[(0.0, 0.0), (2.0, 2.0)]);
        assert_eq!(set_key(&mut curve, 1.0, 5.0), 1);
        assert_eq!(set_key(&mut curve, 1.0, 6.0), 1);
        assert_eq!(set_key(&mut curve, 3.0, 1.0), 3);
        let keys: Vec<_> = curve.keys.iter().map(|key| (key.t, key.v)).collect();
        assert_eq!(keys, [(0.0, 0.0), (1.0, 6.0), (2.0, 2.0), (3.0, 1.0)]);
    }
}
