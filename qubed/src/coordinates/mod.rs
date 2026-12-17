pub mod datetime;
pub mod floats;
pub mod integers;
pub mod ops;
pub mod strings;
use std::hash::Hash;

use chrono::NaiveDateTime;
use datetime::DateTimeCoordinates;
use floats::FloatCoordinates;
use integers::IntegerCoordinates;
use strings::StringCoordinates;

use crate::utils::tiny_ordered_set::TinyOrderedSet;

// TODO: check for duplicates. Sets may be better than vecs.
// TODO: Change MixedCoordinates to a HashMap (especially if we allow more types later)
// TODO: Consider adding a catchall generic type

#[derive(Debug, Clone, PartialEq)]
pub enum Coordinates {
    Empty,
    Integers(IntegerCoordinates),
    Floats(FloatCoordinates),
    Strings(StringCoordinates),
    DateTimes(DateTimeCoordinates),
    Mixed(Box<MixedCoordinates>),
}

pub enum CoordinateTypes {
    Integer(i32),
    Float(f64),
    String(String),
    DateTime(NaiveDateTime),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct MixedCoordinates {
    integers: integers::IntegerCoordinates,
    floats: FloatCoordinates,
    strings: StringCoordinates,
    datetimes: DateTimeCoordinates,
}

impl Coordinates {
    pub fn new() -> Self {
        Coordinates::Empty
    }

    pub fn from_string(s: &str) -> Self {
        if s.is_empty() {
            return Coordinates::Empty;
        }

        // ── Range notations (checked before the generic '/' split) ──────────

        // ASCII range notation: `start/to/end[/by/step]` for integers/datetimes,
        // or multiple such ranges joined by `|`.
        // The presence of `/to/` is the distinguishing marker.
        if s.contains("/to/") || s.contains('|') {
            if let Some(coords) = parse_ascii_range_notation(s) {
                return coords;
            }
        }

        // Machine range notation for datetime RangeSets
        // (format: "start:<secs>s:end/..." — contains 's:' after digits).
        if let Some(dt_ranges) = datetime::DateTimeCoordinates::parse_range_from_str(s) {
            return Coordinates::DateTimes(dt_ranges);
        }

        // Machine range notation for integer RangeSets ("start:step:end/...").
        if looks_like_integer_rangeset(s) {
            if let Some(coords) = parse_integer_rangeset_str(s) {
                return coords;
            }
        }

        // ── Generic '/' separated values ────────────────────────────────────
        let mut coords = Coordinates::Empty;
        let split: Vec<&str> = s.split('/').collect();

        // When multiple values are present, ensure consistent typing:
        // if all parse as integers but some have leading zeros, keep all as strings.
        let all_int = split.iter().all(|p| p.parse::<i32>().is_ok());
        let any_leading_zero = split.iter().any(|p| {
            p.len() > 1
                && p.starts_with('0')
                && p.chars().nth(1).map_or(false, |c| c.is_ascii_digit())
        });
        let force_strings = all_int && any_leading_zero;

        // ── Date auto-detection ──────────────────────────────────────────────
        // If every token looks like a date/datetime string, parse the whole list
        // as DateTimeCoordinates rather than falling through to integers/strings.
        // Common ECMWF patterns handled:
        //   "20200101"          → YYYYMMDD (8 digits, valid calendar date)
        //   "2020-01-01"        → ISO date
        //   "20200101T0000"     → compact datetime (13 chars, 'T' at pos 8)
        //   "2020-01-01T00:00"  → ISO datetime
        if split.iter().all(|p| looks_like_date_or_datetime(p)) {
            let mut dts = datetime::DateTimeCoordinates::default();
            let mut all_parsed = true;
            for part in &split {
                if let Some(dt) = datetime::DateTimeCoordinates::parse_from_str(part) {
                    dts.append(dt);
                } else {
                    all_parsed = false;
                    break;
                }
            }
            if all_parsed && dts.len() > 0 {
                return Coordinates::DateTimes(dts);
            }
        }

        // When multiple values are present, ensure consistent typing:
        // if all parse as integers but some have leading zeros, keep all as strings.
        let all_int = split.iter().all(|p| p.parse::<i32>().is_ok());
        let any_leading_zero = split.iter().any(|p| {
            p.len() > 1
                && p.starts_with('0')
                && p.chars().nth(1).map_or(false, |c| c.is_ascii_digit())
        });
        let force_strings = all_int && any_leading_zero;

        for part in split {
            if force_strings {
                coords.append(part.to_string());
            } else if let Ok(int_val) = part.parse::<i32>() {
                coords.append(int_val);
            } else if let Ok(float_val) = part.parse::<f64>() {
                coords.append(float_val);
            } else {
                coords.append(part.to_string());
            }
        }
        coords
    }

    /// Returns `true` if `s` is in a range form that `to_json_value` writes for a RangeSet:
    /// the integer form `start:step:end` (parts joined by `/`) or the machine datetime
    /// range form `start:<secs>s:end` (parts joined by `/`). Uses the same parsers as
    /// `from_string`.
    pub fn is_range_text(s: &str) -> bool {
        datetime::DateTimeCoordinates::parse_range_from_str(s).is_some()
            || (looks_like_integer_rangeset(s) && parse_integer_rangeset_str(s).is_some())
    }

    pub fn to_string(&self) -> String {
        match self {
            Coordinates::Empty => "".to_string(),
            Coordinates::Integers(ints) => ints.to_string(),
            Coordinates::Floats(floats) => floats.to_string(),
            Coordinates::DateTimes(datetimes) => datetimes.to_string(),
            Coordinates::Strings(strings) => strings.to_string(),
            Coordinates::Mixed(mixed) => {
                let mut parts: Vec<String> = Vec::new();
                let ints_str = mixed.integers.to_string();
                if !ints_str.is_empty() {
                    parts.push(ints_str);
                }
                let floats_str = mixed.floats.to_string();
                if !floats_str.is_empty() {
                    parts.push(floats_str);
                }
                let strings_str = mixed.strings.to_string();
                if !strings_str.is_empty() {
                    parts.push(strings_str);
                }
                let datetimes_str = mixed.datetimes.to_string();
                if !datetimes_str.is_empty() {
                    parts.push(datetimes_str);
                }
                parts.join("/")
            }
        }
    }

