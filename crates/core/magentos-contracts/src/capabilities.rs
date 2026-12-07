//! Typed capabilities: what an agent or its runner host offers, and what a
//! task requires of the agent that takes it.
//!
//! Both are tags. An offer is `io.magentos.agent.<kind>.<name>` on an agent,
//! or a fact its runner host reports; a requirement is
//! `io.magentos.task.requires.<kind>.<name>` on a task, whose value is the
//! constraint:
//!
//! | Kind | Offer | Requirement value |
//! | --- | --- | --- |
//! | `label` | any text | empty (present), `x`, or `in:a\|b` |
//! | `hardware` | `nvidia-l4` | empty, `x`, or `in:a\|b` |
//! | `software` | `1.90` | empty, `x`, `in:a\|b`, or `>=1.85` (`>`, `<=`, `<`, `=`) |
//! | `capacity` | `16gib` | a quantity, reserved while the task runs |
//!
//! The older `requires.<name>` tags are labels: `requires.<name>` on a task
//! is met by `requires.<name>` on the agent. They are read for one release.

use std::{cmp::Ordering, fmt};

use crate::ValidationError;

/// Start of an agent's capability tags.
pub const AGENT_CAPABILITY_PREFIX: &str = "io.magentos.agent.";
/// Start of a task's requirement tags.
pub const TASK_REQUIREMENT_PREFIX: &str = "io.magentos.task.requires.";
/// The former requirement prefix, read as a label on tasks and agents alike.
pub const LEGACY_REQUIREMENT_PREFIX: &str = "requires.";

/// What a capability says.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum CapabilityKind {
    /// A name an operator gives, matched as text.
    Label,
    /// A fact about the machine, such as `arch` or `gpu`.
    Hardware,
    /// A quantity the host's agents share, such as `memory`, consumed by the
    /// tasks that require it while they run.
    Capacity,
    /// An installed version.
    Software,
}

impl CapabilityKind {
    /// Every kind.
    pub const ALL: [Self; 4] = [Self::Label, Self::Hardware, Self::Capacity, Self::Software];

    /// The kind's segment in a tag key.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Label => "label",
            Self::Hardware => "hardware",
            Self::Capacity => "capacity",
            Self::Software => "software",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == text)
    }
}

/// A capability's kind and name, such as `hardware` `gpu`.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct CapabilityKey {
    /// What it says.
    pub kind: CapabilityKind,
    /// Its name within the kind.
    pub name: String,
}

impl CapabilityKey {
    /// The capability an agent tag offers, if it is one.
    pub fn offered_by(tag_key: &str) -> Option<Self> {
        Self::under(tag_key, AGENT_CAPABILITY_PREFIX)
    }

    /// The capability a task tag requires, if it is a requirement.
    pub fn required_by(tag_key: &str) -> Option<Self> {
        Self::under(tag_key, TASK_REQUIREMENT_PREFIX)
    }

    fn under(tag_key: &str, prefix: &str) -> Option<Self> {
        if let Some(name) = tag_key.strip_prefix(LEGACY_REQUIREMENT_PREFIX) {
            return (!name.is_empty()).then(|| Self {
                kind: CapabilityKind::Label,
                name: name.to_owned(),
            });
        }
        let (kind, name) = tag_key.strip_prefix(prefix)?.split_once('.')?;
        Some(Self {
            kind: CapabilityKind::parse(kind)?,
            name: name.to_owned(),
        })
        .filter(|key| !key.name.is_empty())
    }
}

impl fmt::Display for CapabilityKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}", self.kind.as_str(), self.name)
    }
}

/// An amount in thousandths of its unit: bytes for a size (`16gib`,
/// `500mb`), or ones for a count (`8`, `500m` CPU millicores, `0.5`).
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Quantity(pub u128);

impl Quantity {
    /// Parses a quantity: a decimal number, then an optional unit, `m`
    /// (thousandths), `k`, or a size: `b`, `kb`, `mb`, `gb`, `tb` (powers of
    /// 1000) or `kib`, `mib`, `gib`, `tib` (powers of 1024).
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().to_ascii_lowercase();
        let split = text
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(text.len());
        let (number, unit) = text.split_at(split);
        let scale: u128 = match unit.trim() {
            "" | "b" => 1000,
            "m" => 1,
            "k" | "kb" => 1000 * 1000,
            "mb" => 1000 * 1000_u128.pow(2),
            "gb" => 1000 * 1000_u128.pow(3),
            "tb" => 1000 * 1000_u128.pow(4),
            "kib" => 1000 * 1024,
            "mib" => 1000 * 1024_u128.pow(2),
            "gib" => 1000 * 1024_u128.pow(3),
            "tib" => 1000 * 1024_u128.pow(4),
            _ => return None,
        };
        let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
        if whole.is_empty() && fraction.is_empty() || fraction.len() > 3 {
            return None;
        }
        let whole: u128 = if whole.is_empty() {
            0
        } else {
            whole.parse().ok()?
        };
        let fraction: u128 = if fraction.is_empty() {
            0
        } else {
            format!("{fraction:0<3}").parse().ok()?
        };
        let thousandths = whole.checked_mul(1000)?.checked_add(fraction)?;
        thousandths.checked_mul(scale)?.checked_div(1000).map(Self)
    }

    /// What is left of `self` once `used` is taken out, never below zero.
    pub fn saturating_sub(self, used: Self) -> Self {
        Self(self.0.saturating_sub(used.0))
    }

    /// The sum.
    pub fn saturating_add(self, other: Self) -> Self {
        Self(self.0.saturating_add(other.0))
    }
}

