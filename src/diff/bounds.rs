//! What a changed bound does to the values a schema accepts (#284).
//!
//! A bound is `minimum`, `maxLength`, `multipleOf`, `pattern` and their like
//! ([`KEYWORDS`]). Some of them say one thing together: `minimum` and
//! `exclusiveMinimum` are both about the lower [`End`] of a range, and OpenAPI 3.0
//! and 3.1 spell an exclusive end differently. [`Bounds::of`] therefore compares the
//! ends of two schema objects as a whole and says which keywords are reported.
//! [`own_move`] is what the change of one keyword says by itself: the severity table
//! reads that ([`Move`]), and where the whole end moved another way than any of its
//! keywords, the record says so ([`super::Evidence::tightens_bound`]).
//!
//! `formal/VimanamProofs/Bounds.lean` and `RefDiffBounds.lean` are the reference
//! model of this file.

use std::cmp::Ordering;

use serde_json::{Map, Number, Value, json};

use super::align::{ALL, ARRAY, FRACTION, INTEGER, OBJECT, STRING, Types, types_of_keyword};
use super::value::{ValueChange, ValueChangeKind, admitted_by, admitted_values, values_equal};

/// The keywords that bound an instance.
pub(crate) const KEYWORDS: [&str; 13] = [
    "minimum",
    "exclusiveMinimum",
    "maximum",
    "exclusiveMaximum",
    "minLength",
    "maxLength",
    "minItems",
    "maxItems",
    "minProperties",
    "maxProperties",
    "uniqueItems",
    "multipleOf",
    "pattern",
];

/// Whether `key` is one of [`KEYWORDS`].
pub(crate) fn is_bound(key: &str) -> bool {
    KEYWORDS.contains(&key)
}

/// What became of the values a bound accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Move {
    Same,
    /// It refuses values it accepted, and accepts none it refused.
    Tightened,
    Loosened,
    /// Values were lost and others came: `multipleOf` from 2 to 3.
    Both,
    /// Not known: a value that is no bound, or another `pattern`.
    Unknown,
}

/// The keywords that say together what is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    Lower,
    Upper,
    /// A keyword of its own, as an index into [`KEYWORDS`].
    Single(usize),
}

impl End {
    /// The indices of its keywords.
    fn indices(self) -> std::ops::Range<usize> {
        match self {
            End::Lower => 0..2,
            End::Upper => 2..4,
            End::Single(index) => index..index + 1,
        }
    }

    pub(crate) fn all() -> impl Iterator<Item = End> {
        let single = (4..KEYWORDS.len()).map(End::Single);
        [End::Lower, End::Upper].into_iter().chain(single)
    }

    pub(crate) fn keywords(self) -> &'static [&'static str] {
        &KEYWORDS[self.indices()]
    }

    /// Whether `schema` writes one of its keywords.
    pub(crate) fn is_in(self, schema: &Map<String, Value>) -> bool {
        self.keywords().iter().any(|key| schema.contains_key(*key))
    }

    /// The types of the instances it says something about.
    fn concerns(self) -> Types {
        match self {
            End::Lower | End::Upper => INTEGER | FRACTION,
            End::Single(index) => match KEYWORDS[index] {
                "multipleOf" => INTEGER | FRACTION,
                "minLength" | "maxLength" | "pattern" => STRING,
                "minItems" | "maxItems" | "uniqueItems" => ARRAY,
                _ => OBJECT,
            },
        }
    }
}

// ── numbers ─────────────────────────────────────────────────────────────────

/// The number `digits * 10^power`, exactly as it was read. No trailing zeros, so equal
/// numbers are equal here. One of more than 38 digits need not fit ([`Decimal::of`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Decimal {
    digits: i128,
    power: i32,
}

impl Decimal {
    fn new(mut digits: i128, mut power: i32) -> Self {
        if digits == 0 {
            power = 0;
        }
        while digits != 0 && digits % 10 == 0 {
            digits /= 10;
            power += 1;
        }
        Decimal { digits, power }
    }

    fn of(number: &Number) -> Option<Self> {
        if let Some(integer) = number.as_i64() {
            return Some(Self::new(integer.into(), 0));
        }
        if let Some(integer) = number.as_u64() {
            return Some(Self::new(integer.into(), 0));
        }
        let text = number.to_string();
        let (mantissa, power) = match text.split_once(['e', 'E']) {
            Some((mantissa, power)) => (mantissa, power.parse().ok()?),
            None => (text.as_str(), 0),
        };
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let digits = format!("{whole}{fraction}").parse().ok()?;
        let power = i32::checked_sub(power, i32::try_from(fraction.len()).ok()?)?;
        Some(Self::new(digits, power))
    }

    fn negated(self, negate: bool) -> Self {
        let digits = if negate { -self.digits } else { self.digits };
        Decimal { digits, ..self }
    }

