# 06 – Big numbers (`mge_num`)

## Goal

Incremental games exceed `f64` (max ≈ 1.8e308) and need numbers shown as "1.23 M",
"4.5 Qa" or "1.23e45". A small crate provides the number type, formatting, parsing and
the standard cost/production math, usable by the game, the runtime, tables (07), UI (08)
and saves (10).

## Scope

- New crate `crates/mge_num`: `Big`, `Notation`, `Growth`.
- No Bevy dependency (optional `bevy_reflect` feature for use in components).

Not in scope: tetration-scale numbers (break_eternity style layers), arbitrary precision,
complex formulas/expressions parsed from text.

## Current state

Nothing exists. The crates.io options (`break_infinity` 0.4.0, `break-eternity` 0.2.0)
are unmaintained since 2024; the type is small enough to own.

## Decisions

- Representation: `mantissa: f64` with `1 <= |m| < 10` (or 0) and `exponent: i64`.
  Range ≈ 1e±9.2e18, precision of an `f64` (15–16 digits). Enough for any incremental
  game that does not need tetration.
- `Big` is `Copy`, total-ordered by our own `cmp`, never NaN: every operation that would
  produce NaN or infinity returns a defined result (see table) so game state can not be
  poisoned.
- Serialised as a **string** `"1.5e308"` in human-readable formats (RON, JSON) and as
  `(f64, i64)` in binary formats, via a manual `Serialize`/`Deserialize` using
  `serializer.is_human_readable()`.

## Crate layout

```
crates/mge_num/
  Cargo.toml        deps: serde (workspace); optional bevy_reflect; dev: serde_json, ron, postcard
  src/lib.rs        pub use
  src/big.rs        Big + arithmetic
  src/format.rs     Notation, formatting, parsing
  src/growth.rs     Growth + bulk math
```

`[features] reflect = ["dep:bevy_reflect"]` → `#[cfg_attr(feature = "reflect", derive(Reflect))]`
on `Big`, `Growth`, `Notation`. `mge_runtime` enables it.

## `Big`

```rust
#[derive(Debug, Clone, Copy, Default)]
pub struct Big { mantissa: f64, exponent: i64 }

impl Big {
    pub const ZERO: Big; pub const ONE: Big; pub const TEN: Big;
    pub const MAX: Big;                         // 9.999..e(i64::MAX)

    pub fn new(mantissa: f64, exponent: i64) -> Big;   // normalises
    pub fn from_f64(value: f64) -> Big;                // NaN → ZERO, ±inf → ±MAX
    pub fn to_f64(self) -> f64;                        // saturates to ±f64::MAX, tiny → 0.0
    pub fn mantissa(self) -> f64; pub fn exponent(self) -> i64;

    pub fn is_zero(self) -> bool; pub fn is_negative(self) -> bool;
    pub fn abs(self) -> Big; pub fn neg(self) -> Big;
    pub fn log10(self) -> f64;                         // exponent + log10(|m|); ZERO → f64::NEG_INFINITY
    pub fn pow10(power: f64) -> Big;                   // 10^power for any finite f64
    pub fn pow(self, power: f64) -> Big;               // pow10(power * log10(self)), base must be >= 0
    pub fn sqrt(self) -> Big;
    pub fn floor(self) -> Big; pub fn ceil(self) -> Big; pub fn round(self) -> Big;
    pub fn min(self, other: Big) -> Big; pub fn max(self, other: Big) -> Big;
    pub fn clamp(self, low: Big, high: Big) -> Big;
    /// self / other as f64 in 0..=1, for progress bars. other == 0 → 0.
    pub fn ratio(self, other: Big) -> f64;
}

impl Add, Sub, Mul, Div, Neg, AddAssign, SubAssign, MulAssign, DivAssign for Big
impl Add<f64>, Mul<f64>, Div<f64> for Big            // convenience
impl PartialEq, Eq, PartialOrd, Ord for Big
impl From<f64>, From<f32>, From<i64>, From<u64>, From<i32>, From<u32> for Big
impl Sum for Big, Product for Big
impl Display for Big            // Notation::Mixed, 2 decimals
impl FromStr for Big
impl Serialize, Deserialize for Big
```

### Algorithms

- `normalise(m, e)`: `m == 0 || !m.is_finite()` → ZERO (or ±MAX for infinities).
  Otherwise `shift = m.abs().log10().floor() as i64`; `m /= 10f64.powi(shift)`,
  `e += shift`; fix rounding edges (`|m| >= 10` → `/10, e+1`; `|m| < 1` → `*10, e-1`).
  Use a lookup table of powers of ten for `shift` in −323..=308 for exact scaling.
  Exponent overflow saturates to `MAX` / underflow to `ZERO`.
