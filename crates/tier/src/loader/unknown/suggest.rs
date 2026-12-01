use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crate::error::UnknownField;
use crate::loader::SourceTrace;
use crate::loader::path::normalize_external_path;
use crate::report::ConfigReport;

pub(in crate::loader) fn merge_suggestion_paths(
    base: &BTreeMap<String, String>,
    known_paths: &BTreeSet<String>,
) -> BTreeMap<String, String> {
    let mut merged = base.clone();
    for path in known_paths {
        merged.entry(path.clone()).or_insert_with(|| path.clone());
    }
    merged
}

pub(in crate::loader) fn unknown_fields_from_paths(
    paths: Vec<String>,
    suggestion_paths: &BTreeMap<String, String>,
    report: &ConfigReport,
) -> Vec<UnknownField> {
    paths
        .into_iter()
        .map(|path| normalize_external_path(&path))
        .filter(|path| !suggestion_paths.contains_key(path))
        .map(|path| {
            let source = find_source_for_unknown_path(report, &path);
            let suggestion = best_path_suggestion(&path, suggestion_paths);
            UnknownField::new(path)
                .with_source(source)
                .with_suggestion(suggestion)
        })
        .collect()
}

pub(in crate::loader) fn find_source_for_unknown_path(
    report: &ConfigReport,
    path: &str,
) -> Option<SourceTrace> {
    let mut current = Some(normalize_external_path(path));
    while let Some(candidate) = current {
        if let Some(source) = report.latest_source_for(&candidate) {
            return Some(source);
        }
        current = candidate
            .rsplit_once('.')
            .map(|(parent, _)| parent.to_owned())
            .filter(|parent| !parent.is_empty());
    }
    None
}

pub(in crate::loader) fn best_path_suggestion(
    path: &str,
    suggestion_paths: &BTreeMap<String, String>,
) -> Option<String> {
    if suggestion_paths.is_empty() {
        return None;
    }

    let normalized = normalize_external_path(path);
    if let Some(suggestion) = best_sibling_path_suggestion(&normalized, suggestion_paths) {
        return Some(suggestion);
    }

    best_global_path_suggestion(&normalized, suggestion_paths)
}

fn best_sibling_path_suggestion(
    normalized: &str,
    suggestion_paths: &BTreeMap<String, String>,
) -> Option<String> {
    let (parent, leaf) = normalized
        .rsplit_once('.')
        .map_or(("", normalized), |(parent, leaf)| (parent, leaf));

    let mut best = None;
    for (candidate, canonical) in suggestion_paths {
        let display_candidate = materialize_pattern_for_path(candidate, normalized);
        let (candidate_parent, candidate_leaf) = display_candidate
            .rsplit_once('.')
            .map_or(("", display_candidate.as_ref()), |(parent, leaf)| {
                (parent, leaf)
            });
        if candidate_parent != parent {
            continue;
        }

        record_better_suggestion(&mut best, levenshtein(leaf, candidate_leaf), canonical);
    }

    best.and_then(|(distance, canonical)| {
        (distance <= 3).then(|| materialize_pattern_for_path(canonical, normalized).into_owned())
    })
}

fn best_global_path_suggestion(
    normalized: &str,
    suggestion_paths: &BTreeMap<String, String>,
) -> Option<String> {
    let mut best = None;
    for (candidate, canonical) in suggestion_paths {
        let display_candidate = materialize_pattern_for_path(candidate, normalized);
        record_better_suggestion(
            &mut best,
            levenshtein(normalized, &display_candidate),
            canonical,
        );
    }

    best.and_then(|(distance, canonical)| {
        let suggestion = materialize_pattern_for_path(canonical, normalized);
        let max_len = normalized.chars().count().max(suggestion.chars().count());
        (distance <= (max_len / 3).max(2)).then(|| suggestion.into_owned())
    })
}

fn record_better_suggestion<'a>(
    best: &mut Option<(usize, &'a str)>,
    distance: usize,
    candidate: &'a str,
) {
    if best.is_none_or(|(best_distance, _)| distance < best_distance) {
        *best = Some((distance, candidate));
    }
}

fn materialize_pattern_for_path<'a>(pattern: &'a str, actual_path: &str) -> Cow<'a, str> {
    if !pattern.contains('*')
        && !pattern.starts_with('.')
        && !pattern.ends_with('.')
        && !pattern.contains("..")
    {
        return Cow::Borrowed(pattern);
    }
    let mut actual_segments = actual_path.split('.').filter(|segment| !segment.is_empty());
    let mut rendered = String::new();
    for segment in pattern.split('.').filter(|segment| !segment.is_empty()) {
        let actual = actual_segments.next();
        if !rendered.is_empty() {
            rendered.push('.');
        }
        rendered.push_str(if segment == "*" {
            actual.unwrap_or("<item>")
        } else {
            segment
        });
    }
    Cow::Owned(rendered)
}

fn levenshtein(left: &str, right: &str) -> usize {
    if left == right {
        return 0;
    }
    if left.is_empty() {
        return right.chars().count();
    }
    if right.is_empty() {
        return left.chars().count();
    }

    let right_chars = right.chars().collect::<Vec<_>>();
    let mut previous = (0..=right_chars.len()).collect::<Vec<_>>();
    let mut current = vec![0; right_chars.len() + 1];

    for (left_index, left_char) in left.chars().enumerate() {
        current[0] = left_index + 1;
        for (right_index, right_char) in right_chars.iter().enumerate() {
            let cost = usize::from(left_char != *right_char);
            current[right_index + 1] = (current[right_index] + 1)
                .min(previous[right_index + 1] + 1)
                .min(previous[right_index] + cost);
        }
        std::mem::swap(&mut previous, &mut current);
    }

    previous[right_chars.len()]
}

#[cfg(test)]
mod tests {
    use super::{best_path_suggestion, materialize_pattern_for_path};
    use std::collections::BTreeMap;

    #[test]
    fn unrelated_unicode_paths_do_not_receive_global_suggestions() {
        let candidates = BTreeMap::from([("乙乙.乙乙".to_owned(), "乙乙.乙乙".to_owned())]);
        assert_eq!(best_path_suggestion("甲甲.甲甲", &candidates), None);
        let candidates = BTreeMap::from([("服务.端口".to_owned(), "服务.端口".to_owned())]);
        assert_eq!(
            best_path_suggestion("服务.端囗", &candidates).as_deref(),
            Some("服务.端口"),
        );
    }

    #[test]
    fn suggestions_materialize_wildcards_in_the_selected_canonical_path() {
        let candidates = BTreeMap::from([(
            "services.*.port".to_owned(),
            "services.*.listen_port".to_owned(),
        )]);
        assert_eq!(
            best_path_suggestion("services.edge.prt", &candidates).as_deref(),
            Some("services.edge.listen_port"),
        );
        assert_eq!(
            materialize_pattern_for_path(".services..*..port.", ".services..edge..prt."),
            "services.edge.port",
        );
        assert_eq!(
            materialize_pattern_for_path("services.*", "services"),
            "services.<item>"
        );
    }
}