    /// The digits at a power of ten that is not above its own, unless they are too many.
    fn at(self, power: i32) -> Option<i128> {
        let zeros = u32::try_from(self.power.checked_sub(power)?).ok()?;
        self.digits.checked_mul(10i128.checked_pow(zeros)?)
    }

    fn compare(self, other: Self) -> Ordering {
        let sign = self.digits.signum().cmp(&other.digits.signum());
        if sign != Ordering::Equal || self.digits == 0 {
            return sign;
        }
        // With as many digits before the point the powers are close, so that neither
        // number gets more digits than fit.
        let length = |number: Self| {
            let digits = number.digits.unsigned_abs().ilog10();
            i64::from(digits) + i64::from(number.power)
        };
        let magnitudes = length(self).cmp(&length(other)).then_with(|| {
            let power = self.power.min(other.power);
            let at = |number: Self| number.at(power).map(i128::unsigned_abs);
            at(self).cmp(&at(other))
        });
        if self.digits < 0 {
            magnitudes.reverse()
        } else {
            magnitudes
        }
    }

    /// The greatest integer that is not above it, and whether it is one itself.
    fn floor(self) -> (Self, bool) {
        if self.power >= 0 {
            return (self, true);
        }
        let unit = 10i128.checked_pow(self.power.unsigned_abs());
        let floor = match unit {
            Some(unit) => self.digits.div_euclid(unit),
            // Fewer digits than places after the point.
            None => -i128::from(self.digits < 0),
        };
        (Self::new(floor, 0), false)
    }

    fn next(self) -> Option<Self> {
        Some(Self::new(self.at(0)?.checked_add(1)?, 0))
    }

    /// The least integer that is not below it.
    fn ceil(self) -> Self {
        self.negated(true).floor().0.negated(true)
    }

    /// Whether the number is the one that was written: a float holds 15 digits of any
    /// number, and more of some.
    fn is_exact(number: &Number, decimal: Self) -> bool {
        !number.is_f64()
            || (decimal.digits.unsigned_abs() < 10u128.pow(15)
                && number
                    .as_f64()
                    .is_some_and(|value| value.abs() <= 2f64.powi(53)))
    }
}

// ── one end of a range ──────────────────────────────────────────────────────

/// The least number accepted, or the greatest one refused below it. An upper end is a
/// lower one of the negated numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Threshold {
    at: Decimal,
    exclusive: bool,
}

impl Threshold {
    fn compare(self, other: Self) -> Ordering {
        let strict = self.exclusive.cmp(&other.exclusive);
        self.at.compare(other.at).then(strict)
    }

    fn max(self, other: Option<Self>) -> Self {
        match other {
            Some(other) if other.compare(self) == Ordering::Greater => other,
            _ => self,
        }
    }

    /// The same for integers alone: `minimum: 1.5` and `minimum: 2` accept the same.
    fn at_integer(self) -> Self {
        let at = if self.exclusive {
            self.at.floor().0.next()
        } else {
            Some(self.at.ceil())
        };
        // Too large to add one to, and then the order of the numbers says it all.
        at.map_or(self, |at| Threshold {
            at,
            exclusive: false,
        })
    }

    fn accepts(self, value: Decimal) -> bool {
        match value.compare(self.at) {
            Ordering::Greater => true,
            Ordering::Equal => !self.exclusive,
            Ordering::Less => false,
        }
    }
}

/// Two thresholds, where `None` refuses nothing.
fn relate(old: Option<Threshold>, new: Option<Threshold>) -> Move {
    match (old, new) {
        (None, None) => Move::Same,
        (None, Some(_)) => Move::Tightened,
        (Some(_), None) => Move::Loosened,
        (Some(old), Some(new)) => match old.compare(new) {
            Ordering::Less => Move::Tightened,
            Ordering::Equal => Move::Same,
            Ordering::Greater => Move::Loosened,
        },
    }
}

/// The end that the values of the inclusive and the exclusive keyword write together.
/// `Err` when one of them is no bound.
fn threshold(
    upper: bool,
    inclusive: Option<&Value>,
    exclusive: Option<&Value>,
) -> Result<Option<Threshold>, ()> {
    let number = |value: &Value| match value {
        Value::Number(number) => Decimal::of(number).ok_or(()),
        _ => Err(()),
    };
    let at = |at: Decimal, exclusive: bool| Threshold {
        at: at.negated(upper),
        exclusive,
    };
    let inclusive = inclusive.map(number).transpose()?;
    match exclusive {
        None | Some(Value::Bool(false)) => Ok(inclusive.map(|bound| at(bound, false))),
        Some(Value::Bool(true)) => Ok(inclusive.map(|bound| at(bound, true))),
        Some(exclusive) => {
            let exclusive = at(number(exclusive)?, true);
            Ok(Some(exclusive.max(inclusive.map(|bound| at(bound, false)))))
        }
    }
}

