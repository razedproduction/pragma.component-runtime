//! The module graph against a naive oracle (DECISIONS #9, roadmap M1): every malformed
//! configuration is rejected with the right typed error in the documented precedence, and a valid
//! one is ordered by the smallest topological order by registration index.
// Test code: a panic is a test failure.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::panic
)]

use pragma_runtime_app::core::{BuildCx, Dependency, Module, RuntimeError};
use pragma_runtime_app::graph::{ModuleNode, module_order};
use pragma_runtime_app::{App, AppConfig};
use proptest::prelude::*;

const NAMES: [&str; 7] = ["a", "b", "c", "d", "e", "f", "g"];

/// A generated configuration: module names (indices into `NAMES`, repeats allowed) and their
/// dependencies (an index into `NAMES` and whether it is required).
#[derive(Debug, Clone)]
struct Config {
    modules: Vec<(usize, Vec<(usize, bool)>)>,
}

impl Config {
    fn deps(&self) -> Vec<Vec<Dependency>> {
        self.modules
            .iter()
            .map(|(_, deps)| {
                deps.iter()
                    .map(|&(n, required)| {
                        if required {
                            Dependency::required(NAMES[n])
                        } else {
                            Dependency::optional(NAMES[n])
                        }
                    })
                    .collect()
            })
            .collect()
    }
}

fn config(max_modules: usize) -> impl Strategy<Value = Config> {
    // Mostly distinct names (shuffled), so that the order and the cycle checks are reached; one
    // case in eight repeats a name.
    (
        prop::sample::subsequence((0..NAMES.len()).collect::<Vec<_>>(), 0..=max_modules)
            .prop_shuffle(),
        prop::option::weighted(
            0.125,
            (any::<prop::sample::Index>(), any::<prop::sample::Index>()),
        ),
        prop::collection::vec(
            prop::collection::vec((0..NAMES.len(), prop::bool::weighted(0.8)), 0..3),
            max_modules + 1,
        ),
    )
        .prop_map(|(mut names, duplicate, deps)| {
            if let Some((which, at)) = duplicate
                && !names.is_empty()
            {
                let name = names[which.index(names.len())];
                names.insert(at.index(names.len() + 1), name);
            }
            Config {
                modules: names.into_iter().zip(deps).collect(),
            }
        })
}

