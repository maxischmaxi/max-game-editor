use serde::{Deserialize, Serialize};

use crate::Big;

/// How a modifier changes a stat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "reflect", derive(bevy_reflect::Reflect))]
pub enum ModOp {
    /// A flat amount on top of the base.
    #[default]
    Add,
    /// A share of one common factor: 0.1 is +10%, all of them are added up.
    Increase,
    /// A factor of its own: 2 is twice as much, all of them multiply.
    More,
}

/// One change to a stat, what an upgrade or a buff does.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "reflect", derive(bevy_reflect::Reflect))]
#[serde(default)]
pub struct Modifier {
    /// A path like `production/cursor`. A modifier on `production` changes
    /// everything below it too.
    pub stat: String,
    pub op: ModOp,
    pub value: Big,
}

impl Modifier {
    pub fn new(stat: impl Into<String>, op: ModOp, value: impl Into<Big>) -> Modifier {
        Modifier {
            stat: stat.into(),
            op,
            value: value.into(),
        }
    }

    /// Whether the modifier changes `stat`: its own stat or one below it.
    /// Only whole segments count, and an empty name matches nothing.
    pub fn applies_to(&self, stat: &str) -> bool {
        covers(&self.stat, stat)
    }
}

/// Whether the path `stat` is `prefix` or below it.
fn covers(prefix: &str, stat: &str) -> bool {
    if prefix.is_empty() {
        return false;
    }
    match stat.strip_prefix(prefix) {
        Some(rest) => rest.is_empty() || rest.starts_with('/'),
        None => false,
    }
}

/// Modifiers of one stat put together:
/// `(base + add) * (1 + increase) * more`.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "reflect", derive(bevy_reflect::Reflect))]
pub struct Total {
    pub add: Big,
    pub increase: Big,
    pub more: Big,
}

/// Changes nothing.
impl Default for Total {
    fn default() -> Self {
        Total {
            add: Big::ZERO,
            increase: Big::ZERO,
            more: Big::ONE,
        }
    }
}

impl Total {
    /// Takes `modifier` in `level` times, whatever its stat is. Add and
    /// increase count `value * level`, more `value^level`. Level 0 is nothing.
    pub fn stack(&mut self, modifier: &Modifier, level: u64) {
        if level == 0 {
            return;
        }
        match modifier.op {
            ModOp::Add => self.add += modifier.value * Big::from(level),
            ModOp::Increase => self.increase += modifier.value * Big::from(level),
            ModOp::More => self.more *= modifier.value.pow(level as f64),
        }
    }

    /// Puts another total on top of this one.
    pub fn merge(&mut self, other: &Total) {
        self.add += other.add;
        self.increase += other.increase;
        self.more *= other.more;
    }

    /// Whether it leaves every base as it is.
    pub fn is_neutral(&self) -> bool {
        *self == Total::default()
    }

    /// `base` with everything that was stacked.
    pub fn apply(&self, base: Big) -> Big {
        (base + self.add) * (Big::ONE + self.increase) * self.more
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn big(value: f64) -> Big {
        Big::from(value)
    }

    fn modifiers() -> [Modifier; 3] {
        [
            Modifier::new("production", ModOp::Add, 5.0),
            Modifier::new("production/cursor", ModOp::Increase, 0.1),
            Modifier::new("click", ModOp::More, 2.0),
        ]
    }

    #[test]
    fn nothing_stacked_changes_nothing() {
        let total = Total::default();
        assert!(total.is_neutral());
        assert_eq!(total.apply(big(42.0)), big(42.0));
        assert_eq!(total.apply(Big::ZERO), Big::ZERO);
    }

    #[test]
    fn the_three_kinds_combine() {
        let mut total = Total::default();
        total.stack(&Modifier::new("a", ModOp::Add, 5.0), 1);
        total.stack(&Modifier::new("a", ModOp::Add, 5.0), 1);
        total.stack(&Modifier::new("a", ModOp::Increase, 0.5), 1);
        total.stack(&Modifier::new("a", ModOp::Increase, 0.5), 1);
        total.stack(&Modifier::new("a", ModOp::More, 2.0), 1);
        total.stack(&Modifier::new("a", ModOp::More, 3.0), 1);
        assert_eq!(total.add, big(10.0));
        assert_eq!(total.increase, big(1.0));
        assert_eq!(total.more, big(6.0));
        // (10 + 10) * (1 + 1) * 6
        assert_eq!(total.apply(big(10.0)), big(240.0));
        assert!(!total.is_neutral());
    }

    #[test]
    fn levels_repeat_a_modifier() {
        let [add, increase, more] = modifiers();
        let mut total = Total::default();
        total.stack(&add, 3);
        total.stack(&increase, 5);
        total.stack(&more, 10);
        assert_eq!(total.add, big(15.0));
        assert!(total.increase.approx_eq(big(0.5), 1e-12));
        assert!(total.more.approx_eq(big(1024.0), 1e-12));
        let mut none = Total::default();
        for modifier in modifiers() {
            none.stack(&modifier, 0);
        }
        assert!(none.is_neutral());
        // far beyond an f64
        let mut huge = Total::default();
        huge.stack(&more, 10_000);
        assert!(huge.more.exponent() > 3000);
    }

    #[test]
    fn totals_merge() {
        let [add, increase, more] = modifiers();
        let (mut first, mut second, mut both) = Default::default();
        Total::stack(&mut first, &add, 2);
        Total::stack(&mut first, &more, 1);
        Total::stack(&mut second, &increase, 3);
        Total::stack(&mut second, &more, 2);
        for (modifier, level) in [(&add, 2), (&more, 1), (&increase, 3), (&more, 2)] {
            Total::stack(&mut both, modifier, level);
        }
        first.merge(&second);
        assert_eq!(first, both);
    }

    #[test]
    fn a_stat_covers_what_is_below_it() {
        let modifier = Modifier::new("production", ModOp::Add, 1.0);
        assert!(modifier.applies_to("production"));
        assert!(modifier.applies_to("production/cursor"));
        assert!(modifier.applies_to("production/cursor/golden"));
        assert!(!modifier.applies_to("prod"));
        assert!(!modifier.applies_to("productions"));
        assert!(!modifier.applies_to("production2/cursor"));
        assert!(!modifier.applies_to("click"));
        assert!(!modifier.applies_to(""));
        let short = Modifier::new("prod", ModOp::Add, 1.0);
        assert!(!short.applies_to("production"));
        let below = Modifier::new("production/cursor", ModOp::Add, 1.0);
        assert!(!below.applies_to("production"));
        let empty = Modifier::default();
        assert!(!empty.applies_to(""));
        assert!(!empty.applies_to("production"));
    }

    #[test]
    fn modifiers_are_stored_as_text() {
        for modifier in modifiers() {
            let text = ron::to_string(&modifier).unwrap();
            assert_eq!(ron::from_str::<Modifier>(&text).unwrap(), modifier);
            let bytes = postcard::to_stdvec(&modifier).unwrap();
            assert_eq!(postcard::from_bytes::<Modifier>(&bytes).unwrap(), modifier);
        }
        let text = "(stat: \"production/cursor\", op: More, value: \"1.5 K\")";
        let wanted = Modifier::new("production/cursor", ModOp::More, 1500.0);
        assert_eq!(ron::from_str::<Modifier>(text).unwrap(), wanted);
        // what is left out is the default
        let wanted = Modifier::new("click", ModOp::Add, 0.0);
        assert_eq!(
            ron::from_str::<Modifier>("(stat: \"click\")").unwrap(),
            wanted
        );
    }
}
