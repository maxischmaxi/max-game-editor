use std::cmp::Ordering;
use std::fmt;
use std::iter::{Product, Sum};
use std::ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Sub, SubAssign};
use std::sync::LazyLock;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Exact powers of ten an `f64` can hold, from 1e-323 to 1e308.
static TENS: LazyLock<Vec<f64>> = LazyLock::new(|| {
    (-323..=308)
        .map(|power| format!("1e{power}").parse().unwrap())
        .collect()
});

/// `10^power`, for powers between -323 and 308.
pub(crate) fn ten(power: i64) -> f64 {
    TENS[(power + 323) as usize]
}

/// The largest mantissa.
const LIMIT: f64 = 9.999999999999998;
/// Digits an `f64` holds, a number that much smaller adds nothing.
const DIGITS: i64 = 17;

/// A number of the size `mantissa * 10^exponent`, as exact as an `f64` and
/// with room for exponents far beyond it.
///
/// It is never NaN and never infinite: what would be is zero or [`Big::MAX`].
/// Dividing by zero gives zero.
#[derive(Debug, Clone, Copy, Default)]
#[cfg_attr(feature = "reflect", derive(bevy_reflect::Reflect))]
pub struct Big {
    /// Zero, or between 1 and 10 with either sign.
    mantissa: f64,
    exponent: i64,
}

impl Big {
    pub const ZERO: Big = Big {
        mantissa: 0.0,
        exponent: 0,
    };
    pub const ONE: Big = Big {
        mantissa: 1.0,
        exponent: 0,
    };
    pub const TEN: Big = Big {
        mantissa: 1.0,
        exponent: 1,
    };
    /// The largest number there is.
    pub const MAX: Big = Big {
        mantissa: LIMIT,
        exponent: i64::MAX,
    };

    /// `mantissa * 10^exponent`, the mantissa can be of any size.
    pub fn new(mantissa: f64, exponent: i64) -> Big {
        Self::build(mantissa, exponent as i128)
    }

    fn build(mantissa: f64, exponent: i128) -> Big {
        if mantissa.is_nan() || mantissa == 0.0 {
            return Big::ZERO;
        }
        let most = if mantissa > 0.0 { Big::MAX } else { -Big::MAX };
        if mantissa.is_infinite() {
            return most;
        }
        let (mut mantissa, mut exponent) = (mantissa, exponent);
        if !(1.0..10.0).contains(&mantissa.abs()) {
            // lifted out of the range where an f64 loses digits
            if mantissa.abs() < 1e-290 {
                mantissa *= 1e30;
                exponent -= 30;
            }
            let shift = mantissa.abs().log10().floor() as i64;
            match shift.cmp(&0) {
                Ordering::Greater => mantissa /= ten(shift),
                Ordering::Less => mantissa *= ten(-shift),
                Ordering::Equal => {}
            }
            exponent += shift as i128;
            // the logarithm can be off by one at the edges
            if mantissa.abs() >= 10.0 {
                mantissa /= 10.0;
                exponent += 1;
            } else if mantissa.abs() < 1.0 {
                mantissa *= 10.0;
                exponent -= 1;
            }
        }
        if exponent > i64::MAX as i128 {
            return most;
        }
        if exponent < i64::MIN as i128 {
            return Big::ZERO;
        }
        Big {
            mantissa,
            exponent: exponent as i64,
        }
    }

    /// NaN becomes zero, the infinities the largest numbers.
    pub fn from_f64(value: f64) -> Big {
        Self::build(value, 0)
    }

    /// The nearest `f64`: `f64::MAX` for what is too large, zero for what is
    /// too small.
    pub fn to_f64(self) -> f64 {
        let (mantissa, exponent) = (self.mantissa, self.exponent);
        if self.is_zero() || exponent < -324 {
            return 0.0;
        }
        let most = f64::MAX.copysign(mantissa);
        if exponent > 308 {
            return most;
        }
        let value = if exponent >= 0 {
            mantissa * ten(exponent)
        } else if exponent >= -308 {
            mantissa / ten(-exponent)
        } else {
            mantissa / ten(308) / ten(-exponent - 308)
        };
        if value.is_infinite() { most } else { value }
    }

    /// Zero, or between 1 and 10 with either sign.
    pub fn mantissa(self) -> f64 {
        self.mantissa
    }

    pub fn exponent(self) -> i64 {
        self.exponent
    }

