//! PEP 440 version specifier sets as sets of versions, for the requirement-ceiling judgment and the target-release choice.
//!
//! A specifier set (`>=5.16.1, <5.23.0`) is turned into a union of disjoint intervals over versions ordered by [`Version::order`]. The supported
//! operators are `==`, `!=`, `<`, `<=`, `>`, `>=`, `~=` and the prefix forms `==X.*` / `!=X.*`; `===` (arbitrary equality) is refused, because it
//! compares text and has no place in an ordered set. The model treats the version line as dense (between two distinct versions there is always
//! another, e.g. `1.0` < `1.0.0.1` < `1.0.1`) and does not apply PEP 440's exclusion of pre-releases of `V` from `<V`: both only matter for
//! pre-releases at the exact boundary, never for the empty / subset questions the callers ask about release bounds.

use crate::pep440::{Refusal, Version};
use std::cmp::Ordering;

/// One end of an interval: the version and whether it belongs to the interval.
#[derive(Clone, Debug)]
struct End {
    version: Version,
    inclusive: bool,
}

/// An interval; `None` is unbounded on that side.
#[derive(Clone, Debug)]
struct Interval {
    low: Option<End>,
    high: Option<End>,
}

/// A set of versions: disjoint intervals sorted by their low end.
#[derive(Clone, Debug)]
pub struct VersionSet {
    intervals: Vec<Interval>,
}

/// Parses a version text (`Version(text)` of packaging): `None` when it is not a PEP 440 version.
pub(crate) fn parse_version(text: &str) -> Option<Version> {
    let points: Vec<u32> = text.trim().chars().map(u32::from).collect();
    match Version::parse(&points) {
        Ok(version) => Some(version),
        Err(Refusal::Invalid | Refusal::Thrown(_)) => None,
    }
}

/// `a.order(b)` of two parsed versions.
fn cmp(a: &Version, b: &Version) -> Ordering {
    a.order(b)
}

impl Interval {
    fn is_empty(&self) -> bool {
        match (&self.low, &self.high) {
            (Some(low), Some(high)) => match cmp(&low.version, &high.version) {
                Ordering::Greater => true,
                Ordering::Equal => !(low.inclusive && high.inclusive),
                Ordering::Less => false,
            },
            _ => false,
        }
    }

    fn intersect(&self, other: &Interval) -> Interval {
        let low = match (&self.low, &other.low) {
            (None, x) | (x, None) => x.clone(),
            (Some(a), Some(b)) => Some(match cmp(&a.version, &b.version) {
                Ordering::Greater => a.clone(),
                Ordering::Less => b.clone(),
                Ordering::Equal => End {
                    version: a.version.clone(),
                    inclusive: a.inclusive && b.inclusive,
                },
            }),
        };
        let high = match (&self.high, &other.high) {
            (None, x) | (x, None) => x.clone(),
            (Some(a), Some(b)) => Some(match cmp(&a.version, &b.version) {
                Ordering::Less => a.clone(),
                Ordering::Greater => b.clone(),
                Ordering::Equal => End {
                    version: a.version.clone(),
                    inclusive: a.inclusive && b.inclusive,
                },
            }),
        };
        Interval { low, high }
    }

    fn contains(&self, version: &Version) -> bool {
        let above = match &self.low {
            None => true,
            Some(low) => match cmp(version, &low.version) {
                Ordering::Greater => true,
                Ordering::Equal => low.inclusive,
                Ordering::Less => false,
            },
        };
        let below = match &self.high {
            None => true,
            Some(high) => match cmp(version, &high.version) {
                Ordering::Less => true,
                Ordering::Equal => high.inclusive,
                Ordering::Greater => false,
            },
        };
        above && below
    }
}

/// Orders low ends (unbounded first).
fn low_order(a: &Option<End>, b: &Option<End>) -> Ordering {
    match (a, b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(a), Some(b)) => cmp(&a.version, &b.version).then(b.inclusive.cmp(&a.inclusive)),
    }
}

impl VersionSet {
    /// Every version.
    pub fn all() -> VersionSet {
        VersionSet {
            intervals: vec![Interval {
                low: None,
                high: None,
            }],
        }
    }

    fn of(intervals: Vec<Interval>) -> VersionSet {
        let mut intervals: Vec<Interval> =
            intervals.into_iter().filter(|i| !i.is_empty()).collect();
        intervals.sort_by(|a, b| low_order(&a.low, &b.low));
        VersionSet { intervals }
    }

    /// Whether no version belongs to the set.
    pub fn is_empty(&self) -> bool {
        self.intervals.is_empty()
    }

    /// The versions in both sets.
    pub fn intersect(&self, other: &VersionSet) -> VersionSet {
        let mut out = Vec::new();
        for a in &self.intervals {
            for b in &other.intervals {
                out.push(a.intersect(b));
            }
        }
        VersionSet::of(out)
    }

