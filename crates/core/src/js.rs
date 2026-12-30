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

/// `Math.hypot` of two numbers as JavaScriptCore and V8 compute it: scaled by the larger, with
/// the squares summed under Kahan compensation.
pub(crate) fn js_hypot(first: f64, second: f64) -> f64 {
    let largest = first.abs().max(second.abs());
    if largest == 0.0 || largest.is_infinite() {
        return largest;
    }
    let mut sum = 0.0;
    let mut compensation = 0.0;
    for value in [first, second] {
        let scaled = value / largest;
        let summand = scaled * scaled - compensation;
        let preliminary = sum + summand;
        compensation = (preliminary - sum) - summand;
        sum = preliminary;
    }
    sum.sqrt() * largest
}

/// `Math.cos` as V8 computes it: fdlibm's kernel within a quarter turn, where musl's (libm's)
/// rounds differently in the last place about one time in sixteen; libm's beyond, which every
/// region's latitude stays inside.
// fdlibm's coefficients as it prints them, so they can be checked against its source.
#[allow(clippy::excessive_precision)]
pub(crate) fn js_cos(radians: f64) -> f64 {
    const C1: f64 = 4.166_666_666_666_660_190_37e-2;
    const C2: f64 = -1.388_888_888_887_410_957_49e-3;
    const C3: f64 = 2.480_158_728_947_672_941_78e-5;
    const C4: f64 = -2.755_731_435_139_066_330_35e-7;
    const C5: f64 = 2.087_572_321_298_174_827_90e-9;
    const C6: f64 = -1.135_964_755_778_819_482_65e-11;
    let high = ((radians.to_bits() >> 32) as u32) & 0x7fff_ffff;
    if high > 0x3fe9_21fb {
        return libm::cos(radians);
    }
    if high < 0x3e40_0000 {
        return 1.0;
    }
    let square = radians * radians;
    let tail =
        square * (C1 + square * (C2 + square * (C3 + square * (C4 + square * (C5 + square * C6)))));
    if high < 0x3fd3_3333 {
        return 1.0 - (0.5 * square - square * tail);
    }
    let quarter = if high > 0x3fe9_0000 {
        0.28125
    } else {
        f64::from_bits(u64::from(high - 0x0020_0000) << 32)
    };
    let half = 0.5 * square - quarter;
    (1.0 - quarter) - (half - square * tail)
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
    fn cosine_rounds_as_v8_does() {
        // Node's Math.cos, where libm's differs in the last place.
        for (degrees, v8) in [
            (40.781_767_196_362_004, 0.757_202_950_428_473_9),
            (40.790_248_196_362, 0.757_106_257_580_216_3),
            (40.717_699_196_362_005, 0.757_932_860_798_585_4),
        ] {
            assert_eq!(js_cos(degrees * (std::f64::consts::PI / 180.0)), v8);
        }
    }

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