/// Writes the quantity so that [`Quantity::parse`] reads it back: whole
/// units (bytes for a size), or thousandths with `m`.
impl fmt::Display for Quantity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_multiple_of(1000) {
            write!(formatter, "{}", self.0 / 1000)
        } else {
            write!(formatter, "{}m", self.0)
        }
    }
}

/// How a requirement compares a version.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VersionOperator {
    /// `>=`
    AtLeast,
    /// `>`
    Above,
    /// `<=`
    AtMost,
    /// `<`
    Below,
    /// `=`
    Exactly,
}

/// What a task requires of one capability.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Constraint {
    /// The capability must be offered, with any value.
    Present,
    /// The offered value must be this one.
    Equals(String),
    /// The offered value must be one of these.
    OneOf(Vec<String>),
    /// The offered version must compare so with this one.
    Version(VersionOperator, String),
    /// This much must be free on the host, and is reserved while the task
    /// runs.
    Reserve(Quantity),
}

impl Constraint {
    /// Parses the value of a requirement of `kind`.
    pub fn parse(kind: CapabilityKind, value: &str) -> Result<Self, ValidationError> {
        let value = value.trim();
        if value.is_empty() {
            return Ok(Self::Present);
        }
        if kind == CapabilityKind::Capacity {
            return Quantity::parse(value).map(Self::Reserve).ok_or(
                ValidationError::InvalidCapability(
                    "a capacity requirement is a quantity, such as 8gib, 500mb, 2, or 500m",
                ),
            );
        }
        if let Some(options) = value.strip_prefix("in:") {
            let options: Vec<String> = options
                .split('|')
                .map(str::trim)
                .filter(|option| !option.is_empty())
                .map(str::to_owned)
                .collect();
            if options.is_empty() {
                return Err(ValidationError::InvalidCapability(
                    "in: lists the accepted values, separated by |",
                ));
            }
            return Ok(Self::OneOf(options));
        }
        if kind == CapabilityKind::Software {
            for (prefix, operator) in [
                (">=", VersionOperator::AtLeast),
                ("<=", VersionOperator::AtMost),
                (">", VersionOperator::Above),
                ("<", VersionOperator::Below),
                ("=", VersionOperator::Exactly),
            ] {
                if let Some(version) = value.strip_prefix(prefix) {
                    let version = version.trim();
                    if version_parts(version).is_none() {
                        return Err(ValidationError::InvalidCapability(
                            "a version is numbers separated by dots, such as 1.85",
                        ));
                    }
                    return Ok(Self::Version(operator, version.to_owned()));
                }
            }
        }
        Ok(Self::Equals(
            value.strip_prefix('=').unwrap_or(value).trim().to_owned(),
        ))
    }

    /// Whether `offered`, the value offered for the capability (for a
    /// capacity, what is free), meets the constraint.
    pub fn met_by(&self, offered: Option<&str>) -> bool {
        let Some(offered) = offered else {
            return false;
        };
        let offered = offered.trim();
        match self {
            Self::Present => true,
            Self::Equals(value) => offered == value,
            Self::OneOf(values) => values.iter().any(|value| value == offered),
            Self::Version(operator, version) => {
                let Some(ordering) = compare_versions(offered, version) else {
                    return false;
                };
                match operator {
                    VersionOperator::AtLeast => ordering != Ordering::Less,
                    VersionOperator::Above => ordering == Ordering::Greater,
                    VersionOperator::AtMost => ordering != Ordering::Greater,
                    VersionOperator::Below => ordering == Ordering::Less,
                    VersionOperator::Exactly => ordering == Ordering::Equal,
                }
            }
            Self::Reserve(needed) => Quantity::parse(offered).is_some_and(|free| free >= *needed),
        }
    }
}

/// Checks a task tag: a requirement's value must be a constraint of its
/// kind. Other tags are not capabilities and pass.
pub fn validate_requirement_tag(key: &str, value: &str) -> Result<(), ValidationError> {
    if let Some(capability) = CapabilityKey::required_by(key) {
        Constraint::parse(capability.kind, value)?;
    }
    Ok(())
}

