//! Explaining why a violation's target is built: the features turning on its optional
//! dependencies.

use std::collections::BTreeMap;

use super::check::Violation;
use super::findings::Finding;
use crate::graph::PackageIndex;
use crate::workspace::{FeatureChain, Features, MemberFeatures};

/// The chain of features turning on each optional hop of a finding's example, keyed by the
/// example's index in [`Analysis::violations`](super::Analysis::violations).
pub(crate) type FeatureChains = BTreeMap<usize, Vec<OptionalHop>>;

/// A hop on a path to an optional dependency, with the chain of features turning it on.
#[derive(Debug)]
pub(crate) struct OptionalHop {
    /// The index of the hop in the path.
    pub(crate) index: usize,
    pub(crate) chain: FeatureChain,
}

/// Finds the chain of features turning on each optional hop of the example of each of `findings`
/// which isn't folded. The examples are some of `violations`.
///
/// Only examples get them, because finding them means resolving the source's features again,
/// which for every source of a big workspace takes seconds.
pub(crate) fn explain(
    violations: &[Violation],
    findings: &[Finding],
    features: &Features,
) -> FeatureChains {
    let mut member_features: BTreeMap<PackageIndex, Option<MemberFeatures<'_>>> = BTreeMap::new();
    let mut chains = FeatureChains::new();
    for finding in findings {
        // A folded finding is shown under another, so its example isn't shown.
        let (None, Some(example)) = (finding.caused_by(), finding.example()) else {
            continue;
        };
        let violation = &violations[example];
        let edges = &violation.path.edges;
        if !edges.iter().any(|edge| features.is_optional(*edge)) {
            continue;
        }
        let Some(member_features) = member_features
            .entry(violation.source)
            .or_insert_with(|| features.member_features(violation.source))
        else {
            continue;
        };
        chains.insert(
            example,
            edges
                .iter()
                .enumerate()
                .filter_map(|(index, edge)| {
                    let chain = member_features.chain(*edge)?;
                    Some(OptionalHop { index, chain })
                })
                .collect(),
        );
    }
    chains
}