- `add(a, b)`: if either is zero return the other. Let `big`/`small` by exponent.
  `gap = big.e - small.e`; `gap > 17` → return `big`. Else
  `new(big.m + small.m / 10^gap, big.e)`.
- `sub` = `add(a, -b)`. `mul` = `new(a.m * b.m, a.e + b.e)` (saturating add).
  `div`: `b == 0` → `ZERO` (defined, not NaN; document it). Else `new(a.m / b.m, a.e - b.e)`.
- `cmp`: both zero → Equal; compare signs; for same sign compare exponent, then mantissa;
  invert for negatives. Zero is smaller than any positive number regardless of exponent.
- `pow10(p)`: `e = p.floor()`, `m = 10^(p - e)` → `new(m, e as i64)`; `p` beyond i64 → MAX/ZERO.
- `pow(x)`: zero base → ZERO (ONE when `x == 0`); negative base → treat as `abs` and
  restore the sign only for odd integer `x`; else `pow10(x * log10)`.
- `sqrt`: negative → ZERO. Even exponent: `new(m.sqrt(), e / 2)`; odd:
  `new((m * 10.0).sqrt(), (e - 1) / 2)` (use `div_euclid` for negative exponents).
- `floor/ceil/round`: `e >= 16` → unchanged; `e < 0` → 0 / ±1 as appropriate; else go
  through `to_f64()`.
- `PartialEq` compares normalised fields exactly; provide
  `pub fn approx_eq(self, other, relative: f64) -> bool` for tests.

## Formatting

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Notation {
    /// 1.23 M, 4.56 Qa … then scientific above the last suffix.
    #[default] Mixed,
    /// 1.23e6
    Scientific,
    /// 1.23e6 with exponents in steps of three: 12.3e6
    Engineering,
    /// Suffixes from letters: 1.23 aa, 1.23 ab …
    Letters,
}

pub struct Format { pub notation: Notation, pub decimals: u8, /* below this, plain digits */ pub plain_below: f64 }
impl Default for Format   // Mixed, 2 decimals, plain_below 1000.0

impl Big {
    pub fn format(self, format: &Format) -> String;
    pub fn short(self) -> String;        // default format
}
```

Rules:

- `|x| < plain_below`: plain number; integers without decimals ("12"), others with up to
  `decimals` digits and trailing zeros trimmed ("0.5", "12.25").
- Mixed: group = `exponent.div_euclid(3)`; shown mantissa = `m * 10^(exponent mod 3)`
  with `decimals` digits **truncated, not rounded** (so a player never sees "1.00 M"
  while unable to afford a 1 M upgrade); suffix from the table; a space between number
  and suffix. Groups beyond the table → Scientific.
- Suffix table (group index → suffix), standard short scale:
  1 K, 2 M, 3 B, 4 T, 5 Qa, 6 Qi, 7 Sx, 8 Sp, 9 Oc, 10 No, 11 Dc, then for groups
  12..=101 composed as `unit + ten` where the group's illion index `n = group - 1`,
  `units = ["", "U", "D", "T", "Qa", "Qi", "Sx", "Sp", "Oc", "No"][n % 10]` and
  `tens = ["", "Dc", "Vg", "Tg", "Qd", "Qq", "Sg", "St", "Og", "Ng"][n / 10]`
  (1e36 = "UDc", 1e63 = "Vg", 1e93 = "Tg"); group 101 (1e303) = "Ce". Above → Scientific.
  Keep the table in one `const` array pair so a game can read it, and expose
  `pub fn suffix(group: u32) -> Option<String>`.
- Scientific: `"{m:.decimals}e{exponent}"`, mantissa truncated; negative exponents
  as `e-5`.
- Letters: group 1 = "a"? No – use two letters from the start to avoid clashing with
  K/M: group 1 → "aa", 2 → "ab", … 26 → "az", 27 → "ba" …; three letters after "zz".
- Negative numbers: leading "-". Zero: "0".
- Parsing (`FromStr`): accepts plain floats ("1500", "0.5"), scientific ("1.5e308",
  "2E-4", "1e1000"), and mixed with any suffix from the table, with or without the space
  ("1.5M", "1.5 Qa"), case-sensitive. Errors: `ParseBigError` (thiserror not needed, a
  unit struct with `Display`).
- Also provide time formatting used by offline progress and UI:
  `pub fn duration(seconds: f64) -> String` → "45s", "3m 20s", "5h 12m", "2d 4h"
  (two largest units, floor).

## Growth

Costs and production of generators and upgrades as data instead of code.

```rust
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Growth {
    /// Always `value`.
    Constant { value: Big },
    /// base + step * level
    Linear { base: Big, step: Big },
    /// base * rate^level   (the classic cost curve, rate e.g. 1.15)
    Exponential { base: Big, rate: f64 },
    /// base * (level + 1)^power
    Polynomial { base: Big, power: f64 },
}