    /// Serialize to a human-readable string for ASCII tree output.
    ///
    /// Ranges are written in the `start/to/end` (step-1 or daily) or
    /// `start/to/end/by/step` notation.  Multiple ranges are joined by `|`.
    /// All other variants fall back to `to_string()`.
    pub fn to_ascii_string(&self) -> String {
        match self {
            Coordinates::Integers(ints) => ints.to_ascii_string(),
            Coordinates::DateTimes(dts) => dts.to_ascii_string(),
            other => other.to_string(),
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Coordinates::Empty => 0,
            Coordinates::Integers(ints) => ints.len(),
            Coordinates::Floats(floats) => floats.len(),
            Coordinates::Strings(strings) => strings.len(),
            Coordinates::DateTimes(datetimes) => datetimes.len(),
            Coordinates::Mixed(mixed) => {
                mixed.integers.len()
                    + mixed.floats.len()
                    + mixed.strings.len()
                    + mixed.datetimes.len()
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Attempt to compress coordinate values into a more compact range representation.
    ///
    /// - `Integers(Set)` or `Integers(RangeSet)` → may become `RangeSet` if
    ///   consecutive runs are found that reduce the total number of stored items.
    /// - `DateTimes(List)` or `DateTimes(RangeSet)` → same treatment.
    /// - All other variants are unchanged.
    pub fn try_compress(&mut self) {
        match self {
            Coordinates::Integers(ints) => ints.try_compress_to_ranges(),
            Coordinates::DateTimes(dts) => dts.try_compress_to_ranges(),
            _ => {}
        }
    }

    pub fn contains<T>(&self, value: T) -> bool
    where
        T: Into<CoordinateTypes>,
    {
        let coord_type = value.into();
        match (self, coord_type) {
            (Coordinates::Empty, _) => false,
            (Coordinates::Integers(ints), CoordinateTypes::Integer(val)) => ints.contains(val),
            (Coordinates::DateTimes(datetimes), CoordinateTypes::DateTime(val)) => {
                datetimes.contains(val)
            }
            (Coordinates::Floats(floats), CoordinateTypes::Float(val)) => floats.contains(val),
            (Coordinates::Strings(strings), CoordinateTypes::String(val)) => strings.contains(val),
            (Coordinates::Mixed(mixed), CoordinateTypes::Integer(val)) => {
                mixed.integers.contains(val)
            }
            (Coordinates::Mixed(mixed), CoordinateTypes::Float(val)) => mixed.floats.contains(val),
            (Coordinates::Mixed(mixed), CoordinateTypes::DateTime(val)) => {
                mixed.datetimes.contains(val)
            }
            (Coordinates::Mixed(mixed), CoordinateTypes::String(val)) => {
                mixed.strings.contains(val)
            }
            _ => false,
        }
    }

    fn convert_to_mixed(&mut self) -> &mut Self {
        let mixed = match self {
            Coordinates::Integers(ints) => {
                Box::new(MixedCoordinates { integers: ints.to_owned(), ..Default::default() })
            }
            Coordinates::Floats(floats) => {
                Box::new(MixedCoordinates { floats: floats.to_owned(), ..Default::default() })
            }
            Coordinates::Strings(strings) => {
                Box::new(MixedCoordinates { strings: strings.to_owned(), ..Default::default() })
            }
            Coordinates::DateTimes(datetimes) => {
                Box::new(MixedCoordinates { datetimes: datetimes.to_owned(), ..Default::default() })
            }
            Coordinates::Empty => Box::new(MixedCoordinates::default()),
            Coordinates::Mixed(_) => {
                return self;
            }
        };
        *self = Coordinates::Mixed(mixed);
        self
    }

    fn type_name(&self) -> &'static str {
        match self {
            Coordinates::Empty => "Empty",
            Coordinates::Integers(_) => "Integers",
            Coordinates::Floats(_) => "Floats",
            Coordinates::Strings(_) => "Strings",
            Coordinates::DateTimes(_) => "DateTimes",
            Coordinates::Mixed(_) => "Mixed",
        }
    }

    pub fn intersect(&self, other: &Coordinates) -> IntersectionResult<Coordinates> {
        match (self, other) {
            // Empty
            (Coordinates::Empty, _) => IntersectionResult {
                intersection: Coordinates::Empty,
                only_a: Coordinates::Empty,
                only_b: other.clone(),
            },
            (_, Coordinates::Empty) => IntersectionResult {
                intersection: Coordinates::Empty,
                only_a: self.clone(),
                only_b: Coordinates::Empty,
            },
            // Same-type
            (Coordinates::Integers(a), Coordinates::Integers(b)) => {
                let r = a.intersect(b);
                IntersectionResult {
                    intersection: wrap_ints(r.intersection),
                    only_a: wrap_ints(r.only_a),
                    only_b: wrap_ints(r.only_b),
                }
            }
            (Coordinates::Floats(a), Coordinates::Floats(b)) => {
                let r = a.intersect(b);
                IntersectionResult {
                    intersection: wrap_floats(r.intersection),
                    only_a: wrap_floats(r.only_a),
                    only_b: wrap_floats(r.only_b),
                }
            }
            (Coordinates::DateTimes(a), Coordinates::DateTimes(b)) => {
                let r = a.intersect(b);
                IntersectionResult {
                    intersection: wrap_dts(r.intersection),
                    only_a: wrap_dts(r.only_a),
                    only_b: wrap_dts(r.only_b),
                }
            }
            (Coordinates::Strings(a), Coordinates::Strings(b)) => {
                let r = a.intersect(b);
                IntersectionResult {
                    intersection: wrap_strs(r.intersection),
                    only_a: wrap_strs(r.only_a),
                    only_b: wrap_strs(r.only_b),
                }
            }
            // Mixed on the left
            (Coordinates::Mixed(mixed), Coordinates::Strings(b)) => {
                let r = mixed.strings.intersect(b);
                IntersectionResult {
                    intersection: wrap_strs(r.intersection),
                    only_a: Coordinates::Mixed(Box::new(MixedCoordinates {
                        integers: mixed.integers.clone(),
                        floats: mixed.floats.clone(),
                        strings: r.only_a,
                        datetimes: mixed.datetimes.clone(),
                    })),
                    only_b: wrap_strs(r.only_b),
                }
            }
            (Coordinates::Mixed(mixed), Coordinates::Integers(b)) => {
                let r = mixed.integers.intersect(b);
                IntersectionResult {
                    intersection: wrap_ints(r.intersection),
                    only_a: Coordinates::Mixed(Box::new(MixedCoordinates {
                        integers: r.only_a,
                        floats: mixed.floats.clone(),
                        strings: mixed.strings.clone(),
                        datetimes: mixed.datetimes.clone(),
                    })),
                    only_b: wrap_ints(r.only_b),
                }
            }
            (Coordinates::Mixed(mixed), Coordinates::Floats(b)) => {
                let r = mixed.floats.intersect(b);
                IntersectionResult {
                    intersection: wrap_floats(r.intersection),
                    only_a: Coordinates::Mixed(Box::new(MixedCoordinates {
                        integers: mixed.integers.clone(),
                        floats: r.only_a,
                        strings: mixed.strings.clone(),
                        datetimes: mixed.datetimes.clone(),
                    })),
                    only_b: wrap_floats(r.only_b),
                }
            }
            (Coordinates::Mixed(mixed), Coordinates::DateTimes(b)) => {
                let r = mixed.datetimes.intersect(b);
                IntersectionResult {
                    intersection: wrap_dts(r.intersection),
                    only_a: Coordinates::Mixed(Box::new(MixedCoordinates {
                        integers: mixed.integers.clone(),
                        floats: mixed.floats.clone(),
                        strings: mixed.strings.clone(),
                        datetimes: r.only_a,
                    })),
                    only_b: wrap_dts(r.only_b),
                }
            }
            (Coordinates::Mixed(a), Coordinates::Mixed(b)) => {
                let r_ints = a.integers.intersect(&b.integers);
                let r_floats = a.floats.intersect(&b.floats);
                let r_strs = a.strings.intersect(&b.strings);
                let r_dts = a.datetimes.intersect(&b.datetimes);
                IntersectionResult {
                    intersection: Coordinates::Mixed(Box::new(MixedCoordinates {
                        integers: r_ints.intersection,
                        floats: r_floats.intersection,
                        strings: r_strs.intersection,
                        datetimes: r_dts.intersection,
                    })),
                    only_a: Coordinates::Mixed(Box::new(MixedCoordinates {
                        integers: r_ints.only_a,
                        floats: r_floats.only_a,
                        strings: r_strs.only_a,
                        datetimes: r_dts.only_a,
                    })),
                    only_b: Coordinates::Mixed(Box::new(MixedCoordinates {
                        integers: r_ints.only_b,
                        floats: r_floats.only_b,
                        strings: r_strs.only_b,
                        datetimes: r_dts.only_b,
                    })),
                }
            }
            // Mixed on the right
            (Coordinates::Strings(a), Coordinates::Mixed(mixed)) => {
                let r = a.intersect(&mixed.strings);
                IntersectionResult {
                    intersection: wrap_strs(r.intersection),
                    only_a: wrap_strs(r.only_a),
                    only_b: Coordinates::Mixed(Box::new(MixedCoordinates {
                        integers: mixed.integers.clone(),
                        floats: mixed.floats.clone(),
                        strings: r.only_b,
                        datetimes: mixed.datetimes.clone(),
                    })),
                }
            }
            (Coordinates::Integers(a), Coordinates::Mixed(mixed)) => {
                let r = a.intersect(&mixed.integers);
                IntersectionResult {
                    intersection: wrap_ints(r.intersection),
                    only_a: wrap_ints(r.only_a),
                    only_b: Coordinates::Mixed(Box::new(MixedCoordinates {
                        integers: r.only_b,
                        floats: mixed.floats.clone(),
                        strings: mixed.strings.clone(),
                        datetimes: mixed.datetimes.clone(),
                    })),
                }
            }
            (Coordinates::Floats(a), Coordinates::Mixed(mixed)) => {
                let r = a.intersect(&mixed.floats);
                IntersectionResult {
                    intersection: wrap_floats(r.intersection),
                    only_a: wrap_floats(r.only_a),
                    only_b: Coordinates::Mixed(Box::new(MixedCoordinates {
                        integers: mixed.integers.clone(),
                        floats: r.only_b,
                        strings: mixed.strings.clone(),
                        datetimes: mixed.datetimes.clone(),
                    })),
                }
            }
            (Coordinates::DateTimes(a), Coordinates::Mixed(mixed)) => {
                let r = a.intersect(&mixed.datetimes);
                IntersectionResult {
                    intersection: wrap_dts(r.intersection),
                    only_a: wrap_dts(r.only_a),
                    only_b: Coordinates::Mixed(Box::new(MixedCoordinates {
                        integers: mixed.integers.clone(),
                        floats: mixed.floats.clone(),
                        strings: mixed.strings.clone(),
                        datetimes: r.only_b,
                    })),
                }
            }
            // Integer dates (YYYYMMDD, e.g. from fdb-scanner JSON) vs datetime
            // values (e.g. a date-like selection string, which from_string
            // auto-detects as DateTimes). Datetimes at midnight are compared as
            // YYYYMMDD integers; a datetime with a time-of-day never matches an
            // integer date and stays in its own side's remainder. Each side of the
            // result keeps its own original type.
            (Coordinates::Integers(a), Coordinates::DateTimes(b)) => {
                let (b_ints, b_timed) = split_midnight_dts(b);
                if b_ints.len() == 0 {
                    return IntersectionResult {
                        intersection: Coordinates::Empty,
                        only_a: self.clone(),
                        only_b: other.clone(),
                    };
                }
                let r = a.intersect(&b_ints);
                let mut only_b = ints_as_dts(&r.only_b);
                only_b.extend(&b_timed);
                IntersectionResult {
                    intersection: wrap_ints(r.intersection),
                    only_a: wrap_ints(r.only_a),
                    only_b,
                }
            }
            (Coordinates::DateTimes(a), Coordinates::Integers(b)) => {
                let (a_ints, a_timed) = split_midnight_dts(a);
                if a_ints.len() == 0 {
                    return IntersectionResult {
                        intersection: Coordinates::Empty,
                        only_a: self.clone(),
                        only_b: other.clone(),
                    };
                }
                let r = a_ints.intersect(b);
                let mut only_a = ints_as_dts(&r.only_a);
                only_a.extend(&a_timed);
                IntersectionResult {
                    intersection: ints_as_dts(&r.intersection),
                    only_a,
                    only_b: wrap_ints(r.only_b),
                }
            }
            // Type mismatch: no overlap (e.g. Integers vs Strings)
            _ => IntersectionResult {
                intersection: Coordinates::Empty,
                only_a: self.clone(),
                only_b: other.clone(),
            },
        }
    }

    /// Intersection used by `select`, which also matches text against typed values.
    ///
    /// Python's `from_datacube` can store list items as text (`"167"`, `"1.5"`,
    /// `"2024-01-01 00:00:00"`), while `select` reads every request with
    /// `Coordinates::from_string`, so the same value can differ in type.
    /// When one side is `Strings` and the other is `Integers`, `Floats` or `DateTimes`,
    /// a text value matches when `from_string` applied to that single text gives a value
    /// that `intersect` would find in the other side (so the Integers/DateTimes date
    /// bridge applies too). Each text is parsed once and checked by membership, without
    /// enumerating ranges. Text that `from_string` does not
    /// read as one plain value (it contains "/" or "|", is a range, or stays text, such
    /// as "0001") is only compared literally, so it never matches a typed value.
    ///
    /// `intersection` holds the matching values of `self` (in its own type and form),
    /// `only_a` the unmatched values of `self`, `only_b` the unmatched values of `other`.
    /// Every other pair of types returns exactly what `intersect` returns.
    pub fn intersect_for_select(&self, other: &Coordinates) -> IntersectionResult<Coordinates> {
        match (self, other) {
            (
                Coordinates::Strings(texts),
                typed @ (Coordinates::Integers(_)
                | Coordinates::Floats(_)
                | Coordinates::DateTimes(_)),
            ) => {
                let m = match_texts_to_typed(texts, typed);
                IntersectionResult {
                    intersection: wrap_strs(m.matched_texts),
                    only_a: wrap_strs(m.unmatched_texts),
                    only_b: m.typed_rest,
                }
            }
            (
                typed @ (Coordinates::Integers(_)
                | Coordinates::Floats(_)
                | Coordinates::DateTimes(_)),
                Coordinates::Strings(texts),
            ) => {
                let m = match_texts_to_typed(texts, typed);
                IntersectionResult {
                    intersection: m.matched_typed,
                    only_a: m.typed_rest,
                    only_b: wrap_strs(m.unmatched_texts),
                }
            }
            _ => self.intersect(other),
        }
    }

    pub fn hash(&self, hasher: &mut std::collections::hash_map::DefaultHasher) {
        match self {
            Coordinates::Empty => {
                "empty".hash(hasher);
                0.hash(hasher);
            }
            Coordinates::Integers(ints) => {
                ints.hash(hasher);
            }
            Coordinates::Floats(floats) => {
                floats.hash(hasher);
            }
            Coordinates::Strings(strings) => {
                strings.hash(hasher);
            }
            Coordinates::Mixed(mixed) => {
                "mixed".hash(hasher);
                mixed.integers.hash(hasher);
                mixed.floats.hash(hasher);
                mixed.strings.hash(hasher);
                mixed.datetimes.hash(hasher);
            }
            Coordinates::DateTimes(datetimes) => {
                datetimes.hash(hasher);
            }
        }
    }
}

impl Default for Coordinates {
    fn default() -> Self {
        Self::new()
    }
}

/// Parse the human-readable ASCII range notation produced by `to_ascii_string`.
///
/// Supported forms (one or more items joined by `|`):
/// - Integer singleton:               `7`
/// - Integer step-1 range:            `1/to/10`
/// - Integer stepped range:           `0/to/10/by/2`
/// - DateTime singleton:              `2020-01-01T00:00:00`
/// - DateTime daily range:            `2020-01-01T00:00:00/to/2020-01-10T00:00:00`
/// - DateTime range with step:        `2020-01-01T00:00:00/to/2020-01-10T00:00:00/by/3600s`
///
/// Returns `None` if the input doesn't match this grammar at all (so the
/// caller can fall through to other parsers).
fn parse_ascii_range_notation(s: &str) -> Option<Coordinates> {
    use chrono::Duration;
    use datetime::{DateTimeCoordinates, DateTimeRange};
    use integers::{IntegerCoordinates, IntegerRange};
    use tiny_vec::TinyVec;

    // Each `|`-separated segment is one range or singleton.
    let segments: Vec<&str> = s.split('|').collect();

    enum Item {
        Int(IntegerRange),
        Dt(DateTimeRange),
    }

    let mut items: Vec<Item> = Vec::new();

    for seg in &segments {
        // Does this segment contain `/to/`?
        if let Some(to_pos) = seg.find("/to/") {
            let start_str = &seg[..to_pos];
            let rest = &seg[to_pos + 4..]; // after "/to/"

            // Check for optional `/by/<step>` suffix
            let (end_str, step_str) = if let Some(by_pos) = rest.find("/by/") {
                (&rest[..by_pos], Some(&rest[by_pos + 4..]))
            } else {
                (rest, None)
            };

            // Try integer range
            if let (Ok(start), Ok(end)) = (start_str.parse::<i32>(), end_str.parse::<i32>()) {
                let step: i32 = if let Some(ss) = step_str { ss.parse().ok()? } else { 1 };
                if step <= 0 || step > u16::MAX as i32 || start > end {
                    return None;
                }
                items.push(Item::Int(IntegerRange::new(start, end, step as u16)));
                continue;
            }

            // Try datetime range
            let start_dt = DateTimeCoordinates::parse_from_str(start_str)?;
            let end_dt = DateTimeCoordinates::parse_from_str(end_str)?;
            let step_dur = if let Some(ss) = step_str {
                parse_duration_str(ss)?
            } else {
                Duration::days(1) // default step for datetime ranges
            };
            if start_dt > end_dt || step_dur <= Duration::zero() {
                return None;
            }
            items.push(Item::Dt(DateTimeRange::new(start_dt, end_dt, step_dur)));
        } else {
            // No `/to/` — must be a singleton.
            // Try integer first
            if let Ok(v) = seg.parse::<i32>() {
                items.push(Item::Int(IntegerRange::new_step1(v, v)));
                continue;
            }
            // Try datetime
            if let Some(dt) = DateTimeCoordinates::parse_from_str(seg) {
                items.push(Item::Dt(DateTimeRange::new(dt, dt, Duration::seconds(1))));
                continue;
            }
            // Unknown token — fall through to generic parser
            return None;
        }
    }

    if items.is_empty() {
        return None;
    }

    // All items must be the same type (Int or Dt).
    let all_int = items.iter().all(|it| matches!(it, Item::Int(_)));
    let all_dt = items.iter().all(|it| matches!(it, Item::Dt(_)));

    if all_int {
        let mut ranges: TinyVec<IntegerRange, 2> = TinyVec::new();
        for it in items {
            if let Item::Int(r) = it {
                ranges.push(r);
            }
        }
        Some(Coordinates::Integers(IntegerCoordinates::RangeSet(ranges)))
    } else if all_dt {
        let mut ranges: TinyVec<DateTimeRange, 2> = TinyVec::new();
        for it in items {
            if let Item::Dt(r) = it {
                ranges.push(r);
            }
        }
        Some(Coordinates::DateTimes(DateTimeCoordinates::RangeSet(ranges)))
    } else {
        // Mixed int/datetime — shouldn't occur in practice; fall through.
        None
    }
}

/// Parse a duration string of the form `<secs>s` (e.g. `"86400s"`, `"3600s"`).
fn parse_duration_str(s: &str) -> Option<chrono::Duration> {
    let s = s.trim();
    if let Some(num) = s.strip_suffix('s') {
        let secs: i64 = num.parse().ok()?;
        Some(chrono::Duration::seconds(secs))
    } else {
        None
    }
}
fn looks_like_integer_rangeset(s: &str) -> bool {
    s.split('/').all(|part| {
        let segs: Vec<&str> = part.splitn(3, ':').collect();
        segs.len() == 3 && segs.iter().all(|seg| seg.parse::<i32>().is_ok())
    })
}

/// Returns `true` if the token looks like a date or datetime string that should
/// be parsed as `DateTimeCoordinates` rather than as a plain integer or string.
///
/// Recognised patterns (conservative — avoids false positives on step values,
/// param codes, etc.):
///
/// | Pattern                  | Example              | Criterion                                    |
/// |--------------------------|----------------------|----------------------------------------------|
/// | `YYYYMMDD` (8 digits)    | `"20200101"`         | Valid calendar date; year 1900–2100           |
/// | `YYYY-MM-DD`             | `"2020-01-01"`       | Dashes at positions 4 and 7                  |
/// | `YYYYMMDDTHHmm` (13)     | `"20200101T0000"`    | `T` at position 8, all else alphanumeric     |
/// | ISO datetime `YYYY-MM-DDTHH:MM` | `"2020-01-01T00:00"` | Dash at 4, `T` at 10              |
fn looks_like_date_or_datetime(s: &str) -> bool {
    let b = s.as_bytes();
    let len = b.len();

    // YYYYMMDD — 8 ASCII digits, must be a plausible calendar date
    if len == 8 && b.iter().all(|c| c.is_ascii_digit()) {
        if let Ok(v) = s.parse::<i32>() {
            let year = v / 10000;
            let month = (v % 10000) / 100;
            let day = v % 100;
            return year >= 1900
                && year <= 2100
                && month >= 1
                && month <= 12
                && day >= 1
                && day <= 31;
        }
    }

    // YYYY-MM-DD... (ISO date or datetime with dashes)
    if len >= 10 && b[4] == b'-' && b[7] == b'-' {
        return true;
    }

    // YYYYMMDDTHHmm (13 chars, T at position 8)
    if len == 13
        && b[8] == b'T'
        && b[..8].iter().all(|c| c.is_ascii_digit())
        && b[9..].iter().all(|c| c.is_ascii_digit())
    {
        return true;
    }

    // YYYYMMDDTHHmmSS (15 chars, T at position 8)
    if len == 15
        && b[8] == b'T'
        && b[..8].iter().all(|c| c.is_ascii_digit())
        && b[9..].iter().all(|c| c.is_ascii_digit())
    {
        return true;
    }

    false
}

/// Parse a string of the form `"start:step:end/start:step:end/..."` into
/// `Coordinates::Integers(RangeSet(...))`.
fn parse_integer_rangeset_str(s: &str) -> Option<Coordinates> {
    use integers::IntegerRange;
    use tiny_vec::TinyVec;

    let mut ranges: TinyVec<IntegerRange, 2> = TinyVec::new();
    for part in s.split('/') {
        let segs: Vec<&str> = part.splitn(3, ':').collect();
        if segs.len() != 3 {
            return None;
        }
        let start: i32 = segs[0].parse().ok()?;
        let step: i32 = segs[1].parse().ok()?;
        let end: i32 = segs[2].parse().ok()?;
        if step <= 0 || step > u16::MAX as i32 || start > end {
            return None;
        }
        ranges.push(IntegerRange::new(start, end, step as u16));
    }
    if ranges.is_empty() {
        return None;
    }
    Some(Coordinates::Integers(integers::IntegerCoordinates::RangeSet(ranges)))
}

// ------------- Intersection ------------------

fn wrap_ints(c: integers::IntegerCoordinates) -> Coordinates {
    if c.len() == 0 { Coordinates::Empty } else { Coordinates::Integers(c) }
}

fn wrap_strs(c: strings::StringCoordinates) -> Coordinates {
    if c.len() == 0 { Coordinates::Empty } else { Coordinates::Strings(c) }
}

/// Split datetimes into the midnight ones as YYYYMMDD integers and the ones with a
/// time-of-day (which cannot equal a plain integer date) as DateTimes.
fn split_midnight_dts(d: &datetime::DateTimeCoordinates) -> (IntegerCoordinates, Coordinates) {
    let values: Vec<NaiveDateTime> = match d {
        datetime::DateTimeCoordinates::List(l) => l.iter().copied().collect(),
        datetime::DateTimeCoordinates::RangeSet(rs) => rs.iter().flat_map(|r| r.iter()).collect(),
    };
    let mut midnight = IntegerCoordinates::default();
    let mut timed = datetime::DateTimeCoordinates::default();
    for v in values {
        match dt_as_yyyymmdd(v) {
            Some(date) => midnight.append(date),
            None => timed.append(v),
        }
    }
    (midnight, wrap_dts(timed))
}

/// YYYYMMDD integers back to datetimes (values that are not valid dates are dropped).
fn ints_as_dts(i: &IntegerCoordinates) -> Coordinates {
    let mut out = datetime::DateTimeCoordinates::default();
    let values: Vec<i32> = match i {
        IntegerCoordinates::Set(s) => s.iter().copied().collect(),
        IntegerCoordinates::RangeSet(rs) => rs.iter().flat_map(|r| r.iter()).collect(),
    };
    for v in values {
        if let Some(dt) = datetime::DateTimeCoordinates::parse_from_str(&v.to_string()) {
            out.append(dt);
        }
    }
    wrap_dts(out)
}

fn wrap_dts(c: datetime::DateTimeCoordinates) -> Coordinates {
    if c.len() == 0 { Coordinates::Empty } else { Coordinates::DateTimes(c) }
}

fn wrap_floats(c: floats::FloatCoordinates) -> Coordinates {
    if c.len() == 0 { Coordinates::Empty } else { Coordinates::Floats(c) }
}

/// One value read from a stored text, or a typed value matched by it.
enum SingleValue {
    Int(i32),
    Float(f64),
    DateTime(NaiveDateTime),
}

/// Read one stored text value the way `select` reads a request. Returns `None` unless it
/// gives exactly one plain integer, float or datetime (no "/" list, "|" or range syntax).
fn parse_single_text_value(text: &str) -> Option<SingleValue> {
    if text.contains('/') || text.contains('|') {
        return None;
    }
    match Coordinates::from_string(text) {
        Coordinates::Integers(IntegerCoordinates::Set(s)) if s.len() == 1 => {
            s.iter().next().map(|v| SingleValue::Int(*v))
        }
        Coordinates::Floats(FloatCoordinates::List(l)) if l.len() == 1 => {
            l.iter().next().map(|v| SingleValue::Float(*v))
        }
        Coordinates::DateTimes(DateTimeCoordinates::List(l)) if l.len() == 1 => {
            l.iter().next().map(|v| SingleValue::DateTime(*v))
        }
        _ => None,
    }
}

/// A datetime at midnight as a YYYYMMDD integer (None if it has a time-of-day).
fn dt_as_yyyymmdd(d: NaiveDateTime) -> Option<i32> {
    use chrono::{Datelike, Timelike};
    if d.hour() != 0 || d.minute() != 0 || d.second() != 0 {
        return None;
    }
    Some(d.year() * 10_000 + d.month() as i32 * 100 + d.day() as i32)
}

/// Membership tests of single values in the typed side, with the lookup tables built once.
struct TypedLookup<'a> {
    typed: &'a Coordinates,
    float_bits: std::collections::HashSet<u64>,
    dt_values: std::collections::HashSet<NaiveDateTime>,
}

impl<'a> TypedLookup<'a> {
    fn new(typed: &'a Coordinates) -> Self {
        let mut float_bits = std::collections::HashSet::new();
        let mut dt_values = std::collections::HashSet::new();
        match typed {
            Coordinates::Floats(FloatCoordinates::List(l)) => {
                float_bits.extend(l.iter().map(|v| v.to_bits()));
            }
            Coordinates::DateTimes(DateTimeCoordinates::List(l)) => {
                dt_values.extend(l.iter().copied());
            }
            _ => {}
        }
        TypedLookup { typed, float_bits, dt_values }
    }

