//! The module graph: validation and a stable topological order (DECISIONS #9).

use std::collections::BTreeSet;

use crate::core::{Dependency, RuntimeError};

/// A module as the graph sees it: its name and dependencies.
///
/// ```
/// use pragma_runtime_app::graph::ModuleNode;
/// use pragma_runtime_app::core::Dependency;
///
/// const DEPENDENCIES: &[Dependency] = &[Dependency::required("physics")];
/// let node = ModuleNode { name: "combat", dependencies: DEPENDENCIES };
/// assert_eq!(node.dependencies.len(), 1);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleNode<'a> {
    /// The module's name.
    pub name: &'static str,
    /// Its dependencies.
    pub dependencies: &'a [Dependency],
}

fn oom() -> RuntimeError {
    RuntimeError::OutOfMemory {
        what: "the module graph",
    }
}

/// Validates the module graph and returns the modules' indices in build and start order.
///
/// The checks run in a fixed precedence, each scanning the modules in registration order, so
/// the same mistakes always give the same error: [`RuntimeError::DuplicateModule`] (the first
/// name seen twice) → [`RuntimeError::MissingDependency`] (the first module with a required
/// dependency that is not registered, its first such dependency) →
/// [`RuntimeError::DependencyCycle`]. A dependency, required or optional, on a registered module
/// orders the module after it; a module depending on itself is a cycle of one.
///
/// The order is the topological order that is smallest by registration index: among the modules
/// whose dependencies are all placed, the one registered first comes next. The same set of
/// modules registered in the same order always builds, starts and stops in the same order.
///
/// ```
/// use pragma_runtime_app::core::{Dependency, RuntimeError};
/// use pragma_runtime_app::graph::{ModuleNode, module_order};
///
/// const NEEDS_PHYSICS: &[Dependency] = &[Dependency::required("physics")];
/// const NEEDS_AUDIO: &[Dependency] = &[Dependency::optional("audio")];
/// let modules = [
///     ModuleNode { name: "combat", dependencies: NEEDS_PHYSICS },
///     ModuleNode { name: "physics", dependencies: NEEDS_AUDIO }, // audio is absent: ignored
///     ModuleNode { name: "ui", dependencies: &[] },
/// ];
/// assert_eq!(module_order(&modules)?, [1, 0, 2]);
///
/// const NEEDS_COMBAT: &[Dependency] = &[Dependency::required("combat")];
/// let cycle = [
///     ModuleNode { name: "combat", dependencies: NEEDS_PHYSICS },
///     ModuleNode { name: "physics", dependencies: NEEDS_COMBAT },
/// ];
/// assert_eq!(
///     module_order(&cycle),
///     Err(RuntimeError::DependencyCycle { modules: vec!["combat", "physics"] })
/// );
/// # Ok::<(), RuntimeError>(())
/// ```
///
/// # Errors
///
/// As described above; [`RuntimeError::OutOfMemory`] if the working lists cannot grow.
pub fn module_order(modules: &[ModuleNode<'_>]) -> Result<Vec<usize>, RuntimeError> {
    let count = modules.len();
    // Names sorted for lookup; a duplicate is the first module whose name an earlier one has.
    let mut names: Vec<(&'static str, usize)> = Vec::new();
    names.try_reserve(count).map_err(|_| oom())?;
    for (index, module) in modules.iter().enumerate() {
        match names.binary_search_by(|(name, _)| name.cmp(&module.name)) {
            Ok(_) => {
                return Err(RuntimeError::DuplicateModule {
                    module: module.name,
                });
            }
            Err(at) => names.insert(at, (module.name, index)),
        }
    }
    let find = |name: &str| {
        names
            .binary_search_by(|(n, _)| (*n).cmp(name))
            .ok()
            .and_then(|i| names.get(i))
            .map(|(_, index)| *index)
    };

    // Edges as dependency lists of indices; missing required dependencies are errors.
    let mut depends_on: Vec<Vec<usize>> = Vec::new();
    depends_on.try_reserve(count).map_err(|_| oom())?;
    for module in modules {
        let mut edges = Vec::new();
        edges
            .try_reserve(module.dependencies.len())
            .map_err(|_| oom())?;
        for dependency in module.dependencies {
            match find(dependency.name()) {
                Some(index) => edges.push(index),
                None if dependency.is_required() => {
                    return Err(RuntimeError::MissingDependency {
                        module: module.name,
                        dependency: dependency.name(),
                    });
                }
                None => {}
            }
        }
        depends_on.push(edges);
    }

    // Kahn's algorithm, always taking the ready module registered first.
    let mut dependents: Vec<Vec<usize>> = Vec::new();
    dependents.try_reserve(count).map_err(|_| oom())?;
    dependents.resize_with(count, Vec::new);
    let mut waiting: Vec<usize> = Vec::new();
    waiting.try_reserve(count).map_err(|_| oom())?;
    for (index, edges) in depends_on.iter().enumerate() {
        waiting.push(edges.len());
        for &dependency in edges {
            if let Some(list) = dependents.get_mut(dependency) {
                list.try_reserve(1).map_err(|_| oom())?;
                list.push(index);
            }
        }
    }
    let mut ready: BTreeSet<usize> = waiting
        .iter()
        .enumerate()
        .filter(|(_, w)| **w == 0)
        .map(|(i, _)| i)
        .collect();
    let mut order = Vec::new();
    order.try_reserve(count).map_err(|_| oom())?;
    while let Some(next) = ready.pop_first() {
        order.push(next);
        for &dependent in dependents.get(next).map_or(&[][..], Vec::as_slice) {
            if let Some(w) = waiting.get_mut(dependent) {
                *w = w.saturating_sub(1);
                if *w == 0 {
                    ready.insert(dependent);
                }
            }
        }
    }
    if order.len() == count {
        return Ok(order);
    }
    Err(RuntimeError::DependencyCycle {
        modules: find_cycle(modules, &depends_on, &waiting)?,
    })
}

/// A cycle among the modules Kahn's algorithm could not place (`waiting > 0`): from the first
/// such module, follow the first unplaced dependency until a module repeats.
fn find_cycle(
    modules: &[ModuleNode<'_>],
    depends_on: &[Vec<usize>],
    waiting: &[usize],
) -> Result<Vec<&'static str>, RuntimeError> {
    let unplaced = |i: usize| waiting.get(i).is_some_and(|w| *w > 0);
    let mut path: Vec<usize> = Vec::new();
    path.try_reserve(modules.len()).map_err(|_| oom())?;
    let mut current = (0..modules.len()).find(|&i| unplaced(i));
    while let Some(node) = current {
        if let Some(start) = path.iter().position(|&p| p == node) {
            return path
                .get(start..)
                .unwrap_or_default()
                .iter()
                .map(|&i| modules.get(i).map(|m| m.name).ok_or_else(oom))
                .collect();
        }
        path.push(node);
        // Every unplaced module waits for at least one unplaced dependency.
        current = depends_on
            .get(node)
            .and_then(|edges| edges.iter().copied().find(|&d| unplaced(d)));
    }
    // Unreachable for a graph Kahn's algorithm could not order; reported as an empty cycle
    // rather than a panic.
    Ok(Vec::new())
}
