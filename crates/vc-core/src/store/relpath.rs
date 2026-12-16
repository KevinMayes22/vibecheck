//! Relative-path helpers (normalising, nesting tests, parent stripping) used for roots and for the
//! root-relative paths of containers, loose files and scan errors. Paths are `/`-separated with no
//! leading or trailing slash; the empty string is the top. Comparisons are case-insensitive (NTFS).

use super::{Result, StoreError};

/// Normalise a user/OS supplied relative path: unify separators, drop empty and `.` segments and
/// reject `..`.
pub fn normalize(path: &str) -> Result<String> {
    let mut parts = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                return Err(StoreError::Invalid(format!(
                    "relative path may not contain '..': {path}"
                )));
            }
            other => parts.push(other),
        }
    }
    Ok(parts.join("/"))
}

fn components(path: &str) -> Vec<&str> {
    path.split('/').filter(|part| !part.is_empty()).collect()
}

fn eq_ignore_case(a: &str, b: &str) -> bool {
    a.chars()
        .flat_map(char::to_lowercase)
        .eq(b.chars().flat_map(char::to_lowercase))
}

/// True when `child` is `parent` or lies below it. The empty `parent` contains everything.
pub fn is_within(parent: &str, child: &str) -> bool {
    let parent = components(parent);
    let child = components(child);
    parent.len() <= child.len() && parent.iter().zip(&child).all(|(p, c)| eq_ignore_case(p, c))
}

/// True when `child` lies strictly below `parent`.
pub fn is_strictly_within(parent: &str, child: &str) -> bool {
    is_within(parent, child) && components(parent).len() < components(child).len()
}

/// The part of `child` below `parent`, or `None` when `child` is not strictly below it.
pub fn strip_parent(parent: &str, child: &str) -> Option<String> {
    if !is_strictly_within(parent, child) {
        return None;
    }
    let skip = components(parent).len();
    Some(components(child)[skip..].join("/"))
}

/// Join two normalised relative paths.
pub fn join(base: &str, rest: &str) -> String {
    match (base.is_empty(), rest.is_empty()) {
        (true, _) => rest.to_owned(),
        (_, true) => base.to_owned(),
        _ => format!("{base}/{rest}"),
    }
}