    fn contains_dt(&self, d: NaiveDateTime) -> bool {
        match self.typed {
            Coordinates::DateTimes(DateTimeCoordinates::RangeSet(rs)) => {
                rs.iter().any(|r| r.contains(d))
            }
            _ => self.dt_values.contains(&d),
        }
    }

    /// The typed value that `value` matches, if any. Same pairs as `Coordinates::intersect`,
    /// including the Integers<->DateTimes (YYYYMMDD) bridge.
    fn hit(&self, value: &SingleValue) -> Option<SingleValue> {
        match (self.typed, value) {
            (Coordinates::Integers(ints), SingleValue::Int(v)) => {
                ints.contains(*v).then(|| SingleValue::Int(*v))
            }
            (Coordinates::Integers(ints), SingleValue::DateTime(d)) => {
                let v = dt_as_yyyymmdd(*d)?;
                ints.contains(v).then(|| SingleValue::Int(v))
            }
            (Coordinates::Floats(_), SingleValue::Float(f)) => {
                self.float_bits.contains(&f.to_bits()).then(|| SingleValue::Float(*f))
            }
            (Coordinates::DateTimes(_), SingleValue::DateTime(d)) => {
                self.contains_dt(*d).then(|| SingleValue::DateTime(*d))
            }
            (Coordinates::DateTimes(_), SingleValue::Int(v)) => {
                // Only a midnight date equals an integer date.
                let d = DateTimeCoordinates::parse_from_str(&v.to_string())?;
                if dt_as_yyyymmdd(d)? != *v {
                    return None;
                }
                self.contains_dt(d).then(|| SingleValue::DateTime(d))
            }
            _ => None,
        }
    }
}

/// `ranges` without the given sorted, distinct `values`; the ranges are split, never enumerated.
fn ranges_minus_values(
    ranges: &tiny_vec::TinyVec<integers::IntegerRange, 2>,
    values: &[i32],
) -> IntegerCoordinates {
    use integers::IntegerRange;
    let mut out: tiny_vec::TinyVec<IntegerRange, 2> = tiny_vec::TinyVec::new();
    for r in ranges.iter() {
        let step = r.step_size() as i64;
        let mut next = r.start as i64;
        for &v in values.iter().filter(|&&v| r.contains(v)) {
            let v = v as i64;
            if v > next {
                out.push(IntegerRange::new(next as i32, (v - step) as i32, r.step.get()));
            }
            next = v + step;
        }
        if next <= r.end as i64 {
            out.push(IntegerRange::new(next as i32, r.end, r.step.get()));
        }
    }
    IntegerCoordinates::RangeSet(out)
}

/// Result of matching text values against typed (non-text) coordinates.
struct TextTypedMatch {
    matched_texts: StringCoordinates,
    unmatched_texts: StringCoordinates,
    /// Values of the typed side matched by at least one text (typed side's own type).
    matched_typed: Coordinates,
    /// Values of the typed side not matched by any text (typed side's own type).
    typed_rest: Coordinates,
}

/// Parse each stored text once and test it against `typed` by membership. The matched
/// typed values are collected without duplicates, and the typed remainder costs at most one
/// same-type `intersect` (none for integer ranges, which are split instead of enumerated).
fn match_texts_to_typed(texts: &StringCoordinates, typed: &Coordinates) -> TextTypedMatch {
    let lookup = TypedLookup::new(typed);
    let mut matched_texts = StringCoordinates::default();
    let mut unmatched_texts = StringCoordinates::default();
    let mut hit_ints: Vec<i32> = Vec::new();
    let mut hit_floats = std::collections::HashSet::new();
    let mut hit_dts = std::collections::HashSet::new();

    let StringCoordinates::Set(set) = texts;
    for text in set.iter() {
        let text = text.to_string();
        match parse_single_text_value(&text).and_then(|v| lookup.hit(&v)) {
            Some(hit) => {
                match hit {
                    SingleValue::Int(v) => hit_ints.push(v),
                    SingleValue::Float(f) => {
                        hit_floats.insert(f.to_bits());
                    }
                    SingleValue::DateTime(d) => {
                        hit_dts.insert(d);
                    }
                }
                matched_texts.append(text);
            }
            None => unmatched_texts.append(text),
        }
    }

    hit_ints.sort_unstable();
    hit_ints.dedup();
    let (matched_typed, typed_rest) = if matched_texts.len() == 0 {
        (Coordinates::Empty, typed.clone())
    } else {
        match typed {
            Coordinates::Integers(ints) => {
                let mut matched = IntegerCoordinates::default();
                hit_ints.iter().for_each(|&v| matched.append(v));
                let matched = Coordinates::Integers(matched);
                let rest = match ints {
                    IntegerCoordinates::RangeSet(ranges) => {
                        wrap_ints(ranges_minus_values(ranges, &hit_ints))
                    }
                    IntegerCoordinates::Set(_) => typed.intersect(&matched).only_a,
                };
                (matched, rest)
            }
            Coordinates::Floats(FloatCoordinates::List(l)) => {
                // Keep the typed side's own order.
                let mut matched = FloatCoordinates::default();
                for v in l.iter().filter(|v| hit_floats.remove(&v.to_bits())) {
                    matched.append(*v);
                }
                let matched = Coordinates::Floats(matched);
                let rest = typed.intersect(&matched).only_a;
                (matched, rest)
            }
            Coordinates::DateTimes(dts) => {
                let mut matched = DateTimeCoordinates::default();
                match dts {
                    DateTimeCoordinates::List(l) => {
                        for v in l.iter().filter(|v| hit_dts.remove(*v)) {
                            matched.append(*v);
                        }
                    }
                    DateTimeCoordinates::RangeSet(_) => {
                        let mut sorted: Vec<NaiveDateTime> = hit_dts.into_iter().collect();
                        sorted.sort_unstable();
                        sorted.into_iter().for_each(|v| matched.append(v));
                    }
                }
                let matched = Coordinates::DateTimes(matched);
                let rest = typed.intersect(&matched).only_a;
                (matched, rest)
            }
            _ => (Coordinates::Empty, typed.clone()),
        }
    };
    TextTypedMatch { matched_texts, unmatched_texts, matched_typed, typed_rest }
}

#[derive(Debug, Clone, PartialEq)]
pub struct IntersectionResult<T> {
    pub intersection: T,
    pub only_a: T,
    pub only_b: T,
}

impl<T, const CAP: usize> TinyOrderedSet<T, CAP>
where
    T: Ord + Clone,
{
    pub fn intersect(&self, other: &Self) -> IntersectionResult<Self> {
        let mut intersection = Self::new();
        let mut only_a = Self::new();
        let mut only_b = Self::new();

        let mut iter_a = self.iter().peekable();
        let mut iter_b = other.iter().peekable();

        loop {
            match (iter_a.peek(), iter_b.peek()) {
                (Some(&a), Some(&b)) => match a.cmp(b) {
                    std::cmp::Ordering::Equal => {
                        intersection.insert(a.clone());
                        iter_a.next();
                        iter_b.next();
                    }
                    std::cmp::Ordering::Less => {
                        only_a.insert(a.clone());
                        iter_a.next();
                    }
                    std::cmp::Ordering::Greater => {
                        only_b.insert(b.clone());
                        iter_b.next();
                    }
                },
                (Some(&a), None) => {
                    only_a.insert(a.clone());
                    iter_a.next();
                }
                (None, Some(&b)) => {
                    only_b.insert(b.clone());
                    iter_b.next();
                }
                (None, None) => break,
            }
        }

        IntersectionResult { intersection, only_a, only_b }
    }
}

impl Coordinates {
    pub fn from_intersection(result: IntersectionResult<Coordinates>) -> Coordinates {
        let mut coords = result.intersection;
        coords.extend(&result.only_a);
        coords.extend(&result.only_b);
        coords
    }