    pub fn is_zero(self) -> bool {
        self.mantissa == 0.0
    }

    pub fn is_negative(self) -> bool {
        self.mantissa < 0.0
    }

    pub fn abs(self) -> Big {
        Big {
            mantissa: self.mantissa.abs(),
            exponent: self.exponent,
        }
    }

    /// The power of ten the number is, negative infinity for zero. The sign
    /// is left out.
    pub fn log10(self) -> f64 {
        if self.is_zero() {
            return f64::NEG_INFINITY;
        }
        self.exponent as f64 + self.mantissa.abs().log10()
    }

    /// `10^power`.
    pub fn pow10(power: f64) -> Big {
        if power.is_nan() {
            return Big::ZERO;
        }
        if power >= i64::MAX as f64 {
            return Big::MAX;
        }
        if power <= i64::MIN as f64 {
            return Big::ZERO;
        }
        let whole = power.floor();
        Self::build(10f64.powf(power - whole), whole as i128)
    }

    /// The number to a power. A negative number keeps its sign for odd whole
    /// powers and loses it for every other.
    pub fn pow(self, power: f64) -> Big {
        if power.is_nan() {
            return Big::ZERO;
        }
        if power == 0.0 {
            return Big::ONE;
        }
        if self.is_zero() {
            return Big::ZERO;
        }
        let whole = power.fract() == 0.0;
        // small whole powers are multiplied out, that keeps them exact
        if whole && power.abs() <= 64.0 {
            let (mut result, mut factor, mut left) = (Big::ONE, self, power.abs() as u32);
            while left > 0 {
                if left & 1 == 1 {
                    result *= factor;
                }
                factor *= factor;
                left >>= 1;
            }
            return if power < 0.0 {
                Big::ONE / result
            } else {
                result
            };
        }
        let result = Self::pow10(power * self.log10());
        let odd = whole && (power % 2.0).abs() == 1.0;
        if self.is_negative() && odd {
            -result
        } else {
            result
        }
    }

    /// Zero for negative numbers.
    pub fn sqrt(self) -> Big {
        if self.is_negative() || self.is_zero() {
            return Big::ZERO;
        }
        if self.exponent % 2 == 0 {
            Big::new(self.mantissa.sqrt(), self.exponent / 2)
        } else {
            Big::new((self.mantissa * 10.0).sqrt(), (self.exponent - 1) / 2)
        }
    }

    pub fn floor(self) -> Big {
        self.whole(f64::floor, if self.is_negative() { -1.0 } else { 0.0 })
    }

    pub fn ceil(self) -> Big {
        self.whole(f64::ceil, if self.is_negative() { 0.0 } else { 1.0 })
    }

    pub fn round(self) -> Big {
        let half = self.exponent == -1 && self.mantissa.abs() >= 5.0;
        self.whole(f64::round, if half { self.mantissa.signum() } else { 0.0 })
    }

    /// Cuts the digits behind the point with `cut`. `small` is the result
    /// for numbers below one.
    fn whole(self, cut: fn(f64) -> f64, small: f64) -> Big {
        if self.is_zero() || self.exponent >= DIGITS - 1 {
            self
        } else if self.exponent < 0 {
            Big::from_f64(small)
        } else {
            Big::from_f64(cut(self.to_f64()))
        }
    }

    /// `self / other` between 0 and 1, for progress bars. Zero when `other`
    /// is zero.
    pub fn ratio(self, other: Big) -> f64 {
        (self / other).to_f64().clamp(0.0, 1.0)
    }

    /// Whether the numbers differ by no more than `relative` of the larger.
    pub fn approx_eq(self, other: Big, relative: f64) -> bool {
        let size = self.abs().max(other.abs());
        (self - other).abs() <= size * relative
    }

    /// Every digit, the way it is stored in text files.
    pub fn exact(self) -> String {
        if self.is_zero() {
            return "0".to_owned();
        }
        format!("{}e{}", self.mantissa, self.exponent)
    }

    fn sign(self) -> i8 {
        if self.is_zero() {
            0
        } else if self.is_negative() {
            -1
        } else {
            1
        }
    }
}

impl PartialEq for Big {
    fn eq(&self, other: &Big) -> bool {
        self.mantissa == other.mantissa && self.exponent == other.exponent
    }
}

impl Eq for Big {}

