use std::borrow::Cow;
use std::collections::BTreeMap;

pub(in crate::loader) fn best_path_suggestion(
    path: &str,
    suggestion_paths: &BTreeMap<&str, &str>,
) -> Option<String> {
    let (parent, leaf) = split_leaf(path);
    let candidates = suggestion_paths
        .iter()
        .filter_map(|(candidate, canonical)| {
            let destination = materialize_pattern_for_path(canonical, path);
            // A wildcard can expand to the rejected spelling itself.
            (destination != path)
                .then(|| (materialize_pattern_for_path(candidate, path), destination))
        });

    let sibling = candidates
        .clone()
        .filter_map(|(candidate, destination)| {
            let (candidate_parent, candidate_leaf) = split_leaf(&candidate);
            (candidate_parent == parent).then(|| (levenshtein(leaf, candidate_leaf), destination))
        })
        .min_by_key(|(distance, _)| *distance);
    if let Some((0..=3, suggestion)) = sibling {
        return Some(suggestion.into_owned());
    }

    let (distance, suggestion) = candidates
        .map(|(candidate, destination)| (levenshtein(path, &candidate), destination))
        .min_by_key(|(distance, _)| *distance)?;
    let max_len = path.chars().count().max(suggestion.chars().count());
    (distance <= (max_len / 3).max(2)).then(|| suggestion.into_owned())
}

fn split_leaf(path: &str) -> (&str, &str) {
    path.rsplit_once('.').unwrap_or(("", path))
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
        let candidates = BTreeMap::from([("乙乙.乙乙", "乙乙.乙乙")]);
        assert_eq!(best_path_suggestion("甲甲.甲甲", &candidates), None);
        let candidates = BTreeMap::from([("服务.端口", "服务.端口")]);
        assert_eq!(
            best_path_suggestion("服务.端囗", &candidates).as_deref(),
            Some("服务.端口"),
        );
    }

    #[test]
    fn suggestions_materialize_wildcards_in_the_selected_canonical_path() {
        let candidates = BTreeMap::from([("services.*.port", "services.*.listen_port")]);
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