    pub fn merge_coords(&mut self, other_coords: &Coordinates) -> Coordinates {
        let intersection_result = self.intersect(other_coords);
        Coordinates::from_intersection(intersection_result)
    }

    /// Return every individual coordinate value as a `String`, in sorted ascending order.
    ///
    /// For `Integers`, values are formatted as decimal strings.
    /// For `Strings`, values are returned as-is.
    /// `Empty` and `Mixed` return an empty `Vec` (Mixed is not supported for per-coord mapping).
    pub fn iter_sorted_strings(&self) -> Vec<String> {
        match self {
            Coordinates::Empty => vec![],
            Coordinates::Integers(ints) => match ints {
                integers::IntegerCoordinates::Set(set) => {
                    set.iter().map(|v| v.to_string()).collect()
                }
                integers::IntegerCoordinates::RangeSet(_) => vec![],
            },
            Coordinates::Strings(strings) => match strings {
                strings::StringCoordinates::Set(set) => set.iter().map(|v| v.to_string()).collect(),
            },
            Coordinates::Floats(floats) => match floats {
                floats::FloatCoordinates::List(list) => {
                    list.iter().map(|v| v.to_string()).collect()
                }
            },
            Coordinates::DateTimes(dts) => match dts {
                datetime::DateTimeCoordinates::List(list) => {
                    list.iter().map(|v| v.format("%Y%m%dT%H%M").to_string()).collect()
                }
                datetime::DateTimeCoordinates::RangeSet(ranges) => ranges
                    .iter()
                    .flat_map(|r| r.iter())
                    .map(|v| v.format("%Y%m%dT%H%M").to_string())
                    .collect(),
            },
            Coordinates::Mixed(_) => vec![],
        }
    }

