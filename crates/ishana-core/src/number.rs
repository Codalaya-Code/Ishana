//! Comparing JSON values the way the data model defines it: `1` equals `1.0`.

use serde_json::{Number, Value};

pub(crate) fn same_number(a: &Number, b: &Number) -> bool {
    match (whole(a), whole(b)) {
        (Some(a), Some(b)) => a == b,
        (None, None) => a.as_f64() == b.as_f64(),
        _ => false,
    }
}

/// The exact value of a number with no fractional part, or `None` for others.
fn whole(number: &Number) -> Option<i128> {
    if let Some(n) = number.as_i128() {
        return Some(n);
    }
    let float = number.as_f64()?;
    // Every whole number that JSON can hold as an integer is inside this range.
    let in_range = float.abs() < 2f64.powi(100);
    (float.fract() == 0.0 && in_range).then_some(float as i128)
}

/// Compares whole values. Used for the contents of arrays.
pub(crate) fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => same_number(a, b),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_value(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, a)| b.get(key).is_some_and(|b| same_value(a, b)))
        }
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn whole_numbers_match_whatever_their_form() {
        for (a, b) in [
            (json!(1), json!(1.0)),
            (json!(-3), json!(-3.0)),
            (json!(0), json!(-0.0)),
            (json!(1e300), json!(1e300)),
            (json!([1, { "a": 2 }]), json!([1.0, { "a": 2.0 }])),
        ] {
            assert!(same_value(&a, &b), "{a} and {b}");
        }
    }

    #[test]
    fn different_values_do_not_match() {
        for (a, b) in [
            (json!(1), json!(1.5)),
            (json!(1), json!("1")),
            (json!(1), json!(true)),
            // These two are the same once rounded to a float.
            (
                json!(9_007_199_254_740_993_u64),
                json!(9_007_199_254_740_992.0),
            ),
            (json!(u64::MAX), json!(u64::MAX as f64)),
            (json!([1, 2]), json!([2, 1])),
            (json!([null]), json!([])),
        ] {
            assert!(!same_value(&a, &b), "{a} and {b}");
        }
    }
}