// ── the other keywords ──────────────────────────────────────────────────────

/// A count as a threshold. Counts are integers and not negative, so `minLength: 0`
/// refuses nothing.
fn count(upper: bool, value: Option<&Value>) -> Result<Option<Threshold>, ()> {
    let least = threshold(upper, value, None)?.map(Threshold::at_integer);
    Ok(least.filter(|least| upper || least.at.digits > 0))
}

/// Compares two divisors, by what they divide.
fn relate_divisors(old: Decimal, new: Decimal) -> Move {
    let power = old.power.min(new.power);
    let (Some(old), Some(new)) = (old.at(power), new.at(power)) else {
        return Move::Unknown;
    };
    match (new % old == 0, old % new == 0) {
        (true, true) => Move::Same,
        (true, false) => Move::Tightened,
        (false, true) => Move::Loosened,
        (false, false) => Move::Both,
    }
}

/// A `multipleOf`: `Err` when it is none, or was rounded when it was read.
fn divisor(value: Option<&Value>) -> Result<Option<Decimal>, ()> {
    match value {
        None => Ok(None),
        Some(Value::Number(number)) => Decimal::of(number)
            .filter(|decimal| decimal.digits > 0 && Decimal::is_exact(number, *decimal))
            .map(Some)
            .ok_or(()),
        Some(_) => Err(()),
    }
}

/// The divisor of the integers among the multiples of `divisor`: 1 for 0.5, and 3 for
/// 1.5.
fn divisor_at_integer(divisor: Decimal) -> Option<Decimal> {
    if divisor.power >= 0 {
        return Some(divisor);
    }
    let unit = 10i128.checked_pow(divisor.power.unsigned_abs())?;
    let (mut a, mut b) = (divisor.digits, unit);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    Some(Decimal::new(divisor.digits / a, 0))
}

/// Patterns that every string matches. A `.` matches no line break, so `^.*$` is none
/// of them.
const TRIVIAL_PATTERNS: [&str; 4] = ["", ".*", "^.*", ".*$"];

fn relate_patterns(old: Option<&Value>, new: Option<&Value>) -> Move {
    let read = |value: Option<&Value>| match value {
        None => Ok(false),
        Some(Value::String(text)) => Ok(!TRIVIAL_PATTERNS.contains(&text.as_str())),
        Some(_) => Err(()),
    };
    match (read(old), read(new)) {
        (Ok(false), Ok(false)) => Move::Same,
        (Ok(false), Ok(true)) => Move::Tightened,
        (Ok(true), Ok(false)) => Move::Loosened,
        (Ok(true), Ok(true)) if old == new => Move::Same,
        _ => Move::Unknown,
    }
}

fn relate_flags(old: Option<&Value>, new: Option<&Value>) -> Move {
    let read = |value: Option<&Value>| value.map_or(Some(false), Value::as_bool);
    match (read(old), read(new)) {
        (Some(old), Some(new)) if old == new => Move::Same,
        (Some(_), Some(true)) => Move::Tightened,
        (Some(_), Some(false)) => Move::Loosened,
        _ => Move::Unknown,
    }
}

/// What the change of one keyword says by itself.
fn keyword_move(key: &str, old: Option<&Value>, new: Option<&Value>) -> Move {
    let compared = |old: Result<_, ()>, new: Result<_, ()>| match (old, new) {
        (Ok(old), Ok(new)) => relate(old, new),
        _ => Move::Unknown,
    };
    match key {
        "minimum" | "maximum" => {
            let upper = key == "maximum";
            compared(threshold(upper, old, None), threshold(upper, new, None))
        }
        "exclusiveMinimum" | "exclusiveMaximum" => {
            let upper = key == "exclusiveMaximum";
            let flag = |value: Option<&Value>| value.map_or(Some(false), Value::as_bool);
            match (flag(old), flag(new)) {
                // A number took the place of the modifier: what that means depends on
                // the inclusive keyword.
                (Some(true), None) | (None, Some(true)) => Move::Unknown,
                (Some(_), Some(_)) => relate_flags(old, new),
                _ => compared(threshold(upper, None, old), threshold(upper, None, new)),
            }
        }
        "minLength" | "minItems" | "minProperties" => {
            compared(count(false, old), count(false, new))
        }
        "maxLength" | "maxItems" | "maxProperties" => compared(count(true, old), count(true, new)),
        "uniqueItems" => relate_flags(old, new),
        "multipleOf" => match (divisor(old), divisor(new)) {
            (Ok(None), Ok(None)) => Move::Same,
            (Ok(None), Ok(Some(_))) => Move::Tightened,
            (Ok(Some(_)), Ok(None)) => Move::Loosened,
            (Ok(Some(old)), Ok(Some(new))) => relate_divisors(old, new),
            _ => Move::Unknown,
        },
        "pattern" => relate_patterns(old, new),
        _ => Move::Unknown,
    }
}