    /// Return the 0-based sorted position of the coordinate whose string representation
    /// equals `value_str`, or `None` if not found.
    pub fn coord_index_of(&self, value_str: &str) -> Option<usize> {
        self.iter_sorted_strings().iter().position(|v| v == value_str)
    }

    /// Split this `Coordinates` into a `Vec` of single-value `Coordinates`, one per
    /// element in sorted coordinate order.
    ///
    /// Only fully-enumerable variants are supported: `Integers(Set)`, `Strings(Set)`.
    /// For `RangeSet`, `Mixed`, `DateTime`, `Floats`, and `Empty`, returns an empty `Vec`.
    ///
    /// Used by `partition_by_metadata` to align per-coordinate metadata values with
    /// the individual coordinates of a merged node.
    pub fn split_into_singles(&self) -> Vec<Coordinates> {
        match self {
            Coordinates::Strings(_) => self
                .iter_sorted_strings()
                .into_iter()
                .map(|s| Coordinates::from(s.as_str()))
                .collect(),
            Coordinates::Integers(integers::IntegerCoordinates::Set(_)) => self
                .iter_sorted_strings()
                .into_iter()
                .filter_map(|s| s.parse::<i32>().ok())
                .map(Coordinates::from)
                .collect(),
            Coordinates::DateTimes(datetime::DateTimeCoordinates::List(list)) => {
                list.iter().copied().map(Coordinates::from).collect()
            }
            _ => vec![],
        }
    }

