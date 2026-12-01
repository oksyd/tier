use std::collections::BTreeMap;

use super::parse_array_index_segment;

pub(crate) fn normalize_path(path: &str) -> String {
    path.trim_matches('.').to_owned()
}

pub(crate) fn join_path(parent: &str, child: &str) -> String {
    if parent.is_empty() {
        child.to_owned()
    } else {
        format!("{parent}.{child}")
    }
}

pub(crate) fn path_matches_pattern(path: &str, pattern: &str) -> bool {
    let mut actual = segment_iter(path);
    let matched = segment_iter(pattern).all(|expected| {
        actual
            .next()
            .is_some_and(|actual| expected == "*" || actual == expected)
    });
    matched && actual.next().is_none()
}

pub(crate) fn path_starts_with_pattern(path: &str, pattern: &str) -> bool {
    let mut actual = segment_iter(path);
    segment_iter(pattern).all(|expected| {
        actual
            .next()
            .is_some_and(|actual| expected == "*" || actual == expected)
    })
}

pub(crate) fn path_overlaps_pattern(path: &str, pattern: &str) -> bool {
    segment_iter(path)
        .zip(segment_iter(pattern))
        .all(|(actual, expected)| expected == "*" || actual == "*" || actual == expected)
}

pub(crate) fn path_is_at_or_below(path: &str, parent: &str) -> bool {
    path_child_segments(path, parent).is_some()
}

pub(crate) fn path_child_segments<'a>(
    path: &'a str,
    parent: &str,
) -> Option<impl Iterator<Item = &'a str> + Clone> {
    let mut children = segment_iter(path);
    for expected in segment_iter(parent) {
        if children.next() != Some(expected) {
            return None;
        }
    }
    Some(children)
}

pub(crate) fn direct_child_array_index(container_path: &str, entry_path: &str) -> Option<usize> {
    path_child_segments(entry_path, container_path)?
        .next()
        .and_then(|segment| parse_array_index_segment(segment).ok())
}

pub(crate) fn concrete_paths_overlap(left: &str, right: &str) -> bool {
    path_is_at_or_below(left, right) || path_is_at_or_below(right, left)
}

pub(crate) fn canonicalize_path_with_aliases(
    path: &str,
    aliases: &BTreeMap<String, String>,
) -> String {
    let normalized = normalize_path(path);
    if normalized.is_empty() || aliases.is_empty() {
        return normalized;
    }

    let path_segments = normalized.split('.').collect::<Vec<_>>();
    let mut best = None;

    for (alias, canonical) in aliases {
        let alias_segments = alias.split('.').collect::<Vec<_>>();
        if alias_segments.len() > path_segments.len() {
            continue;
        }

        let matched = alias_segments
            .iter()
            .zip(path_segments.iter())
            .all(|(expected, actual)| *expected == "*" || expected == actual);
        if !matched {
            continue;
        }

        let specificity = alias_segments
            .iter()
            .filter(|segment| **segment != "*")
            .count();
        let rank = (alias_segments.len(), specificity);
        if best
            .as_ref()
            .is_none_or(|(best_rank, _, _)| rank > *best_rank)
        {
            best = Some((rank, canonical, alias_segments));
        }
    }

    match best {
        Some((_, canonical, alias_segments)) => {
            rewrite_alias_path(&path_segments, &alias_segments, canonical)
        }
        None => normalized,
    }
}

pub(crate) fn rewrite_alias_path(
    path_segments: &[&str],
    alias_segments: &[&str],
    canonical: &str,
) -> String {
    let segments = canonical
        .split('.')
        .filter(|segment| !segment.is_empty())
        .enumerate()
        .map(|(index, segment)| {
            if segment == "*" && alias_segments.get(index) == Some(&"*") {
                path_segments[index]
            } else {
                segment
            }
        })
        .chain(path_segments[alias_segments.len()..].iter().copied());
    let mut rewritten = String::new();
    for (index, segment) in segments.enumerate() {
        if index > 0 {
            rewritten.push('.');
        }
        rewritten.push_str(segment);
    }
    rewritten.truncate(rewritten.trim_end_matches('.').len());
    let leading_dots = rewritten.len() - rewritten.trim_start_matches('.').len();
    rewritten.drain(..leading_dots);
    rewritten
}

pub(crate) fn path_segments(path: &str) -> Vec<&str> {
    segment_iter(path).collect()
}

fn segment_iter(path: &str) -> impl Iterator<Item = &str> + Clone {
    path.split('.').filter(|segment| !segment.is_empty())
}

#[cfg(test)]
mod tests {
    use super::{
        concrete_paths_overlap, direct_child_array_index, path_child_segments, path_is_at_or_below,
        path_matches_pattern, path_overlaps_pattern, path_starts_with_pattern,
    };

    #[test]
    fn wildcard_matching_distinguishes_exact_paths_prefixes_and_overlaps() {
        for (path, pattern, exact, prefix, overlap) in [
            ("", "", true, true, true),
            ("db.token", "db.*", true, true, true),
            ("db", "db.*", false, false, true),
            ("db.token.value", "db.*", false, true, true),
            ("db", "", false, true, true),
            ("", "db", false, false, true),
            ("db.*", "db.token", false, false, true),
            ("db.token", "database.*", false, false, false),
            (".db..token.", "db.token", true, true, true),
            ("lookup.00.token", "lookup.0.*", false, false, false),
        ] {
            assert_eq!(
                path_matches_pattern(path, pattern),
                exact,
                "{path} / {pattern}"
            );
            assert_eq!(
                path_starts_with_pattern(path, pattern),
                prefix,
                "{path} / {pattern}"
            );
            assert_eq!(
                path_overlaps_pattern(path, pattern),
                overlap,
                "{path} / {pattern}"
            );
        }
    }

    #[test]
    fn concrete_path_prefix_checks_are_segment_aware() {
        assert!(path_is_at_or_below("db.token", "db"));
        assert!(path_is_at_or_below("db", "db"));
        assert!(path_is_at_or_below("db", ""));
        assert!(!path_is_at_or_below("database.token", "db"));
        assert!(!path_is_at_or_below("db", "db.token"));
    }

    #[test]
    fn concrete_path_overlap_checks_are_segment_aware() {
        assert!(concrete_paths_overlap("db", "db.token"));
        assert!(concrete_paths_overlap("db.token", "db"));
        assert!(concrete_paths_overlap("db.token", "db.token"));
        assert!(!concrete_paths_overlap("db", "database"));
        assert!(!concrete_paths_overlap("db.token", "db_token"));
    }

    #[test]
    fn child_path_segments_return_descendant_tail() {
        assert_eq!(
            path_child_segments("users.0.name", "users")
                .map(|segments| segments.collect::<Vec<_>>()),
            Some(vec!["0", "name"])
        );
        assert_eq!(
            path_child_segments("users.0.name", "").map(|segments| segments.collect::<Vec<_>>()),
            Some(vec!["users", "0", "name"])
        );
        assert_eq!(
            path_child_segments("users", "users").map(|segments| segments.collect::<Vec<_>>()),
            Some(Vec::new())
        );
        assert!(path_child_segments("users_profile.0", "users").is_none());
    }

    #[test]
    fn direct_child_array_index_is_segment_aware() {
        assert_eq!(direct_child_array_index("users", "users.0.name"), Some(0));
        assert_eq!(direct_child_array_index("", "0.name"), Some(0));
        assert_eq!(direct_child_array_index("users", "users_profile.0"), None);
        assert_eq!(direct_child_array_index("users.0", "users.0.name"), None);
    }
}