/// What the oracle expects.
#[derive(Debug, PartialEq)]
enum Expected {
    Duplicate(&'static str),
    Missing(&'static str, &'static str),
    Cycle,
    Order(Vec<usize>),
}

/// The naive oracle: direct scans for duplicates and missing dependencies, a transitive
/// closure for cycles, and brute force over every permutation for the order.
fn oracle(config: &Config) -> Expected {
    let names: Vec<&'static str> = config.modules.iter().map(|(n, _)| NAMES[*n]).collect();
    for i in 0..names.len() {
        if names[..i].contains(&names[i]) {
            return Expected::Duplicate(names[i]);
        }
    }
    for (i, (_, deps)) in config.modules.iter().enumerate() {
        for &(d, required) in deps {
            if required && !names.contains(&NAMES[d]) {
                return Expected::Missing(names[i], NAMES[d]);
            }
        }
    }
    let n = names.len();
    // edge[i][j]: i depends on j.
    let mut edge = vec![vec![false; n]; n];
    for (i, (_, deps)) in config.modules.iter().enumerate() {
        for &(d, _) in deps {
            if let Some(j) = names.iter().position(|x| *x == NAMES[d]) {
                edge[i][j] = true;
            }
        }
    }
    let mut reach = edge.clone();
    for k in 0..n {
        for i in 0..n {
            for j in 0..n {
                if reach[i][k] && reach[k][j] {
                    reach[i][j] = true;
                }
            }
        }
    }
    if (0..n).any(|i| reach[i][i]) {
        return Expected::Cycle;
    }
    // The lexicographically smallest permutation in which every module follows its
    // dependencies.
    let mut best: Option<Vec<usize>> = None;
    permutations(n, &mut |perm: &[usize]| {
        let position = |m: usize| perm.iter().position(|&p| p == m).unwrap();
        let valid = (0..n).all(|i| (0..n).all(|j| !edge[i][j] || position(j) < position(i)));
        if valid && best.as_deref().is_none_or(|b| perm < b) {
            best = Some(perm.to_vec());
        }
    });
    Expected::Order(best.unwrap())
}

fn permutations(n: usize, visit: &mut impl FnMut(&[usize])) {
    fn go(prefix: &mut Vec<usize>, n: usize, visit: &mut impl FnMut(&[usize])) {
        if prefix.len() == n {
            visit(prefix);
            return;
        }
        for i in 0..n {
            if !prefix.contains(&i) {
                prefix.push(i);
                go(prefix, n, visit);
                prefix.pop();
            }
        }
    }
    go(&mut Vec::new(), n, visit);
}

fn actual(config: &Config) -> Result<Vec<usize>, RuntimeError> {
    let deps = config.deps();
    let nodes: Vec<ModuleNode<'_>> = config
        .modules
        .iter()
        .zip(&deps)
        .map(|((n, _), d)| ModuleNode {
            name: NAMES[*n],
            dependencies: d,
        })
        .collect();
    module_order(&nodes)
}

/// Checks that `cycle` is a real cycle of the configuration: each module depends on the next,
/// the last on the first, no module twice.
fn is_cycle(config: &Config, cycle: &[&'static str]) -> bool {
    if cycle.is_empty() {
        return false;
    }
    let mut seen = cycle.to_vec();
    seen.sort_unstable();
    seen.dedup();
    if seen.len() != cycle.len() {
        return false;
    }
    let depends = |from: &str, to: &str| {
        config
            .modules
            .iter()
            .find(|(n, _)| NAMES[*n] == from)
            .is_some_and(|(_, deps)| deps.iter().any(|(d, _)| NAMES[*d] == to))
    };
    (0..cycle.len()).all(|i| depends(cycle[i], cycle[(i + 1) % cycle.len()]))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn the_graph_matches_the_naive_oracle(config in config(6)) {
        let expected = oracle(&config);
        let result = actual(&config);
        match (&expected, &result) {
            (Expected::Duplicate(name), Err(RuntimeError::DuplicateModule { module })) => {
                prop_assert_eq!(name, module);
            }
            (
                Expected::Missing(module, dependency),
                Err(RuntimeError::MissingDependency { module: m, dependency: d }),
            ) => {
                prop_assert_eq!((module, dependency), (m, d));
            }
            (Expected::Cycle, Err(RuntimeError::DependencyCycle { modules })) => {
                prop_assert!(is_cycle(&config, modules), "not a cycle: {modules:?}");
            }
            (Expected::Order(order), Ok(got)) => prop_assert_eq!(order, got),
            _ => prop_assert!(false, "oracle {expected:?}, module_order {result:?}"),
        }
    }

    /// The same set of modules in the same order always gives the same result.
    #[test]
    fn the_graph_is_deterministic(config in config(7)) {
        prop_assert_eq!(actual(&config), actual(&config));
    }
}

#[test]
fn precedence_duplicate_before_missing_before_cycle() {
    // All three mistakes at once: the duplicate is reported.
    let all = Config {
        modules: vec![
            (0, vec![(1, true)]),
            (1, vec![(0, true)]),
            (2, vec![(6, true)]),
            (0, vec![]),
        ],
    };
    assert!(matches!(
        actual(&all),
        Err(RuntimeError::DuplicateModule { module: "a" })
    ));
    // Without the duplicate: the missing dependency.
    let mut two = all.clone();
    two.modules.pop();
    assert!(matches!(
        actual(&two),
        Err(RuntimeError::MissingDependency {
            module: "c",
            dependency: "g"
        })
    ));
    // Without it either: the cycle.
    two.modules.pop();
    assert_eq!(
        actual(&two),
        Err(RuntimeError::DependencyCycle {
            modules: vec!["a", "b"]
        })
    );
}

#[test]
fn self_dependency_is_a_cycle_of_one() {
    let config = Config {
        modules: vec![(0, vec![(0, false)])],
    };
    assert_eq!(
        actual(&config),
        Err(RuntimeError::DependencyCycle { modules: vec!["a"] })
    );
}

/// A module for the builder tests.
struct Named(&'static str, &'static [Dependency]);

impl Module for Named {
    fn name(&self) -> &'static str {
        self.0
    }
    fn dependencies(&self) -> &[Dependency] {
        self.1
    }
    fn build(&mut self, _: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        Ok(())
    }
}

fn build(modules: Vec<Named>) -> Result<App, RuntimeError> {
    let mut builder = App::builder(AppConfig::default().with_workers(1))?;
    for module in modules {
        builder.add_module(module)?;
    }
    builder.build()
}

#[test]
fn the_builder_rejects_every_malformed_configuration() {
    const NEEDS_B: &[Dependency] = &[Dependency::required("b")];
    const NEEDS_A: &[Dependency] = &[Dependency::required("a")];
    for name in ["", "a/b"] {
        assert!(matches!(
            build(vec![Named(name, &[])]),
            Err(RuntimeError::InvalidName { .. })
        ));
    }
    assert!(matches!(
        build(vec![Named("a", &[]), Named("a", &[])]),
        Err(RuntimeError::DuplicateModule { module: "a" })
    ));
    assert!(matches!(
        build(vec![Named("a", NEEDS_B)]),
        Err(RuntimeError::MissingDependency {
            module: "a",
            dependency: "b"
        })
    ));
    assert!(matches!(
        build(vec![Named("a", NEEDS_B), Named("b", NEEDS_A)]),
        Err(RuntimeError::DependencyCycle { .. })
    ));
    let app = build(vec![Named("a", NEEDS_B), Named("b", &[]), Named("c", &[])]).unwrap();
    assert_eq!(app.module_names().collect::<Vec<_>>(), ["b", "a", "c"]);
}