/// What the change of the bound `key` says by itself, by its values alone.
pub(crate) fn own_move(key: &str, kind: &ValueChangeKind) -> Move {
    let (old, new) = match kind {
        ValueChangeKind::Added(new) => (None, Some(new)),
        ValueChangeKind::Removed(old) => (Some(old), None),
        ValueChangeKind::Changed { old, new } => (Some(old), Some(new)),
    };
    keyword_move(key, old, new)
}

// ── whole ends ──────────────────────────────────────────────────────────────

/// What the rest of the two schema objects says about their bounds.
struct Context {
    /// The types that both sides accept.
    types: Types,
    /// The bits of the wider integer `format`, when both sides write one.
    bits: Option<u32>,
    /// The bits of the old side's own.
    old_bits: Option<u32>,
}

impl Context {
    fn of(old: &Map<String, Value>, new: &Map<String, Value>) -> Self {
        let types = |schema: &Map<String, Value>| {
            let types = schema.get("type").and_then(types_of_keyword);
            types.unwrap_or(ALL)
        };
        let bits = |schema: &Map<String, Value>| match schema.get("format")?.as_str()? {
            "int32" => Some(32),
            "int64" => Some(64),
            _ => None,
        };
        let old_bits = bits(old);
        Context {
            types: types(old) & types(new),
            bits: old_bits.zip(bits(new)).map(|(old, new)| old.max(new)),
            old_bits,
        }
    }

    /// Whether the numbers that both sides accept are integers.
    fn integer(&self) -> bool {
        self.types & INTEGER != 0 && self.types & FRACTION == 0
    }

    /// A threshold as it is in force beside the `type` of both sides and a `format` of
    /// so many `bits`.
    fn effective(
        &self,
        upper: bool,
        bits: Option<u32>,
        written: Option<Threshold>,
    ) -> Option<Threshold> {
        let written = if self.integer() {
            written.map(Threshold::at_integer)
        } else {
            written
        };
        let limit = bits.map(|bits| {
            let most = 1i128 << (bits - 1);
            Threshold {
                at: Decimal::new(if upper { 1 - most } else { -most }, 0),
                exclusive: false,
            }
        });
        match written {
            Some(written) => Some(written.max(limit)),
            None => limit,
        }
    }

    /// Whether the end of a range that `new` writes lets everything through that the
    /// `format` of the old side, and what it wrote, did: `maximum: 2147483647` where
    /// `int32` was. Whether the new `format` does is said by the record of that.
    fn passes_old_format(
        &self,
        end: End,
        old: &Map<String, Value>,
        new: &Map<String, Value>,
    ) -> bool {
        let upper = match end {
            End::Lower => false,
            End::Upper => true,
            End::Single(_) => return false,
        };
        let read = |schema, bits| {
            let [inclusive, exclusive] = pair(schema, end);
            let written = threshold(upper, inclusive, exclusive)?;
            Ok::<_, ()>(self.effective(upper, bits, written))
        };
        self.old_bits.is_some()
            && match (read(old, self.old_bits), read(new, None)) {
                (Ok(old), Ok(new)) => relate(old, new) != Move::Tightened,
                _ => false,
            }
    }
}

/// The values a side writes for the keywords of a range, inclusive one first.
fn pair(schema: &Map<String, Value>, end: End) -> [Option<&Value>; 2] {
    let first = end.indices().start;
    [first, first + 1].map(|index| schema.get(KEYWORDS[index]))
}

/// The move of a whole end.
fn whole_move(
    end: End,
    context: &Context,
    old: &Map<String, Value>,
    new: &Map<String, Value>,
) -> Move {
    match end {
        End::Lower | End::Upper => {
            let upper = end == End::Upper;
            let read = |schema| {
                let [inclusive, exclusive] = pair(schema, end);
                let written = threshold(upper, inclusive, exclusive)?;
                Ok::<_, ()>(context.effective(upper, context.bits, written))
            };
            match (read(old), read(new)) {
                (Ok(old), Ok(new)) => relate(old, new),
                _ => Move::Unknown,
            }
        }
        End::Single(index) => {
            let key = KEYWORDS[index];
            let (old, new) = (old.get(key), new.get(key));
            if key == "multipleOf" && context.integer() {
                let one = Decimal {
                    digits: 1,
                    power: 0,
                };
                let read = |value| match divisor(value) {
                    Ok(None) => Some(one),
                    Ok(Some(divisor)) => divisor_at_integer(divisor),
                    Err(()) => None,
                };
                return match (read(old), read(new)) {
                    (Some(old), Some(new)) => relate_divisors(old, new),
                    _ => Move::Unknown,
                };
            }
            keyword_move(key, old, new)
        }
    }
}