    /// Serialize coordinates into a serde_json::Value using native JSON types
    pub fn to_json_value(&self) -> serde_json::Value {
        use serde_json::{Number, Value};

        match self {
            Coordinates::Empty => Value::Array(vec![]),
            Coordinates::Integers(ints) => match ints {
                integers::IntegerCoordinates::Set(set) => {
                    let vals: Vec<Value> =
                        set.iter().map(|v| Value::Number(Number::from(*v as i64))).collect();
                    Value::Array(vals)
                }
                integers::IntegerCoordinates::RangeSet(_) => Value::String(ints.to_string()),
            },
            Coordinates::Floats(floats) => match floats {
                floats::FloatCoordinates::List(list) => {
                    let vals: Vec<Value> = list
                        .iter()
                        .map(|f| {
                            serde_json::Number::from_f64(*f)
                                .map(Value::Number)
                                .unwrap_or(Value::Null)
                        })
                        .collect();
                    Value::Array(vals)
                }
            },
            Coordinates::Strings(strings) => match strings {
                strings::StringCoordinates::Set(list) => {
                    let vals: Vec<Value> =
                        list.iter().map(|s| Value::String(s.to_string())).collect();
                    Value::Array(vals)
                }
            },
            Coordinates::Mixed(boxed) => {
                let mut map = serde_json::Map::new();

                match &boxed.integers {
                    integers::IntegerCoordinates::Set(set) => {
                        if set.len() > 0 {
                            let vals: Vec<Value> = set
                                .iter()
                                .map(|v| Value::Number(Number::from(*v as i64)))
                                .collect();
                            map.insert("ints".to_string(), Value::Array(vals));
                        }
                    }
                    integers::IntegerCoordinates::RangeSet(_) => {
                        // fallback to textual form
                    }
                }

                match &boxed.floats {
                    floats::FloatCoordinates::List(list) => {
                        if list.len() > 0 {
                            let vals: Vec<Value> = list
                                .iter()
                                .map(|f| {
                                    serde_json::Number::from_f64(*f)
                                        .map(Value::Number)
                                        .unwrap_or(Value::Null)
                                })
                                .collect();
                            map.insert("floats".to_string(), Value::Array(vals));
                        }
                    }
                }

                match &boxed.strings {
                    strings::StringCoordinates::Set(list) => {
                        if list.len() > 0 {
                            let vals: Vec<Value> =
                                list.iter().map(|s| Value::String(s.to_string())).collect();
                            map.insert("strings".to_string(), Value::Array(vals));
                        }
                    }
                }

                match &boxed.datetimes {
                    datetime::DateTimeCoordinates::List(list) => {
                        if list.len() > 0 {
                            let vals: Vec<Value> = list
                                .iter()
                                .map(|dt: &NaiveDateTime| {
                                    // Serialize NaiveDateTime as an ISO-like string without timezone.
                                    Value::String(dt.format("%Y%m%dT%H%M").to_string())
                                })
                                .collect();
                            map.insert("datetimes".to_string(), Value::Array(vals));
                        }
                    }
                    datetime::DateTimeCoordinates::RangeSet(_) => {
                        // fallback to textual form
                        if boxed.datetimes.len() > 0 {
                            map.insert(
                                "datetimes".to_string(),
                                Value::String(boxed.datetimes.to_string()),
                            );
                        }
                    }
                }

                Value::Object(map)
            }
            Coordinates::DateTimes(coords) => match coords {
                datetime::DateTimeCoordinates::List(list) => {
                    let vals: Vec<Value> = list
                        .iter()
                        .map(|dt: &NaiveDateTime| {
                            Value::String(dt.format("%Y%m%dT%H%M").to_string())
                        })
                        .collect();
                    Value::Array(vals)
                }
                datetime::DateTimeCoordinates::RangeSet(_) => Value::String(coords.to_string()),
            },
        }
    }