    /// The versions not in the set.
    pub fn complement(&self) -> VersionSet {
        let mut out = Vec::new();
        let mut cursor: Option<End> = None;
        let mut open_low = true;
        for interval in &self.intervals {
            let high = interval.low.as_ref().map(|low| End {
                version: low.version.clone(),
                inclusive: !low.inclusive,
            });
            match &interval.low {
                None => {}
                Some(_) => out.push(Interval {
                    low: if open_low { None } else { cursor.clone() },
                    high,
                }),
            }
            match &interval.high {
                None => return VersionSet::of(out),
                Some(high) => {
                    cursor = Some(End {
                        version: high.version.clone(),
                        inclusive: !high.inclusive,
                    });
                    open_low = false;
                }
            }
        }
        out.push(Interval {
            low: if open_low { None } else { cursor },
            high: None,
        });
        VersionSet::of(out)
    }

    /// Whether every version of `self` is in `other`.
    pub fn is_subset_of(&self, other: &VersionSet) -> bool {
        self.intersect(&other.complement()).is_empty()
    }

    /// Whether the version belongs to the set.
    pub(crate) fn contains(&self, version: &Version) -> bool {
        self.intervals.iter().any(|i| i.contains(version))
    }

    /// Whether the version text belongs to the set (`None` when the text is not a version).
    pub fn contains_text(&self, version: &str) -> Option<bool> {
        parse_version(version).map(|v| self.contains(&v))
    }
}

fn at_least(version: Version, inclusive: bool) -> Interval {
    Interval {
        low: Some(End { version, inclusive }),
        high: None,
    }
}

fn at_most(version: Version, inclusive: bool) -> Interval {
    Interval {
        low: None,
        high: Some(End { version, inclusive }),
    }
}

/// `[from, to)` for a release prefix: `from` = `<prefix>.dev0`, `to` = `<prefix with its last part plus one>.dev0`.
fn prefix_range(prefix: &[String]) -> Option<Interval> {
    let (last, head) = prefix.split_last()?;
    let bumped: u64 = last.parse::<u64>().ok()?.checked_add(1)?;
    let mut upper: Vec<String> = head.to_vec();
    upper.push(bumped.to_string());
    let low = parse_version(&format!("{}.dev0", prefix.join(".")))?;
    let high = parse_version(&format!("{}.dev0", upper.join(".")))?;
    Some(Interval {
        low: Some(End {
            version: low,
            inclusive: true,
        }),
        high: Some(End {
            version: high,
            inclusive: false,
        }),
    })
}

/// The release prefix of a `X.Y.*` text (digits only, epoch-free).
fn wildcard_prefix(text: &str) -> Option<Vec<String>> {
    let body = text.strip_suffix(".*")?;
    let parts: Vec<String> = body.split('.').map(str::to_owned).collect();
    parts
        .iter()
        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        .then_some(parts)
}

/// Why a specifier text cannot be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpecError(pub String);

impl std::fmt::Display for SpecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// One specifier (`>=5.16.1`) as a set.
fn specifier_set(text: &str) -> Result<VersionSet, SpecError> {
    let text = text.trim();
    let refuse = |why: &str| Err(SpecError(format!("specifier {text:?}: {why}")));
    if text.starts_with("===") {
        return refuse("arbitrary equality (===) is not an ordered constraint");
    }
    let (op, rest) = ["~=", "==", "!=", "<=", ">=", "<", ">"]
        .iter()
        .find_map(|op| text.strip_prefix(op).map(|rest| (*op, rest.trim())))
        .ok_or_else(|| SpecError(format!("specifier {text:?}: no comparison operator")))?;
    if rest.is_empty() {
        return refuse("no version");
    }
    if matches!(op, "==" | "!=") {
        if let Some(prefix) = wildcard_prefix(rest) {
            let Some(range) = prefix_range(&prefix) else {
                return refuse("unreadable prefix");
            };
            let set = VersionSet::of(vec![range]);
            return Ok(if op == "==" { set } else { set.complement() });
        }
    }
    let Some(version) = parse_version(rest) else {
        return refuse("not a PEP 440 version");
    };
    Ok(match op {
        ">=" => VersionSet::of(vec![at_least(version, true)]),
        ">" => VersionSet::of(vec![at_least(version, false)]),
        "<=" => VersionSet::of(vec![at_most(version, true)]),
        "<" => VersionSet::of(vec![at_most(version, false)]),
        "==" => VersionSet::of(vec![Interval {
            low: Some(End {
                version: version.clone(),
                inclusive: true,
            }),
            high: Some(End {
                version,
                inclusive: true,
            }),
        }]),
        "!=" => VersionSet::of(vec![
            at_most(version.clone(), false),
            at_least(version, false),
        ]),
        "~=" => {
            let parts: Vec<String> = version
                .release_parts()
                .iter()
                .map(ToString::to_string)
                .collect();
            if parts.len() < 2 || !version.epoch_number().to_string().eq("0") {
                return refuse("~= needs at least two release parts and no epoch");
            }
            let Some(range) = prefix_range(&parts[..parts.len() - 1]) else {
                return refuse("unreadable ~= prefix");
            };
            VersionSet::of(vec![at_least(version, true)]).intersect(&VersionSet::of(vec![range]))
        }
        _ => unreachable!("the operator list above"),
    })
}