/// Whether the end that `schema` writes accepts all of `values`.
fn passes(end: End, schema: &Map<String, Value>, values: &[&Value]) -> bool {
    values.iter().all(|value| accepts(end, schema, value))
}

/// Whether the end that `schema` writes accepts the value, as far as can be told.
fn accepts(end: End, schema: &Map<String, Value>, value: &Value) -> bool {
    let count_of = |value: &Value| {
        let count = match value {
            Value::String(text) => text.chars().count(),
            Value::Array(items) => items.len(),
            Value::Object(map) => map.len(),
            _ => return None,
        };
        Some(Decimal::new(i128::try_from(count).ok()?, 0))
    };
    let (concerned, number) = match value {
        Value::Number(number) => (INTEGER | FRACTION, Decimal::of(number)),
        Value::String(_) => (STRING, count_of(value)),
        Value::Array(_) => (ARRAY, count_of(value)),
        Value::Object(_) => (OBJECT, count_of(value)),
        Value::Bool(_) | Value::Null => return true,
    };
    if end.concerns() & concerned == 0 {
        return true;
    }
    let Some(number) = number else {
        return false;
    };
    let within = |upper: bool, threshold: Result<Option<Threshold>, ()>| match threshold {
        Ok(Some(threshold)) => threshold.accepts(number.negated(upper)),
        Ok(None) => true,
        Err(()) => false,
    };
    match end {
        End::Lower | End::Upper => {
            let upper = end == End::Upper;
            let [inclusive, exclusive] = pair(schema, end);
            within(upper, threshold(upper, inclusive, exclusive))
        }
        End::Single(index) => {
            let key = KEYWORDS[index];
            let written = schema.get(key);
            match key {
                "minLength" | "minItems" | "minProperties" => within(false, count(false, written)),
                "maxLength" | "maxItems" | "maxProperties" => within(true, count(true, written)),
                "multipleOf" => match divisor(written) {
                    Ok(Some(divisor)) => {
                        matches!(value, Value::Number(n) if Decimal::is_exact(n, number))
                            && (number.digits == 0
                                || matches!(
                                    relate_divisors(divisor, number.negated(number.digits < 0)),
                                    Move::Same | Move::Tightened
                                ))
                    }
                    Ok(None) => true,
                    Err(()) => false,
                },
                _ => false,
            }
        }
    }
}

// ── what is reported ────────────────────────────────────────────────────────

/// How the change of one keyword is reported.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Report {
    /// As it is written.
    #[default]
    Plain,
    /// Not at all.
    Skipped,
    /// With [`super::Evidence::refuses_nothing`].
    RefusesNothing,
    /// With [`super::Evidence::tightens_bound`].
    Tightens,
    /// With [`super::Evidence::loosens_bound`].
    Loosens,
}

/// How the bounds of a pair of schema objects are reported, by their index in
/// [`KEYWORDS`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Bounds([Report; KEYWORDS.len()]);

impl Bounds {
    /// Each end is compared as a whole.
    pub(crate) fn of(old: &Map<String, Value>, new: &Map<String, Value>) -> Self {
        Self::compare(old, new, false)
    }

    /// Each keyword is compared by itself. For the root of a component that is seen
    /// through an overlay which voids the comparison of whole ends
    /// ([`super::value::RespelledRule::Bounds`]).
    pub(crate) fn plain(old: &Map<String, Value>, new: &Map<String, Value>) -> Self {
        Self::compare(old, new, true)
    }

    pub(crate) fn at(&self, key: &str) -> Report {
        let index = KEYWORDS.iter().position(|keyword| *keyword == key);
        index.map_or(Report::Plain, |index| self.0[index])
    }

    /// Writes what is known of the keyword `key` on its record, the last one of `out`
    /// if there is one at `path`.
    pub(crate) fn mark(&self, key: &str, path: &str, out: &mut [ValueChange]) {
        if self.0 == [Report::Plain; KEYWORDS.len()] {
            return;
        }
        let Some(change) = out.last_mut().filter(|change| change.pointer == path) else {
            return;
        };
        match self.at(key) {
            Report::Plain | Report::Skipped => {}
            Report::RefusesNothing => change.evidence.refuses_nothing = true,
            Report::Tightens => change.evidence.tightens_bound = true,
            Report::Loosens => change.evidence.loosens_bound = true,
        }
    }