    /// Deserialize coordinates from a serde_json::Value produced by `to_json_value`.
    ///
    /// No type is recorded here, so the types are guessed from the values: integer arrays
    /// give Integers, arrays with a float give Floats, and string arrays give DateTimes when
    /// every string parses as a date and Strings otherwise. Use `from_json_value_typed` when
    /// the JSON records the type.
    pub fn from_json_value(value: &serde_json::Value) -> Result<Coordinates, String> {
        Self::from_json_value_typed(value, None)
    }

    /// Deserialize coordinates from a serde_json::Value produced by `to_json_value`, using the
    /// recorded type `dtype` (one of "str", "int64", "float64", "datetime" or "mixed", as
    /// written by `to_tree_json`) when it is given.
    ///
    /// With a known `dtype` the values are read as that type and nothing is guessed: "str"
    /// keeps text as text, "datetime" accepts `YYYYMMDD`, `YYYYMMDDTHHMM`, ISO text and the
    /// machine range form, "int64" also accepts the integer range text. If the value does not
    /// fit the recorded type, or `dtype` is `None` or unknown, the types are guessed as in
    /// `from_json_value`.
    pub fn from_json_value_typed(
        value: &serde_json::Value,
        dtype: Option<&str>,
    ) -> Result<Coordinates, String> {
        if let Some(coords) = dtype.and_then(|d| Self::from_json_value_as(value, d)) {
            return Ok(coords);
        }
        Self::guess_from_json_value(value)
    }

    /// Read `value` as the recorded type `dtype`. Returns `None` if the value does not fit it.
    fn from_json_value_as(value: &serde_json::Value, dtype: &str) -> Option<Coordinates> {
        use serde_json::Value;

        match (dtype, value) {
            (_, Value::Null) => Some(Coordinates::Empty),
            (_, Value::Array(arr)) if arr.is_empty() => Some(Coordinates::Empty),
            ("str", Value::Array(arr)) => {
                let mut sc = strings::StringCoordinates::default();
                for v in arr.iter() {
                    sc.append(v.as_str()?.to_string());
                }
                Some(Coordinates::Strings(sc))
            }
            ("str", Value::String(s)) => {
                let mut sc = strings::StringCoordinates::default();
                sc.append(s.to_string());
                Some(Coordinates::Strings(sc))
            }
            ("int64", Value::Array(arr)) => {
                let mut coords = integers::IntegerCoordinates::default();
                for v in arr.iter() {
                    coords.append(v.as_i64()? as i32);
                }
                Some(Coordinates::Integers(coords))
            }
            ("int64", Value::String(s)) => match Coordinates::from_string(s) {
                coords @ Coordinates::Integers(_) => Some(coords),
                _ => None,
            },
            ("float64", Value::Array(arr)) => {
                let mut coords = floats::FloatCoordinates::default();
                if let floats::FloatCoordinates::List(list) = &mut coords {
                    for v in arr.iter() {
                        match v {
                            Value::Number(n) => list.push(n.as_f64()?),
                            _ => return None,
                        }
                    }
                }
                Some(Coordinates::Floats(coords))
            }
            ("datetime", Value::Array(arr)) => {
                let mut dts = datetime::DateTimeCoordinates::default();
                for v in arr.iter() {
                    dts.append(datetime::DateTimeCoordinates::parse_from_str(v.as_str()?)?);
                }
                Some(Coordinates::DateTimes(dts))
            }
            ("datetime", Value::String(s)) => {
                if let Some(ranges) = datetime::DateTimeCoordinates::parse_range_from_str(s) {
                    return Some(Coordinates::DateTimes(ranges));
                }
                match Coordinates::from_string(s) {
                    coords @ Coordinates::DateTimes(_) => Some(coords),
                    _ => None,
                }
            }
            ("mixed", Value::Object(map)) => Some(Self::mixed_from_json_map(map)),
            _ => None,
        }
    }

    /// Build `Mixed` coordinates from an object with the per-type keys `ints`, `floats`,
    /// `strings` and `datetimes`, as written by `to_json_value`.
    fn mixed_from_json_map(map: &serde_json::Map<String, serde_json::Value>) -> Coordinates {
        use serde_json::Value;

        let mut mixed = MixedCoordinates::default();

        if let Some(Value::Array(arr)) = map.get("ints") {
            for val in arr.iter() {
                if let Value::Number(n) = val {
                    if let Some(i) = n.as_i64() {
                        mixed.integers.append(i as i32);
                    }
                }
            }
        }

        if let Some(Value::Array(arr)) = map.get("floats") {
            if let floats::FloatCoordinates::List(list) = &mut mixed.floats {
                for val in arr.iter() {
                    if let Value::Number(n) = val {
                        if let Some(f) = n.as_f64() {
                            list.push(f);
                        }
                    }
                }
            }
        }

        if let Some(Value::Array(arr)) = map.get("strings") {
            for val in arr.iter() {
                if let Value::String(s) = val {
                    mixed.strings.append(s.to_string());
                }
            }
        }

        match map.get("datetimes") {
            Some(Value::Array(arr)) => {
                for val in arr.iter() {
                    if let Some(dt) =
                        val.as_str().and_then(datetime::DateTimeCoordinates::parse_from_str)
                    {
                        mixed.datetimes.append(dt);
                    }
                }
            }
            Some(Value::String(s)) => {
                if let Some(ranges) = datetime::DateTimeCoordinates::parse_range_from_str(s) {
                    mixed.datetimes = ranges;
                }
            }
            _ => {}
        }

        Coordinates::Mixed(Box::new(mixed))
    }