/// A comma-separated specifier set (`>=5.16.1, <5.23.0`); the empty text is every version.
pub fn parse_specifiers(text: &str) -> Result<VersionSet, SpecError> {
    let mut set = VersionSet::all();
    for part in text.split(',') {
        if part.trim().is_empty() {
            if text.trim().is_empty() {
                continue;
            }
            return Err(SpecError(format!("specifier set {text:?}: empty member")));
        }
        set = set.intersect(&specifier_set(part)?);
    }
    Ok(set)
}

/// The greatest final release among version texts (texts that are not PEP 440 versions are skipped by the caller's choice).
pub(crate) fn max_final<'a>(texts: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut best: Option<(&str, Version)> = None;
    for text in texts {
        let Some(version) = parse_version(text) else {
            continue;
        };
        if !version.is_final() {
            continue;
        }
        let better = match &best {
            None => true,
            Some((_, held)) => cmp(&version, held) == Ordering::Greater,
        };
        if better {
            best = Some((text, version));
        }
    }
    best.map(|(text, _)| text)
}

/// Whether a version text is a final release (`None` when it is not a version).
pub fn is_final_release(text: &str) -> Option<bool> {
    parse_version(text).map(|v| v.is_final())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(text: &str) -> VersionSet {
        parse_specifiers(text).unwrap()
    }

    #[test]
    fn bounds_intersect_and_empty_intersections_are_detected() {
        assert!(set(">=5.16.1,<5.23.0")
            .intersect(&set("<5.15.0"))
            .is_empty());
        assert!(!set(">=5.10.4").intersect(&set("<5.15.0")).is_empty());
        assert!(set("==5.16.1").intersect(&set("<5.15.0")).is_empty());
        assert!(set("==5.14.0").intersect(&set("!=5.14.0")).is_empty());
        assert!(!set(">=1.0,<=1.0").is_empty());
        assert!(set(">1.0,<1.0").is_empty());
        assert!(set(">1.0,<=1.0").is_empty());
        assert!(!set(">1.0,<1.0.1").is_empty(), "the version line is dense");
    }

    #[test]
    fn subset_answers_whether_upstream_is_already_as_strict() {
        assert!(set(">=0.133.0,<0.137.0").is_subset_of(&set("<0.137.0")));
        assert!(set("<0.136").is_subset_of(&set("<0.137.0")));
        assert!(!set("<=0.137.0").is_subset_of(&set("<0.137.0")));
        assert!(!set(">=0.133.0").is_subset_of(&set("<0.137.0")));
        assert!(set("").is_subset_of(&set("")));
        assert!(!set("").is_subset_of(&set("<1")));
    }

    #[test]
    fn compatible_release_and_prefix_matching() {
        let compatible = set("~=2.2.3");
        assert_eq!(compatible.contains_text("2.2.9"), Some(true));
        assert_eq!(compatible.contains_text("2.3.0"), Some(false));
        assert_eq!(compatible.contains_text("2.2.2"), Some(false));
        let prefix = set("==6.33.*");
        assert_eq!(prefix.contains_text("6.33.4"), Some(true));
        assert_eq!(prefix.contains_text("6.34.0"), Some(false));
        let excluded = set(">=5.29.6, !=6.30.*, !=6.33.0.*");
        assert_eq!(excluded.contains_text("6.30.2"), Some(false));
        assert_eq!(excluded.contains_text("6.33.0.1"), Some(false));
        assert_eq!(excluded.contains_text("6.33.1"), Some(true));
        assert!(set("~=5.0")
            .intersect(&set("<5.15.0"))
            .contains_text("5.14")
            .unwrap());
    }

    #[test]
    fn unreadable_specifiers_are_errors_not_guesses() {
        for bad in ["===1.0", "1.0", ">=", ">=not a version", "~=1", ">=1,,<2"] {
            assert!(parse_specifiers(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_greatest_final_release_ignores_pre_dev_and_rc_tags() {
        let tags = [
            "0.33.0rc3",
            "0.34.0",
            "0.32.1",
            "0.35.0.dev1",
            "0.34.1rc1",
            "not-a-version",
            "0.33.0",
        ];
        assert_eq!(max_final(tags.iter().copied()), Some("0.34.0"));
        assert_eq!(max_final(["0.1rc1"].iter().copied()), None);
        assert_eq!(is_final_release("0.33.0rc3"), Some(false));
        assert_eq!(is_final_release("0.34.0.post1"), Some(true));
    }
}