    fn compare(old: &Map<String, Value>, new: &Map<String, Value>, plain: bool) -> Self {
        let mut reports = Bounds::default();
        let differs = KEYWORDS.map(|key| match (old.get(key), new.get(key)) {
            (None, None) => false,
            (Some(old), Some(new)) => !values_equal(old, new),
            _ => true,
        });
        if differs == [false; KEYWORDS.len()] {
            return reports;
        }
        let noted = read_note(old);
        let context = match &noted {
            Some(note) => Context::of(&note.old, &note.new),
            None => Context::of(old, new),
        };
        for end in End::all() {
            if !end.indices().any(|index| differs[index]) {
                continue;
            }
            let own = |index: usize| {
                let key = KEYWORDS[index];
                keyword_move(key, old.get(key), new.get(key))
            };
            let is_open = |index: usize| noted.is_none() && is_open(old, new, KEYWORDS[index]);
            let open = end.indices().any(is_open);
            let whole = if plain || open {
                Move::Unknown
            } else {
                whole_move(end, &context, old, new)
            };
            let says_it = end.indices().any(|index| own(index) == whole);
            let vague = |index| matches!(own(index), Move::Unknown | Move::Both);
            let has_vague = end.indices().any(vague);
            let changes_nothing = || {
                !plain
                    && (context.types & end.concerns() == 0
                        || !open
                            && (context.passes_old_format(end, old, new)
                                || match &noted {
                                    Some(note) => note.passed.contains(&end),
                                    None => admitted_values(old)
                                        .is_some_and(|values| passes(end, new, &values)),
                                }))
            };
            let mut nothing = None;
            for index in end.indices() {
                let own = own(index);
                let (moved, report) = match whole {
                    Move::Same => (Move::Same, Report::Skipped),
                    Move::Tightened | Move::Loosened | Move::Both if says_it => {
                        let said = own == whole;
                        let report = if said { Report::Plain } else { Report::Skipped };
                        (own, report)
                    }
                    Move::Tightened if has_vague && vague(index) => (whole, Report::Tightens),
                    Move::Loosened if has_vague && vague(index) => (whole, Report::Loosens),
                    Move::Tightened | Move::Loosened if has_vague => (own, Report::Skipped),
                    // A bound that refuses nothing took the place of one that nobody
                    // knows.
                    _ if own == Move::Same && !is_open(index) => (own, Report::Skipped),
                    _ => (own, Report::Plain),
                };
                let refuses = matches!(moved, Move::Tightened | Move::Both);
                reports.0[index] = if report != Report::Skipped
                    && refuses
                    && *nothing.get_or_insert_with(changes_nothing)
                {
                    Report::RefusesNothing
                } else {
                    report
                };
            }
        }
        reports
    }
}

// ── beside a reference ──────────────────────────────────────────────────────

/// The keywords of one end that are in force where a `$ref` has siblings.
pub(crate) struct InForce {
    pub(crate) keywords: Map<String, Value>,
    /// Whether they say all of it. Two patterns, or two divisors neither of which
    /// divides the other, are both in force and no keyword says both. `exclusiveMinimum:
    /// true` beside a `$ref` is about the target's `minimum` only if the two are read as
    /// one schema.
    pub(crate) is_all: bool,
    /// In that last case, the keywords that are in force if they are not.
    pub(crate) apart: Option<Map<String, Value>>,
}

impl InForce {
    /// Keep the reading in separate schema objects all the way up an alias
    /// chain. A boolean exclusive flag can affect a limit on another hop
    /// only when the two objects are overlaid.
    pub(crate) fn with_siblings(&self, end: End, siblings: &Map<String, Value>) -> Self {
        let mut laid = in_force(end, siblings, &self.keywords);
        if let Some(below) = &self.apart {
            let separate = in_force(end, siblings, below);
            let limit = separate.apart.unwrap_or(separate.keywords);
            laid.apart = (limit != laid.keywords).then_some(limit);
        }
        laid
    }

    pub(crate) fn apart(&self) -> &Map<String, Value> {
        self.apart.as_ref().unwrap_or(&self.keywords)
    }
}

