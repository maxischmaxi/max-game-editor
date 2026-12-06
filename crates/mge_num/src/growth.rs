use serde::{Deserialize, Serialize};

use crate::Big;

/// More than this is never bought at once.
const MOST: u64 = u64::MAX / 2;
/// Up to this many values are added one by one.
const LOOP: u64 = 1000;

/// Always zero, so a struct with a growth can derive its default.
impl Default for Growth {
    fn default() -> Self {
        Growth::Constant { value: Big::ZERO }
    }
}

/// How a price or a production grows with the level.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "reflect", derive(bevy_reflect::Reflect))]
pub enum Growth {
    /// Always `value`.
    Constant { value: Big },
    /// `base + step * level`
    Linear { base: Big, step: Big },
    /// `base * rate^level`, the usual price curve with a rate like 1.15.
    Exponential { base: Big, rate: f64 },
    /// `base * (level + 1)^power`
    Polynomial { base: Big, power: f64 },
}

impl Growth {
    /// The value at `level`, 0 is the first purchase.
    pub fn at(&self, level: u64) -> Big {
        match *self {
            Growth::Constant { value } => value,
            Growth::Linear { base, step } => base + step * Big::from(level),
            Growth::Exponential { base, rate } => base * Big::from(rate).pow(level as f64),
            Growth::Polynomial { base, power } => base * Big::from(level).add(1.0).pow(power),
        }
    }

    /// The values of `count` levels from `level` on added up, the price of
    /// buying that many at once. Above a thousand a polynomial is estimated.
    pub fn sum(&self, level: u64, count: u64) -> Big {
        let count = count.min(MOST);
        match count {
            0 => return Big::ZERO,
            1 => return self.at(level),
            _ => {}
        }
        let (start, many) = (Big::from(level), Big::from(count));
        match *self {
            Growth::Constant { value } => value * many,
            Growth::Linear { base, step } => {
                // the steps of the levels are an arithmetic series
                let steps = many * start + many * (many - Big::ONE) / 2.0;
                base * many + step * steps
            }
            Growth::Exponential { base, rate: 1.0 } => base * many,
            Growth::Exponential { base, rate } => {
                let rate = Big::from(rate);
                let first = base * rate.pow(level as f64);
                first * (rate.pow(count as f64) - Big::ONE) / (rate - Big::ONE)
            }
            Growth::Polynomial { .. } if count <= LOOP => {
                (level..level + count).map(|level| self.at(level)).sum()
            }
            Growth::Polynomial { base, power } => {
                // the area below the curve, shifted by half a level
                let power = power + 1.0;
                let from = (start + 0.5).pow(power);
                let to = (start + many + 0.5).pow(power);
                base * (to - from) / power
            }
        }
    }

    /// How many levels from `level` on `budget` pays for, and what they cost
    /// together. Never more than the budget.
    pub fn affordable(&self, level: u64, budget: Big) -> (u64, Big) {
        let fits = |count: u64| self.sum(level, count) <= budget;
        if budget.is_negative() || !fits(1) {
            return (0, Big::ZERO);
        }
        if matches!(self, Growth::Constant { value } if value.is_zero()) {
            return (u64::MAX, Big::ZERO);
        }
        // doubled until it is too much, then halved in between
        let (mut low, mut high) = (1, 2);
        while fits(high) {
            if high == MOST {
                return (MOST, self.sum(level, MOST));
            }
            low = high;
            high = high.saturating_mul(2).min(MOST);
        }
        while high - low > 1 {
            let middle = low + (high - low) / 2;
            match fits(middle) {
                true => low = middle,
                false => high = middle,
            }
        }
        (low, self.sum(level, low))
    }
}

/// Lets the sums above read from left to right.
trait Plus {
    fn add(self, other: f64) -> Big;
}

