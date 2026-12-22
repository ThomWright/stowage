//! Explaining why a violation's target is built: the features turning on its optional
//! dependencies.

use std::collections::BTreeMap;

use super::check::Violation;
use super::findings::Finding;
use crate::graph::PackageIndex;
use crate::workspace::{Build, FeatureChain, Features, MemberFeatures};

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
    let mut member_features: BTreeMap<(PackageIndex, Build), Option<MemberFeatures<'_>>> =
        BTreeMap::new();
    let mut chains = FeatureChains::new();
    for finding in findings {
        // A folded finding is shown under another, so its example isn't shown.
        let (None, Some(example)) = (finding.caused_by(), finding.example()) else {
            continue;
        };
        let violation = &violations[example];
        let mut hops = Vec::new();
        for (index, &edge) in violation.path.edges.iter().enumerate() {
            if !features.is_optional(edge) {
                continue;
            }
            // Features of the build the edge is in, so a dependency which `cargo build` builds
            // isn't explained by a dev-dependency.
            let build = if edge.dev_only {
                Build::Dev
            } else {
                Build::Normal
            };
            let chain = member_features
                .entry((violation.source, build))
                .or_insert_with(|| features.member_features(violation.source, build))
                .as_ref()
                .and_then(|member_features| member_features.chain(edge));
            hops.extend(chain.map(|chain| OptionalHop { index, chain }));
        }
        if !hops.is_empty() {
            chains.insert(example, hops);
        }
    }
    chains
}