/// What the siblings in `beside` and the keywords of `target` say together about
/// `end`: the strictest of what either says and what the target says once the siblings
/// replaced its keywords. JSON Schema has both in force, and where OpenAPI 3.0 ignores
/// the siblings, only a target that is the stricter one can take values away.
pub(crate) fn in_force(
    end: End,
    beside: &Map<String, Value>,
    target: &Map<String, Value>,
) -> InForce {
    let of = |values: &[Option<&Value>], is_all| InForce {
        keywords: std::iter::zip(end.keywords(), values)
            .filter_map(|(key, value)| Some((key.to_string(), Value::clone((*value)?))))
            .collect(),
        is_all,
        apart: None,
    };
    match end {
        End::Lower | End::Upper => {
            let upper = end == End::Upper;
            let (own, below) = (pair(beside, end), pair(target, end));
            let laid = [own[0].or(below[0]), own[1].or(below[1])];
            if own == [None; 2] || below == [None; 2] {
                return of(&laid, true);
            }
            let read = |[inclusive, exclusive]: [Option<&Value>; 2]| {
                threshold(upper, inclusive, exclusive)
            };
            let (Ok(a), Ok(b), Ok(c)) = (read(laid), read(own), read(below)) else {
                return of(&laid, false);
            };
            let stricter = if relate(b, c) == Move::Tightened {
                (below, c)
            } else {
                (own, b)
            };
            if relate(stricter.1, a) != Move::Tightened {
                // Of two spellings of one limit the one laid over the target's is kept.
                let is_laid = relate(stricter.1, a) == Move::Same;
                return of(if is_laid { &laid } else { &stricter.0 }, true);
            }
            InForce {
                apart: Some(of(&stricter.0, true).keywords),
                ..of(&laid, false)
            }
        }
        End::Single(index) => {
            let key = KEYWORDS[index];
            let (own, below) = (beside.get(key), target.get(key));
            if own.is_none() || below.is_none() {
                return of(&[own.or(below)], true);
            }
            match keyword_move(key, own, below) {
                Move::Tightened => of(&[below], true),
                Move::Same | Move::Loosened => of(&[own], true),
                Move::Both | Move::Unknown => of(&[own], false),
            }
        }
    }
}

/// What became of the numbers, counts or strings that `end` accepts, whatever else the
/// two schemas say: of all numbers, and of the integers alone, which can lose nothing
/// where others are lost.
pub(crate) fn moves_of(end: End, old: &Map<String, Value>, new: &Map<String, Value>) -> [Move; 2] {
    [ALL, ALL & !FRACTION].map(|types| {
        let context = Context {
            types,
            bits: None,
            old_bits: None,
        };
        whole_move(end, &context, old, new)
    })
}

/// Whether two readings of one pair ([`moves_of`]) leave open what became of it: by one of
/// them values were lost, or may have been, and by one of them others came.
pub(crate) fn disagree(a: [Move; 2], b: [Move; 2]) -> bool {
    let any = |moved: Move| {
        let vague = |m: &Move| matches!(m, Move::Both | Move::Unknown);
        a.iter().chain(&b).any(|m| *m == moved || vague(m))
    };
    a != b && any(Move::Tightened) && any(Move::Loosened)
}

/// The bounds that are written differently in `written`, each side as it writes them with
/// what stands beside a `$ref` in place of the target's, where the comparison of `old` and
/// `new` reports nothing of their end: for a schema at `at` of which it is not certain
/// that these are what is in force ([`super::Evidence::siblings_unclear`]). None has a
/// verdict of its own.
pub(crate) fn unreported(
    written: [&Map<String, Value>; 2],
    old: &Map<String, Value>,
    new: &Map<String, Value>,
    at: &str,
) -> Vec<ValueChange> {
    let differs = |[old, new]: [&Map<String, Value>; 2], key: &str| {
        let (old, new) = (old.get(key), new.get(key));
        match (old, new) {
            (Some(old), Some(new)) => !values_equal(old, new),
            _ => old.is_some() || new.is_some(),
        }
    };
    if !KEYWORDS.iter().any(|key| differs(written, key)) {
        return Vec::new();
    }
    let bounds = Bounds::of(old, new);
    let is_reported = |key: &str| differs([old, new], key) && bounds.at(key) != Report::Skipped;
    End::all()
        .filter(|end| !end.keywords().iter().any(|key| is_reported(key)))
        .flat_map(|end| end.keywords())
        .filter(|key| differs(written, key))
        .filter_map(|key| {
            let [before, after] = written.map(|side| side.get(*key).cloned());
            let kind = match (before, after) {
                (Some(old), Some(new)) => ValueChangeKind::Changed { old, new },
                (Some(old), None) => ValueChangeKind::Removed(old),
                (None, new) => ValueChangeKind::Added(new?),
            };
            let refuses = matches!(own_move(key, &kind), Move::Tightened | Move::Both);
            let mut change = ValueChange::new(format!("{at}/{key}"), kind);
            change.evidence.refuses_nothing = refuses;
            Some(change)
        })
        .collect()
}

/// What [`Bounds::of`] reads beside the bounds.
pub(crate) const BESIDE: [&str; 4] = ["type", "format", "enum", "const"];

/// A reference as it is in force: what its siblings write, and the [`BESIDE`] keywords of
/// its target under them.
#[derive(Clone, Copy)]
pub(crate) struct Laid<'v> {
    pub(crate) siblings: &'v Map<String, Value>,
    pub(crate) target: &'v Map<String, Value>,
}