    /// Deserialize coordinates without a recorded type, guessing it from the values.
    fn guess_from_json_value(value: &serde_json::Value) -> Result<Coordinates, String> {
        use serde_json::Value;

        match value {
            Value::Array(arr) => {
                if arr.is_empty() {
                    return Ok(Coordinates::Empty);
                }

                // Check element types: integers, floats, or strings
                let mut all_int = true;
                let mut any_float = false;
                let mut all_string = true;

                for v in arr.iter() {
                    match v {
                        Value::Number(n) => {
                            all_string = false;
                            if n.as_i64().is_none() {
                                all_int = false;
                                any_float = true;
                            }
                        }
                        Value::String(_) => {
                            all_int = false;
                            all_string = all_string && true;
                        }
                        _ => return Err("Unsupported coord element type".to_string()),
                    }
                }

                if all_int && !any_float {
                    let mut coords = integers::IntegerCoordinates::default();
                    for v in arr.iter() {
                        if let Value::Number(n) = v {
                            if let Some(i) = n.as_i64() {
                                coords.append(i as i32);
                            }
                        }
                    }
                    return Ok(Coordinates::Integers(coords));
                }

                if any_float {
                    let mut vec = floats::FloatCoordinates::default();
                    if let floats::FloatCoordinates::List(list) = &mut vec {
                        for v in arr.iter() {
                            if let Value::Number(n) = v {
                                if let Some(f) = n.as_f64() {
                                    list.push(f);
                                }
                            }
                        }
                    }
                    return Ok(Coordinates::Floats(vec));
                }

                if all_string {
                    // Try datetime first: if every string parses as a NaiveDateTime,
                    // return DateTimes(List) instead of Strings.
                    let strs: Vec<&str> = arr.iter().filter_map(|v| v.as_str()).collect();
                    if !strs.is_empty()
                        && strs
                            .iter()
                            .all(|s| datetime::DateTimeCoordinates::parse_from_str(s).is_some())
                    {
                        let mut dts = datetime::DateTimeCoordinates::default();
                        for s in &strs {
                            dts.append(datetime::DateTimeCoordinates::parse_from_str(s).unwrap());
                        }
                        return Ok(Coordinates::DateTimes(dts));
                    }
                    let mut sc = strings::StringCoordinates::default();
                    for v in arr.iter() {
                        if let Value::String(s) = v {
                            sc.append(s.to_string());
                        }
                    }
                    return Ok(Coordinates::Strings(sc));
                }

                Err("Could not determine coord array element types".to_string())
            }
            Value::Object(map) => Ok(Self::mixed_from_json_map(map)),
            Value::Null => Ok(Coordinates::Empty),
            Value::String(s) => Ok(Coordinates::from_string(s)),
            _ => Err("Unsupported coords JSON value".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ints(vals: &[i32]) -> Coordinates {
        let mut c = Coordinates::Empty;
        for &v in vals {
            c.append(v);
        }
        c
    }

    fn strs(vals: &[&str]) -> Coordinates {
        let mut c = Coordinates::Empty;
        for &v in vals {
            c.append(v.to_string());
        }
        c
    }

    #[test]
    fn is_range_text_matches_written_range_forms() {
        // Integer range text as written by to_json_value.
        let int_range = Coordinates::from_string("0/to/24/by/6");
        let int_text = int_range.to_string();
        assert_eq!(int_text, "0:6:24");
        assert!(Coordinates::is_range_text(&int_text));
        assert!(Coordinates::is_range_text("0:6:24/30:1:40"));

        // Datetime range text as written by to_json_value.
        let dt_range = Coordinates::from_string("20200101/to/20200110");
        let dt_text = dt_range.to_string();
        assert!(Coordinates::is_range_text(&dt_text), "{dt_text}");
        assert!(Coordinates::is_range_text("2020-01-01T00:00:00:86400s:2020-01-10T00:00:00"));

        // Everything else is not range text.
        for s in ["", "130", "0001", "12:00", "1|2", "1/2/3", "0/to/24/by/6", "20230914", "a:b:c"] {
            assert!(!Coordinates::is_range_text(s), "{s:?}");
        }
    }

    // ---- Integers ∩ Integers ------------------------------------------------

    #[test]
    fn intersect_integers_overlapping() {
        let result = ints(&[1, 2, 3]).intersect(&ints(&[2, 3, 4]));
        assert_eq!(result.intersection, ints(&[2, 3]));
        assert_eq!(result.only_a, ints(&[1]));
        assert_eq!(result.only_b, ints(&[4]));
    }

    #[test]
    fn intersect_integers_disjoint() {
        let result = ints(&[1, 2]).intersect(&ints(&[3, 4]));
        assert_eq!(result.intersection, Coordinates::Empty);
        assert_eq!(result.only_a, ints(&[1, 2]));
        assert_eq!(result.only_b, ints(&[3, 4]));
    }

    #[test]
    fn intersect_integers_identical() {
        let result = ints(&[5, 10]).intersect(&ints(&[5, 10]));
        assert_eq!(result.intersection, ints(&[5, 10]));
        assert_eq!(result.only_a, Coordinates::Empty);
        assert_eq!(result.only_b, Coordinates::Empty);
    }

    // ---- Strings ∩ Strings --------------------------------------------------

    #[test]
    fn intersect_strings_overlapping() {
        let result = strs(&["a", "b", "c"]).intersect(&strs(&["b", "c", "d"]));
        assert_eq!(result.intersection, strs(&["b", "c"]));
        assert_eq!(result.only_a, strs(&["a"]));
        assert_eq!(result.only_b, strs(&["d"]));
    }

    #[test]
    fn intersect_strings_disjoint() {
        let result = strs(&["pf"]).intersect(&strs(&["fc"]));
        assert_eq!(result.intersection, Coordinates::Empty);
        assert_eq!(result.only_a, strs(&["pf"]));
        assert_eq!(result.only_b, strs(&["fc"]));
    }

    #[test]
    fn intersect_strings_identical() {
        let result = strs(&["od"]).intersect(&strs(&["od"]));
        assert_eq!(result.intersection, strs(&["od"]));
        assert_eq!(result.only_a, Coordinates::Empty);
        assert_eq!(result.only_b, Coordinates::Empty);
    }

    // ---- Empty cases --------------------------------------------------------

    #[test]
    fn intersect_empty_with_integers() {
        let result = Coordinates::Empty.intersect(&ints(&[1, 2, 3]));
        assert_eq!(result.intersection, Coordinates::Empty);
        assert_eq!(result.only_a, Coordinates::Empty);
        assert_eq!(result.only_b, ints(&[1, 2, 3]));
    }

    #[test]
    fn intersect_integers_with_empty() {
        let result = ints(&[1, 2, 3]).intersect(&Coordinates::Empty);
        assert_eq!(result.intersection, Coordinates::Empty);
        assert_eq!(result.only_a, ints(&[1, 2, 3]));
        assert_eq!(result.only_b, Coordinates::Empty);
    }

    #[test]
    fn intersect_empty_with_strings() {
        let result = Coordinates::Empty.intersect(&strs(&["pf"]));
        assert_eq!(result.intersection, Coordinates::Empty);
        assert_eq!(result.only_a, Coordinates::Empty);
        assert_eq!(result.only_b, strs(&["pf"]));
    }

    #[test]
    fn intersect_empty_with_empty() {
        let result = Coordinates::Empty.intersect(&Coordinates::Empty);
        assert_eq!(result.intersection, Coordinates::Empty);
        assert_eq!(result.only_a, Coordinates::Empty);
        assert_eq!(result.only_b, Coordinates::Empty);
    }

    #[test]
    fn from_string_splits_on_slash() {
        let c = Coordinates::from_string("1/2/3");
        assert_eq!(c, ints(&[1, 2, 3]));

        let c = Coordinates::from_string("od/rd");
        assert_eq!(c, strs(&["od", "rd"]));

        let c = Coordinates::from_string("single");
        assert_eq!(c, strs(&["single"]));
    }
}