impl Ord for Big {
    fn cmp(&self, other: &Big) -> Ordering {
        let sign = self.sign();
        if sign != other.sign() || sign == 0 {
            return sign.cmp(&other.sign());
        }
        let size = (self.exponent.cmp(&other.exponent))
            .then(self.mantissa.abs().total_cmp(&other.mantissa.abs()));
        if sign < 0 { size.reverse() } else { size }
    }
}

impl PartialOrd for Big {
    fn partial_cmp(&self, other: &Big) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Neg for Big {
    type Output = Big;

    fn neg(self) -> Big {
        if self.is_zero() {
            return Big::ZERO;
        }
        Big {
            mantissa: -self.mantissa,
            exponent: self.exponent,
        }
    }
}

impl Add for Big {
    type Output = Big;

    fn add(self, other: Big) -> Big {
        if self.is_zero() {
            return other;
        }
        if other.is_zero() {
            return self;
        }
        let (large, small) = match self.exponent >= other.exponent {
            true => (self, other),
            false => (other, self),
        };
        // the wide type keeps the gap of the far ends from overflowing
        let gap = large.exponent as i128 - small.exponent as i128;
        if gap > DIGITS as i128 {
            return large;
        }
        let mantissa = large.mantissa + small.mantissa / ten(gap as i64);
        Big::new(mantissa, large.exponent)
    }
}

impl Sub for Big {
    type Output = Big;

    fn sub(self, other: Big) -> Big {
        self + -other
    }
}

impl Mul for Big {
    type Output = Big;

    fn mul(self, other: Big) -> Big {
        let exponent = self.exponent as i128 + other.exponent as i128;
        Big::build(self.mantissa * other.mantissa, exponent)
    }
}

impl Div for Big {
    type Output = Big;

    /// Dividing by zero gives zero.
    fn div(self, other: Big) -> Big {
        if other.is_zero() {
            return Big::ZERO;
        }
        let exponent = self.exponent as i128 - other.exponent as i128;
        Big::build(self.mantissa / other.mantissa, exponent)
    }
}

impl Add<f64> for Big {
    type Output = Big;

    fn add(self, other: f64) -> Big {
        self + Big::from_f64(other)
    }
}

impl Mul<f64> for Big {
    type Output = Big;

    fn mul(self, other: f64) -> Big {
        self * Big::from_f64(other)
    }
}

impl Div<f64> for Big {
    type Output = Big;

    fn div(self, other: f64) -> Big {
        self / Big::from_f64(other)
    }
}

impl Sub<f64> for Big {
    type Output = Big;

    fn sub(self, other: f64) -> Big {
        self - Big::from_f64(other)
    }
}

impl AddAssign<f64> for Big {
    fn add_assign(&mut self, other: f64) {
        *self = *self + other;
    }
}

impl SubAssign<f64> for Big {
    fn sub_assign(&mut self, other: f64) {
        *self = *self - other;
    }
}

impl MulAssign<f64> for Big {
    fn mul_assign(&mut self, other: f64) {
        *self = *self * other;
    }
}

impl DivAssign<f64> for Big {
    fn div_assign(&mut self, other: f64) {
        *self = *self / other;
    }
}

impl AddAssign for Big {
    fn add_assign(&mut self, other: Big) {
        *self = *self + other;
    }
}

impl SubAssign for Big {
    fn sub_assign(&mut self, other: Big) {
        *self = *self - other;
    }
}

impl MulAssign for Big {
    fn mul_assign(&mut self, other: Big) {
        *self = *self * other;
    }
}

impl DivAssign for Big {
    fn div_assign(&mut self, other: Big) {
        *self = *self / other;
    }
}

impl Sum for Big {
    fn sum<I: Iterator<Item = Big>>(numbers: I) -> Big {
        numbers.fold(Big::ZERO, Add::add)
    }
}

impl Product for Big {
    fn product<I: Iterator<Item = Big>>(numbers: I) -> Big {
        numbers.fold(Big::ONE, Mul::mul)
    }
}

impl From<f64> for Big {
    fn from(value: f64) -> Big {
        Big::from_f64(value)
    }
}

impl From<f32> for Big {
    fn from(value: f32) -> Big {
        Big::from_f64(value as f64)
    }
}

impl From<i64> for Big {
    fn from(value: i64) -> Big {
        Big::from_f64(value as f64)
    }
}

impl From<u64> for Big {
    fn from(value: u64) -> Big {
        Big::from_f64(value as f64)
    }
}

impl From<i32> for Big {
    fn from(value: i32) -> Big {
        Big::from_f64(value as f64)
    }
}

impl From<u32> for Big {
    fn from(value: u32) -> Big {
        Big::from_f64(value as f64)
    }
}

/// Text files hold the number as a string like `"1.5e308"`, binary ones the
/// mantissa and the exponent.
impl Serialize for Big {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            serializer.serialize_str(&self.exact())
        } else {
            (self.mantissa, self.exponent).serialize(serializer)
        }
    }
}