impl<'v> Laid<'v> {
    fn get(self, key: &str) -> Option<&'v Value> {
        self.siblings.get(key).or_else(|| self.target.get(key))
    }

    /// The `type` and `format`, which [`Context::of`] reads.
    fn context(self) -> Map<String, Value> {
        let read = |key: &str| Some((key.to_string(), self.get(key)?.clone()));
        ["type", "format"].into_iter().filter_map(read).collect()
    }
}

/// The `$ref` that the reference walk leaves in both sides of a pair of references whose
/// bounds differ, with what their [`BESIDE`] keywords say of them. Those of the targets
/// are not written in the pair, since the walk compares them elsewhere, but where they do
/// not follow from the siblings the ends of the pair could not be compared. A pair is
/// kept for as long as the schema around it, so the note has no values in it.
pub(crate) fn note(old: Laid, new: Laid) -> String {
    let values = admitted_by(old.get("enum"), old.get("const"));
    let differs = |key: &&str| old.siblings.get(*key) != new.siblings.get(*key);
    let passed: Vec<usize> = End::all()
        .filter(|end| end.keywords().iter().any(differs))
        .filter(|end| {
            let values = values.as_ref();
            values.is_some_and(|values| passes(*end, new.siblings, values))
        })
        .map(|end| end.indices().start)
        .collect();
    format!(" {}", json!([old.context(), new.context(), passed]))
}

/// What a [`note`] says.
struct Note {
    old: Map<String, Value>,
    new: Map<String, Value>,
    /// The ends that let every value through that the old side lists.
    passed: Vec<End>,
}

fn read_note(old: &Map<String, Value>) -> Option<Note> {
    let note = old.get("$ref")?.as_str()?.strip_prefix(' ')?;
    let (old, new, passed) = serde_json::from_str::<(_, _, Vec<usize>)>(note).ok()?;
    let is_passed = |end: &End| passed.contains(&end.indices().start);
    Some(Note {
        old,
        new,
        passed: End::all().filter(is_passed).collect(),
    })
}

/// Whether a `$ref` that was not followed leaves open whether the keyword `key` is in
/// force.
fn is_open(old: &Map<String, Value>, new: &Map<String, Value>, key: &str) -> bool {
    [old, new]
        .iter()
        .any(|schema| schema.contains_key("$ref") && !schema.contains_key(key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn decimal(value: Value) -> Decimal {
        match value {
            Value::Number(number) => Decimal::of(&number).expect("a number"),
            other => panic!("{other}"),
        }
    }

    /// Every pair of a list in ascending order, however far apart the powers are.
    #[test]
    fn numbers_keep_their_order() {
        let ascending = [
            json!(-1.7976931348623157e308),
            json!(i64::MIN),
            json!(-1.5),
            json!(-1),
            json!(-1e-300),
            json!(0),
            json!(5e-324),
            json!(0.1),
            json!(0.30000000000000004),
            json!(1),
            json!(9007199254740992u64),
            json!(9007199254740993u64),
            json!(u64::MAX),
            json!(1e30),
            json!(1.0000000000000002e30),
            json!(1.7976931348623157e308),
        ]
        .map(decimal);
        for (i, a) in ascending.iter().enumerate() {
            for (j, b) in ascending.iter().enumerate() {
                assert_eq!(a.compare(*b), i.cmp(&j), "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn numbers_round_to_integers() {
        for (value, floor, ceil) in [
            (json!(1.5), 1, 2),
            (json!(-1.5), -2, -1),
            (json!(3), 3, 3),
            (json!(1e-300), 0, 1),
            (json!(-1e-300), -1, 0),
            (json!(0), 0, 0),
        ] {
            let value = decimal(value);
            assert_eq!(value.floor().0, Decimal::new(floor, 0), "{value:?}");
            assert_eq!(value.ceil(), Decimal::new(ceil, 0), "{value:?}");
        }
        // No integer is next to it that would fit, and nothing overflows.
        assert_eq!(decimal(json!(1e300)).next(), None);
        let strict = |value: Value| Threshold {
            at: decimal(value),
            exclusive: true,
        };
        assert_eq!(strict(json!(1e300)).at_integer(), strict(json!(1e300)));
        assert_eq!(strict(json!(2.5)).at_integer().at, decimal(json!(3)));
        assert_eq!(strict(json!(2)).at_integer().at, decimal(json!(3)));
    }

    #[test]
    fn divisors_past_what_can_be_compared() {
        let moved = |old: Value, new: Value| keyword_move("multipleOf", Some(&old), Some(&new));
        assert_eq!(moved(json!(1e-300), json!(1)), Move::Unknown);
        assert_eq!(moved(json!(0.1), json!(1e30)), Move::Unknown);
        assert_eq!(moved(json!(0.01), json!(0.1)), Move::Tightened);
        assert_eq!(moved(json!(-2), json!(2)), Move::Unknown);
        assert_eq!(moved(json!(u64::MAX), json!(5)), Move::Loosened);
    }
}