impl Plus for Big {
    fn add(self, other: f64) -> Big {
        self + other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn big(value: f64) -> Big {
        Big::from(value)
    }

    fn curves() -> [Growth; 5] {
        [
            Growth::Constant { value: big(25.0) },
            Growth::Linear {
                base: big(10.0),
                step: big(2.5),
            },
            Growth::Exponential {
                base: big(10.0),
                rate: 1.15,
            },
            Growth::Exponential {
                base: big(3.0),
                rate: 1.0,
            },
            Growth::Polynomial {
                base: big(4.0),
                power: 2.0,
            },
        ]
    }

    fn added(growth: &Growth, level: u64, count: u64) -> Big {
        (level..level + count).map(|level| growth.at(level)).sum()
    }

    #[test]
    fn values_follow_the_curve() {
        let [constant, linear, exponential, _, polynomial] = curves();
        assert_eq!(constant.at(7), big(25.0));
        assert_eq!(linear.at(4), big(20.0));
        assert_eq!(exponential.at(0), big(10.0));
        assert!(exponential.at(2).approx_eq(big(13.225), 1e-12));
        assert_eq!(polynomial.at(2), big(36.0));
        // far beyond an f64
        assert!(exponential.at(10_000).exponent() > 600);
    }

    #[test]
    fn exponential_sum_matches_the_loop() {
        for growth in curves() {
            for (level, count) in [(0, 1), (0, 2), (3, 25), (40, 300), (1000, 1000)] {
                let sum = growth.sum(level, count);
                let wanted = added(&growth, level, count);
                assert!(sum.approx_eq(wanted, 1e-9), "{growth:?} {level} {count}");
            }
            assert_eq!(growth.sum(5, 0), Big::ZERO);
        }
    }

    #[test]
    fn a_long_polynomial_is_estimated() {
        let growth = curves()[4];
        let wanted: Big = (0..3).map(|part| growth.sum(10 + part * 1000, 1000)).sum();
        assert!(growth.sum(10, 3000).approx_eq(wanted, 1e-6));
    }

    #[test]
    fn affordable_never_exceeds_the_budget() {
        for growth in curves() {
            for level in [0, 1, 7, 50, 400] {
                for power in -1..40 {
                    for factor in [1.0, 2.5, 9.99] {
                        let budget = Big::new(factor, power);
                        let (count, price) = growth.affordable(level, budget);
                        assert!(price <= budget, "{growth:?} {level} {budget:?}");
                        assert_eq!(price, growth.sum(level, count));
                    }
                }
            }
        }
    }

    #[test]
    fn affordable_takes_everything_it_can() {
        for growth in curves() {
            for level in [0, 3, 120] {
                for power in 0..30 {
                    let budget = Big::new(4.2, power);
                    let (count, _) = growth.affordable(level, budget);
                    if count == MOST {
                        continue;
                    }
                    assert!(
                        growth.sum(level, count + 1) > budget,
                        "{growth:?} {budget:?}"
                    );
                }
            }
        }
        let [_, _, exponential, ..] = curves();
        // exactly the money of the first one buys it
        assert_eq!(exponential.affordable(0, big(10.0)), (1, big(10.0)));
        assert_eq!(exponential.affordable(0, big(9.99)), (0, Big::ZERO));
        assert_eq!(exponential.affordable(0, big(-1.0)), (0, Big::ZERO));
        assert_eq!(exponential.affordable(0, big(100.0)).0, 6);
        let free = Growth::Constant { value: Big::ZERO };
        assert_eq!(free.affordable(0, big(1.0)), (u64::MAX, Big::ZERO));
        // a budget nothing uses up ends at the limit instead of looping
        let cheap = Growth::Constant { value: big(1.0) };
        assert_eq!(cheap.affordable(0, Big::MAX).0, MOST);
    }

    #[test]
    fn a_rate_of_one_is_linear() {
        let growth = curves()[3];
        assert_eq!(growth.at(900), big(3.0));
        assert_eq!(growth.sum(7, 10), big(30.0));
        assert_eq!(growth.affordable(7, big(31.0)), (10, big(30.0)));
    }

    #[test]
    fn curves_are_stored_as_text() {
        for growth in curves() {
            let text = ron::to_string(&growth).unwrap();
            assert_eq!(ron::from_str::<Growth>(&text).unwrap(), growth);
            let bytes = postcard::to_stdvec(&growth).unwrap();
            assert_eq!(postcard::from_bytes::<Growth>(&bytes).unwrap(), growth);
        }
        let text = "Exponential(base: \"1.5 K\", rate: 1.07)";
        let wanted = Growth::Exponential {
            base: big(1500.0),
            rate: 1.07,
        };
        assert_eq!(ron::from_str::<Growth>(text).unwrap(), wanted);
    }
}