impl Growth {
    /// Value at `level` (0 = first purchase).
    pub fn at(&self, level: u64) -> Big;
    /// Sum of `count` consecutive values starting at `level` (bulk buy price).
    pub fn sum(&self, level: u64, count: u64) -> Big;
    /// How many can be bought with `budget` starting at `level`, and their total price.
    pub fn affordable(&self, level: u64, budget: Big) -> (u64, Big);
}
```

- Exponential `sum`: `rate == 1` → `base * count`; else
  `base * rate^level * (rate^count - 1) / (rate - 1)` computed with `Big::pow`.
- Exponential `affordable`: `n = floor(log_rate(budget * (rate - 1) / (base * rate^level) + 1))`
  using `log10`; then **verify and correct**: while `sum(level, n) > budget` decrement,
  while `sum(level, n + 1) <= budget` increment (float error at the edge).
- Linear `sum`: arithmetic series. `affordable`: solve the quadratic, then verify/correct.
- Constant: trivial; `value == 0` → `affordable` returns `(u64::MAX, ZERO)`.
- Polynomial `sum`: loop for `count <= 1000`; above, integrate
  (`base/(p+1) * ((l+c+1)^(p+1) - (l+1)^(p+1))`) – document as approximate.
  `affordable`: exponential search + binary search over `sum`.
- Cap all counts at `u64::MAX / 2`; never loop more than 1000 iterations.

## Integration points (done in later plans, listed so the API fits)

- 07: table cells of kind `Big` and `Growth`; curve preview calls `Growth::at`.
- 08: UI text placeholders format `Big` with a `Format` from game settings.
- 10: saves store `Big` as strings in JSON.
- 02: with feature `reflect`, `Big` fields in game components (schema kind `Big`,
  added in plan 07).

## Steps

1. Crate skeleton, add to workspace members (automatic through `crates/*`), `Big` with
   normalise, conversions, cmp + tests.
2. Arithmetic + tests (compare against `f64` for values inside the f64 range with
   `approx_eq(.., 1e-12)`).
3. `pow`, `log10`, `sqrt`, rounding + tests.
4. Formatting and parsing + tests. 5. Serde + tests. 6. `Growth` + tests.
7. `reflect` feature. 8. Benchmarks are not needed.

Format the new crate with `rustfmt --edition 2024 crates/mge_num/src/*.rs`.

## Tests (in the crate, `#[cfg(test)]` per module)

- `big.rs`: `numbers_are_normalised`, `zero_stays_zero`, `nan_becomes_zero`,
  `adding_a_tiny_number_changes_nothing`, `subtraction_can_cross_zero`,
  `multiplication_adds_exponents`, `division_by_zero_is_zero`,
  `ordering_matches_f64_for_small_numbers` (loop over a fixed list incl. negatives),
  `numbers_beyond_f64_compare`, `the_exponent_saturates`, `sqrt_of_odd_exponents`,
  `pow_matches_repeated_multiplication`, `to_f64_saturates`.
- `format.rs`: `small_numbers_are_plain`, `thousands_get_a_k`, `suffixes_follow_the_table`
  (1e6 M, 1e15 Qa, 1e33 Dc, 1e36 UDc, 1e63 Vg, 1e303 Ce), `mantissa_is_truncated`
  (999_999 → "999.99 K"), `beyond_the_table_is_scientific`, `parse_reads_what_format_wrote`
  (round trip within 1e-2 relative), `parse_rejects_garbage`, `durations_use_two_units`.
- serde: `ron_stores_a_string`, `postcard_round_trips`, `json_round_trips`.
- `growth.rs`: `exponential_sum_matches_the_loop`, `affordable_never_exceeds_the_budget`
  (property-style loop over many budgets and levels), `affordable_takes_everything_it_can`,
  `a_rate_of_one_is_linear`.

## Done when

`cargo test -p mge_num` passes; `Big::from(1.5e300) * Big::from(1e300)` formats as
"1.5e600"; the game can replace its `f64` currency with `Big` without other changes
than the type.

## Pitfalls

- Never derive `PartialOrd`; field order comparison is wrong for negatives and zero.
- `10f64.powi(n)` is inexact for large `n`; use the lookup table.
- Truncation, not rounding, in display. Rounding shows unaffordable prices as affordable.
- Do not implement `Hash` (floats).
- `exponent % 3` is negative for negative exponents; use `rem_euclid`.
