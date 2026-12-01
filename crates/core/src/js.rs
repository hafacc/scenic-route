//! JavaScript's number semantics where they differ from Rust's, so the port's floats and strings
//! match the TypeScript bit for bit.

/// `Math.round`: halves round up, toward positive infinity.
pub(crate) fn js_round(value: f64) -> f64 {
    let floor = value.floor();
    if value - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

/// `Number.prototype.toFixed`: the exact value rounded half up at `digits` places.
pub(crate) fn to_fixed(value: f64, digits: usize) -> String {
    if !value.is_finite() || value.abs() >= 1e21 {
        return format!("{value}");
    }
    // Rust prints the exact decimal expansion at this precision, so the tie test below is exact.
    let exact = format!("{:.1100}", value.abs());
    let (whole, fraction) = exact.split_once('.').unwrap_or((&exact, ""));
    let mut kept: Vec<u8> = whole
        .bytes()
        .chain(fraction.bytes().take(digits))
        .map(|byte| byte - b'0')
        .collect();
    let rest = &fraction.as_bytes()[digits.min(fraction.len())..];
    if rest.first().is_some_and(|&digit| digit >= b'5') {
        let mut at = kept.len();
        loop {
            if at == 0 {
                kept.insert(0, 1);
                break;
            }
            at -= 1;
            if kept[at] == 9 {
                kept[at] = 0;
            } else {
                kept[at] += 1;
                break;
            }
        }
    }
    let split = kept.len() - digits;
    let mut text: String = kept[..split]
        .iter()
        .map(|digit| char::from(b'0' + digit))
        .collect();
    if digits > 0 {
        text.push('.');
        text.extend(kept[split..].iter().map(|digit| char::from(b'0' + digit)));
    }
    if value < 0.0 {
        format!("-{text}")
    } else {
        text
    }
}

/// A number as JavaScript's `String(value)` writes it, for the whole numbers the directions print.
pub(crate) fn js_integer(value: f64) -> String {
    if value == value.trunc() && value.abs() < 1e21 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_halves_up() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(-2.6), -3.0);
    }

    #[test]
    fn to_fixed_rounds_exact_halves_up() {
        assert_eq!(to_fixed(0.25, 1), "0.3");
        assert_eq!(to_fixed(0.35, 1), "0.3");
        assert_eq!(to_fixed(1.05, 1), "1.1");
        assert_eq!(to_fixed(9.96, 1), "10.0");
        assert_eq!(to_fixed(12.0, 2), "12.00");
        assert_eq!(to_fixed(-0.04, 1), "-0.0");
    }
}