/// Numbers of a dotted version, `1.85.0` as `[1, 85, 0]`; a leading `v` and
/// anything after `-` or `+` are ignored.
fn version_parts(version: &str) -> Option<Vec<u64>> {
    let version = version.trim().trim_start_matches('v');
    let version = version.split(['-', '+']).next()?;
    version
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<Vec<u64>>>()
        .filter(|parts| !parts.is_empty())
}

/// Compares two versions, missing parts counting as zero.
fn compare_versions(left: &str, right: &str) -> Option<Ordering> {
    let (left, right) = (version_parts(left)?, version_parts(right)?);
    let length = left.len().max(right.len());
    let part = |parts: &[u64], index: usize| parts.get(index).copied().unwrap_or(0);
    Some(
        (0..length)
            .map(|index| part(&left, index).cmp(&part(&right, index)))
            .find(|ordering| ordering.is_ne())
            .unwrap_or(Ordering::Equal),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_keys_name_their_capabilities() {
        let gpu = CapabilityKey::required_by("io.magentos.task.requires.hardware.gpu").unwrap();
        assert_eq!(
            (gpu.kind, gpu.name.as_str()),
            (CapabilityKind::Hardware, "gpu")
        );
        assert_eq!(
            CapabilityKey::offered_by("io.magentos.agent.capacity.memory").unwrap(),
            CapabilityKey {
                kind: CapabilityKind::Capacity,
                name: "memory".to_owned()
            }
        );
        let legacy = CapabilityKey::required_by("requires.lang").unwrap();
        assert_eq!(
            (legacy.kind, legacy.name.as_str()),
            (CapabilityKind::Label, "lang")
        );
        assert_eq!(CapabilityKey::offered_by("requires.lang"), Some(legacy));
        for other in [
            "team",
            "requires.",
            "io.magentos.task.requires.color.red",
            "io.magentos.task.requires.hardware",
            "io.magentos.task.requires.hardware.",
            "io.magentos.agent.hardware.gpu",
        ] {
            assert_eq!(CapabilityKey::required_by(other), None, "{other}");
        }
    }

    #[test]
    fn quantities_read_sizes_counts_and_millicores() {
        let parse = |text| Quantity::parse(text).unwrap();
        assert_eq!(parse("1kib"), Quantity(1024 * 1000));
        assert_eq!(parse("1kb"), Quantity(1000 * 1000));
        assert_eq!(parse("16GiB"), parse("16384mib"));
        assert!(parse("8gb") < parse("8gib"));
        assert_eq!(parse("500m"), parse("0.5"));
        assert_eq!(parse("2"), Quantity(2000));
        assert_eq!(parse("1.5gb"), parse("1500mb"));
        for text in ["16gib", "500m", "2", "0.5"] {
            let written = parse(text).to_string();
            assert_eq!(Quantity::parse(&written), Some(parse(text)), "{text}");
        }
        for invalid in ["", "gb", "1.2345", "8 cores", "-1", "1..2"] {
            assert_eq!(Quantity::parse(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn constraints_compare_what_is_offered() {
        let parse = |kind, value| Constraint::parse(kind, value).unwrap();
        let present = parse(CapabilityKind::Hardware, "");
        assert!(present.met_by(Some("l4")) && !present.met_by(None));
        let one_of = parse(CapabilityKind::Hardware, "in:nvidia-l4|nvidia-a100");
        assert!(one_of.met_by(Some("nvidia-a100")) && !one_of.met_by(Some("amd")));
        let equals = parse(CapabilityKind::Label, "=rust");
        assert!(equals.met_by(Some("rust")) && !equals.met_by(Some("go")));

        let rust = parse(CapabilityKind::Software, ">=1.85");
        assert!(rust.met_by(Some("1.90")) && rust.met_by(Some("1.85.0")));
        assert!(!rust.met_by(Some("1.84.1")) && !rust.met_by(Some("nightly")));
        assert!(parse(CapabilityKind::Software, "<2").met_by(Some("v1.99.9-beta")));
        assert!(!parse(CapabilityKind::Software, ">1.85").met_by(Some("1.85")));

        let memory = parse(CapabilityKind::Capacity, "8gib");
        assert_eq!(
            memory,
            Constraint::Reserve(Quantity::parse("8gib").unwrap())
        );
        assert!(memory.met_by(Some("16gib")) && !memory.met_by(Some("4gib")));
        assert!(!memory.met_by(Some("lots")));
    }

    #[test]
    fn a_requirement_tag_needs_a_constraint_of_its_kind() {
        assert!(
            validate_requirement_tag("io.magentos.task.requires.capacity.memory", "8gib").is_ok()
        );
        assert!(
            validate_requirement_tag("io.magentos.task.requires.capacity.memory", "big").is_err()
        );
        assert!(
            validate_requirement_tag("io.magentos.task.requires.software.rust", ">=x").is_err()
        );
        assert!(
            validate_requirement_tag("io.magentos.task.requires.hardware.gpu", "in:|").is_err()
        );
        assert!(validate_requirement_tag("team", "anything").is_ok());
    }
}
