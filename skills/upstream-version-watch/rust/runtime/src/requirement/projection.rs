//! The business function of the component: `Requirement(value)` as `resolve_torch_pin.main` uses it, observed as the projection
//! `{accepted, name, specifier_text, specifiers}` plus what the constructor wrote to standard error.

use super::grammar::parse_requirement;
use super::specifier::SpecifierSet;
use super::{Rejection, UnsupportedDomain};
use crate::pyhash::HashSecret;
use crate::tagged::{Argument, ArgumentMap};

/// The scope string of every record this component writes.
pub const SCOPE: &str = "requirement-main-projection-packaging24";

/// The hash profiles supported here: `PYTHONHASHSEED=0` and `PYTHONHASHSEED=17`, the two explicit test profiles of the saved originals.
pub const SUPPORTED_HASH_SEEDS: [u32; 2] = [0, 17];

/// What `main` reads from an accepted requirement.
pub struct AcceptedRequirement {
    /// `req.name`, as written.
    pub name: String,
    /// `str(req.specifier)`.
    pub specifier_text: String,
    /// `[(s.operator, s.version) for s in req.specifier]`: in the iteration order of the specifier set.
    pub specifiers: Vec<(String, String)>,
}

/// The projection of one constructor call.
pub enum Projection {
    Accepted(AcceptedRequirement),
    /// The constructor raised an `Exception`.
    Rejected,
}

/// The projection and the text written to standard error while constructing.
pub struct Observation {
    pub projection: Projection,
    /// One `SyntaxWarning` line per marker literal with an invalid escape, in parse order; empty for a silent construction.
    pub stderr: String,
}

/// The stack of the thread that runs the construction. The pattern matcher recurses once per iteration of a repeated group (`(\.[0-9]+)*`), so the
/// length of the input, not the stack of the caller, must be what bounds it; Python's `re` has no such limit.
const CONSTRUCTION_STACK_BYTES: usize = 1 << 30;

/// `Requirement(value)` under the hash profile of `secret`. `Err` is a domain this component does not model (a refusal, not a rejection).
pub fn project_requirement(
    value: &Argument,
    secret: &HashSecret,
) -> Result<Observation, UnsupportedDomain> {
    let source = match value.peel() {
        Argument::Str(source) => Some(source.code_points().collect::<Vec<_>>()),
        _ => None,
    };
    project_input(source.as_deref(), secret)
}

/// The constructor is skipped when the request did not supply text.
pub(crate) fn project_input(
    source: Option<&[u32]>,
    secret: &HashSecret,
) -> Result<Observation, UnsupportedDomain> {
    match source {
        Some(points) => project_text(points, secret),
        None => Ok(Observation {
            projection: Projection::Rejected,
            stderr: String::new(),
        }),
    }
}

/// Projects a requirement from the code points of a TOML or DTO string.
pub(crate) fn project_text(
    points: &[u32],
    secret: &HashSecret,
) -> Result<Observation, UnsupportedDomain> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(CONSTRUCTION_STACK_BYTES)
            .spawn_scoped(scope, || construct(points, secret))
            .map_err(|_| UnsupportedDomain::ConstructionStackUnavailable)?
            .join()
            .map_err(|_| UnsupportedDomain::ConstructionStackUnavailable)?
    })
}

/// The constructor on the source text of a `str`.
fn construct(source: &[u32], secret: &HashSecret) -> Result<Observation, UnsupportedDomain> {
    let rejected = |stderr: String| {
        Ok(Observation {
            projection: Projection::Rejected,
            stderr,
        })
    };
    let outcome = parse_requirement(source);
    let stderr: String = outcome.warnings.concat();
    let parsed = match outcome.result {
        Ok(parsed) => parsed,
        Err(Rejection::Unsupported(domain)) => return Err(domain),
        Err(_) => return rejected(stderr),
    };
    let set = match SpecifierSet::parse(&parsed.specifier, secret) {
        Ok(set) => set,
        Err(Rejection::Unsupported(domain)) => return Err(domain),
        Err(_) => return rejected(stderr),
    };
    let scalar_text = |points: &[u32]| {
        points
            .iter()
            .copied()
            .map(char::from_u32)
            .collect::<Option<String>>()
    };
    let Some(specifier_text) = scalar_text(&set.text()) else {
        return rejected(stderr);
    };
    let specifiers = set
        .iter()
        .map(|specifier| {
            Some((
                specifier
                    .operator()
                    .iter()
                    .copied()
                    .map(|point| char::from_u32(point).expect("operator is ASCII"))
                    .collect(),
                scalar_text(specifier.version())?,
            ))
        })
        .collect::<Option<Vec<_>>>();
    let Some(specifiers) = specifiers else {
        return rejected(stderr);
    };
    Ok(Observation {
        projection: Projection::Accepted(AcceptedRequirement {
            name: parsed
                .name
                .into_iter()
                .map(|point| char::from_u32(point).expect("identifier contains only scalars"))
                .collect(),
            specifier_text,
            specifiers,
        }),
        stderr,
    })
}

impl Projection {
    /// The captured typed value: `{accepted: False}`, or `{accepted: True, name, specifier_text, specifiers: [(operator, version), ...]}`.
    pub fn to_value(&self) -> Argument {
        let mut fields = ArgumentMap::new();
        match self {
            Projection::Rejected => fields.set("accepted", Argument::Bool(false)),
            Projection::Accepted(accepted) => {
                fields.set("accepted", Argument::Bool(true));
                fields.set("name", Argument::str(&accepted.name));
                fields.set("specifier_text", Argument::str(&accepted.specifier_text));
                fields.set(
                    "specifiers",
                    Argument::List(
                        accepted
                            .specifiers
                            .iter()
                            .map(|(operator, version)| {
                                Argument::Tuple(vec![
                                    Argument::str(operator),
                                    Argument::str(version),
                                ])
                            })
                            .collect(),
                    ),
                );
            }
        }
        Argument::Dict(fields)
    }
}

/// The hash profile of an explicit seed, `None` for a seed outside [`SUPPORTED_HASH_SEEDS`].
pub fn secret_for_seed(seed: u32) -> Option<HashSecret> {
    SUPPORTED_HASH_SEEDS
        .contains(&seed)
        .then(|| HashSecret::from_seed(seed))
}