impl<'de> Deserialize<'de> for Big {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Big, D::Error> {
        if deserializer.is_human_readable() {
            deserializer.deserialize_any(Written)
        } else {
            let (mantissa, exponent) = <(f64, i64)>::deserialize(deserializer)?;
            Ok(Big::new(mantissa, exponent))
        }
    }
}

/// Reads a number from text, written as a string or as a plain number.
struct Written;

impl Visitor<'_> for Written {
    type Value = Big;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a number or a string like \"1.5e308\"")
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Big, E> {
        text.parse().map_err(E::custom)
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Big, E> {
        Ok(Big::from_f64(value))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Big, E> {
        Ok(Big::from(value))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Big, E> {
        Ok(Big::from(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn big(value: f64) -> Big {
        Big::from(value)
    }

    #[test]
    fn numbers_are_normalised() {
        for (mantissa, exponent, wanted) in [
            (1500.0, 0, (1.5, 3)),
            (0.25, 0, (2.5, -1)),
            (-42.0, 10, (-4.2, 11)),
            (10.0, 0, (1.0, 1)),
            (0.3, 0, (3.0, -1)),
            (1e-300, 0, (1.0, -300)),
        ] {
            let number = Big::new(mantissa, exponent);
            assert!((number.mantissa() - wanted.0).abs() < 1e-9, "{number:?}");
            assert_eq!(number.exponent(), wanted.1, "{number:?}");
            assert!((1.0..10.0).contains(&number.mantissa().abs()));
        }
        assert_eq!(big(1e6), Big::new(1.0, 6));
        assert_eq!(big(123.0).to_f64(), 123.0);
        assert_eq!(big(0.3).to_f64(), 0.3);
    }

    #[test]
    fn zero_stays_zero() {
        assert_eq!(Big::new(0.0, 500), Big::ZERO);
        assert_eq!(Big::new(-0.0, 3), Big::ZERO);
        assert_eq!(-Big::ZERO, Big::ZERO);
        assert_eq!(Big::ZERO * big(1e300), Big::ZERO);
        assert_eq!(Big::ZERO + big(2.0), big(2.0));
        assert_eq!(Big::default(), Big::ZERO);
        assert!(Big::ZERO.is_zero() && !Big::ZERO.is_negative());
    }

    #[test]
    fn nan_becomes_zero() {
        assert_eq!(big(f64::NAN), Big::ZERO);
        assert_eq!(big(f64::INFINITY), Big::MAX);
        assert_eq!(big(f64::NEG_INFINITY), -Big::MAX);
        assert_eq!(Big::pow10(f64::NAN), Big::ZERO);
        assert_eq!(big(2.0).pow(f64::NAN), Big::ZERO);
    }

    #[test]
    fn adding_a_tiny_number_changes_nothing() {
        let large = Big::new(1.0, 400);
        assert_eq!(large + big(1.0), large);
        assert_eq!(big(1.0) + large, large);
        assert_eq!(large - big(1e300), large);
        assert_eq!(Big::MAX + Big::new(1.0, i64::MIN), Big::MAX);
        assert!((big(1e20) + big(1e19)).approx_eq(big(1.1e20), 1e-12));
    }

    #[test]
    fn subtraction_can_cross_zero() {
        assert_eq!(big(5.0) - big(8.0), big(-3.0));
        assert_eq!(big(5.0) - big(5.0), Big::ZERO);
        assert!((Big::new(1.0, 400) - Big::new(3.0, 400)).is_negative());
        assert_eq!(big(1000.0) - big(1.0), big(999.0));
    }

    #[test]
    fn multiplication_adds_exponents() {
        let product = big(1.5e300) * big(1e300);
        assert_eq!(product.exponent(), 600);
        assert!((product.mantissa() - 1.5).abs() < 1e-12);
        let quotient = product / big(1e300) / big(1e300);
        assert!(quotient.approx_eq(big(1.5), 1e-12));
        for (a, b) in [(3.5, 7.25), (-2.0, 1e10), (1e-5, 123.0), (9.99, 9.99)] {
            assert!((big(a) * big(b)).approx_eq(big(a * b), 1e-12));
            assert!((big(a) / big(b)).approx_eq(big(a / b), 1e-12));
            assert!((big(a) + big(b)).approx_eq(big(a + b), 1e-12));
            assert!((big(a) - big(b)).approx_eq(big(a - b), 1e-12));
        }
        assert_eq!(big(2.0) * 4.0, big(8.0));
        assert_eq!(big(8.0) / 4.0, big(2.0));
        assert_eq!(big(8.0) + 4.0, big(12.0));
        let numbers = [big(1.0), big(2.0), big(3.0)];
        assert_eq!(numbers.iter().copied().sum::<Big>(), big(6.0));
        assert_eq!(numbers.iter().copied().product::<Big>(), big(6.0));
    }

    #[test]
    fn division_by_zero_is_zero() {
        assert_eq!(big(5.0) / Big::ZERO, Big::ZERO);
        assert_eq!(Big::ZERO / Big::ZERO, Big::ZERO);
        assert_eq!(big(5.0).ratio(Big::ZERO), 0.0);
        assert_eq!(big(5.0).ratio(big(10.0)), 0.5);
        assert_eq!(big(50.0).ratio(big(10.0)), 1.0);
    }

    #[test]
    fn ordering_matches_f64_for_small_numbers() {
        let values = [
            -1e12, -150.0, -1.5, -1.0, -0.5, -1e-9, 0.0, 1e-9, 0.5, 1.0, 1.5, 9.99, 10.0, 150.0,
            1e12,
        ];
        for a in values {
            for b in values {
                assert_eq!(big(a).cmp(&big(b)), a.total_cmp(&b), "{a} against {b}");
                assert_eq!(big(a) == big(b), a == b);
            }
        }
        assert_eq!(big(3.0).max(big(7.0)), big(7.0));
        assert_eq!(big(3.0).clamp(big(4.0), big(7.0)), big(4.0));
    }

    #[test]
    fn numbers_beyond_f64_compare() {
        let (small, large) = (Big::new(9.0, 999), Big::new(1.0, 1000));
        assert!(small < large);
        assert!(-large < -small);
        assert!(-large < Big::ZERO && Big::ZERO < small);
        assert!(Big::new(1.0, -1000) > Big::ZERO);
        assert!(Big::new(-1.0, -1000) < Big::ZERO);
        assert!(Big::MAX > large);
    }

    #[test]
    fn the_exponent_saturates() {
        assert_eq!(Big::MAX * big(100.0), Big::MAX);
        assert_eq!(-Big::MAX * big(100.0), -Big::MAX);
        assert_eq!(Big::new(1.0, i64::MIN) / big(100.0), Big::ZERO);
        assert_eq!(Big::new(1.0, i64::MAX) * Big::new(1.0, i64::MAX), Big::MAX);
        assert_eq!(Big::pow10(1e300), Big::MAX);
        assert_eq!(Big::pow10(-1e300), Big::ZERO);
    }

    #[test]
    fn sqrt_of_odd_exponents() {
        assert!(big(9.0).sqrt().approx_eq(big(3.0), 1e-12));
        assert!(big(1e5).sqrt().approx_eq(big(1e5f64.sqrt()), 1e-12));
        assert!(big(1e-5).sqrt().approx_eq(big(1e-5f64.sqrt()), 1e-12));
        assert!(big(4e-6).sqrt().approx_eq(big(2e-3), 1e-12));
        assert_eq!(Big::new(1.0, 1000).sqrt(), Big::new(1.0, 500));
        assert!(
            Big::new(1.0, 1001)
                .sqrt()
                .approx_eq(Big::new(10f64.sqrt(), 500), 1e-12)
        );
        assert_eq!(big(-4.0).sqrt(), Big::ZERO);
    }

    #[test]
    fn plain_numbers_mix_in() {
        let mut money = big(10.0);
        money += 2.5;
        money -= 0.5;
        money *= 4.0;
        money /= 2.0;
        assert_eq!(money, big(24.0));
        assert_eq!(money - 4.0, big(20.0));
    }

    #[test]
    fn pow_matches_repeated_multiplication() {
        assert!(big(2.0).pow(10.0).approx_eq(big(1024.0), 1e-12));
        assert_eq!(big(-2.0).pow(3.0), big(-8.0));
        assert_eq!(big(-2.0).pow(2.0), big(4.0));
        assert_eq!(big(7.0).pow(0.0), Big::ONE);
        assert_eq!(Big::ZERO.pow(3.0), Big::ZERO);
        assert!(big(2.0).pow(-2.0).approx_eq(big(0.25), 1e-12));
        let mut product = Big::ONE;
        for _ in 0..500 {
            product *= big(1.15);
        }
        assert!(big(1.15).pow(500.0).approx_eq(product, 1e-9));
        assert!(big(2.0).pow(0.5).approx_eq(big(2f64.sqrt()), 1e-12));
        assert!(Big::pow10(2.5).approx_eq(big(10f64.powf(2.5)), 1e-12));
        assert_eq!(big(10.0).pow(1000.0).exponent(), 1000);
        assert!((big(1e6).log10() - 6.0).abs() < 1e-12);
        assert_eq!(Big::ZERO.log10(), f64::NEG_INFINITY);
    }

    #[test]
    fn rounding_cuts_the_digits() {
        assert_eq!(big(2.7).floor(), big(2.0));
        assert_eq!(big(2.2).ceil(), big(3.0));
        assert_eq!(big(2.5).round(), big(3.0));
        assert_eq!(big(-2.7).floor(), big(-3.0));
        assert_eq!(big(-2.7).ceil(), big(-2.0));
        assert_eq!(big(0.4).floor(), Big::ZERO);
        assert_eq!(big(0.4).ceil(), Big::ONE);
        assert_eq!(big(-0.4).floor(), big(-1.0));
        assert_eq!(big(-0.4).ceil(), Big::ZERO);
        assert_eq!(big(0.4).round(), Big::ZERO);
        assert_eq!(big(0.6).round(), Big::ONE);
        assert_eq!(big(-0.6).round(), big(-1.0));
        assert_eq!(big(0.04).round(), Big::ZERO);
        let large = Big::new(1.234, 50);
        assert_eq!(large.floor(), large);
    }

    #[test]
    fn to_f64_saturates() {
        assert_eq!(Big::new(1.0, 400).to_f64(), f64::MAX);
        assert_eq!(Big::new(-1.0, 400).to_f64(), -f64::MAX);
        assert_eq!(Big::new(5.0, 308).to_f64(), f64::MAX);
        assert_eq!(Big::new(1.0, -400).to_f64(), 0.0);
        assert_eq!(Big::new(1.5, 308).to_f64(), 1.5e308);
        assert_eq!(Big::new(1.0, -310).to_f64(), 1e-310);
        assert_eq!(big(f64::MAX).to_f64(), f64::MAX);
    }

    #[test]
    fn ron_stores_a_string() {
        let number = Big::new(1.5, 308);
        assert_eq!(ron::to_string(&number).unwrap(), "\"1.5e308\"");
        assert_eq!(ron::from_str::<Big>("\"1.5e308\"").unwrap(), number);
        assert_eq!(ron::from_str::<Big>("\"1.5 K\"").unwrap(), big(1500.0));
        // written by hand
        assert_eq!(ron::from_str::<Big>("2.5").unwrap(), big(2.5));
        assert_eq!(ron::from_str::<Big>("3").unwrap(), big(3.0));
        assert!(ron::from_str::<Big>("\"many\"").is_err());
    }

    #[test]
    fn postcard_round_trips() {
        for number in [Big::ZERO, big(-0.1), Big::new(7.25, 5000), Big::MAX] {
            let bytes = postcard::to_stdvec(&number).unwrap();
            assert_eq!(postcard::from_bytes::<Big>(&bytes).unwrap(), number);
        }
    }

    #[test]
    fn json_round_trips() {
        for number in [
            Big::ZERO,
            big(-0.1),
            big(1.0 / 3.0),
            Big::new(7.25, 5000),
            -Big::MAX,
        ] {
            let text = serde_json::to_string(&number).unwrap();
            assert!(text.starts_with('"'), "{text}");
            assert_eq!(serde_json::from_str::<Big>(&text).unwrap(), number);
        }
        assert_eq!(serde_json::from_str::<Big>("12").unwrap(), big(12.0));
    }
}
