use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ArrayIndexSegment {
    Index(usize),
    NonNumeric,
    Invalid(String),
}

pub(crate) const MAX_ARRAY_INDEX: usize = 1_048_575;

pub(crate) fn normalize_external_path(path: &str) -> Result<String, String> {
    normalize_external_path_with_explicit_arrays(path).map(|(path, _)| path)
}

/// Normalize each field and its optional bracket indices directly into the
/// dotted path. Dotted numbers retain their spelling until the shape is known.
pub(crate) fn normalize_external_path_with_explicit_arrays(
    path: &str,
) -> Result<(String, BTreeSet<usize>), String> {
    let mut normalized = String::with_capacity(path.len());
    let mut explicit = BTreeSet::new();
    let mut depth = 0;
    let mut rest = if path == "." { "" } else { path };
    while !rest.is_empty() {
        let end = rest.find(['.', '[', ']']).unwrap_or(rest.len());
        let (field, tail) = rest.split_at(end);
        if tail.starts_with(']') {
            return Err("unexpected `]` in configuration path".to_owned());
        }
        if field.is_empty() {
            return Err(if tail.starts_with('[') {
                "array indices must follow a field name"
            } else {
                "empty path segment in configuration path"
            }
            .to_owned());
        }
        if depth > 0 {
            normalized.push('.');
        }
        normalized.push_str(field);
        depth += 1;
        rest = tail;

        while let Some(indices) = rest.strip_prefix('[') {
            let (index, tail) = indices
                .split_once(']')
                .ok_or_else(|| "unclosed `[` in configuration path".to_owned())?;
            if index.is_empty() {
                return Err("empty array index in configuration path".to_owned());
            }
            parse_array_index_segment(index)?;
            explicit.insert(depth);
            depth += 1;
            normalized.push('.');
            normalized.push_str(canonical_index(index));
            rest = tail;
        }
        if rest.is_empty() {
            break;
        }
        rest = rest.strip_prefix('.').ok_or_else(|| {
            "expected `.` or `[` after an array index in configuration path".to_owned()
        })?;
        if rest.is_empty() {
            return Err("configuration path cannot end with `.`".to_owned());
        }
    }
    Ok((normalized, explicit))
}

pub(crate) fn render_path_with_explicit_array_segments(
    path: &str,
    explicit_array_segments: &BTreeSet<usize>,
) -> String {
    let mut rendered = String::with_capacity(path.len() + explicit_array_segments.len());
    for (index, segment) in path.split('.').filter(|s| !s.is_empty()).enumerate() {
        if explicit_array_segments.contains(&index) && !rendered.is_empty() {
            rendered.push('[');
            rendered.push_str(segment);
            rendered.push(']');
            continue;
        }

        if !rendered.is_empty() {
            rendered.push('.');
        }
        rendered.push_str(segment);
    }
    rendered
}

pub(crate) fn parse_array_index_segment(segment: &str) -> Result<usize, String> {
    match classify_array_index_segment(segment) {
        ArrayIndexSegment::Index(index) => Ok(index),
        ArrayIndexSegment::NonNumeric => {
            Err("array indices in configuration paths must be numeric".to_owned())
        }
        ArrayIndexSegment::Invalid(message) => Err(message),
    }
}

pub(crate) fn classify_array_index_segment(segment: &str) -> ArrayIndexSegment {
    if segment.is_empty() || !segment.chars().all(|ch| ch.is_ascii_digit()) {
        return ArrayIndexSegment::NonNumeric;
    }
    let index = segment
        .parse::<usize>()
        .map_err(|_| "array indices in configuration paths must fit in usize".to_owned());
    let index = match index {
        Ok(index) => index,
        Err(message) => return ArrayIndexSegment::Invalid(message),
    };
    if let Err(message) = checked_array_len_for_index(index) {
        return ArrayIndexSegment::Invalid(message);
    }
    ArrayIndexSegment::Index(index)
}

// The caller has verified that this is a numeric array index.
pub(super) fn canonical_index(segment: &str) -> &str {
    match segment.trim_start_matches('0') {
        "" => "0",
        digits => digits,
    }
}

pub(crate) fn is_array_index_segment(segment: &str) -> bool {
    matches!(
        classify_array_index_segment(segment),
        ArrayIndexSegment::Index(_)
    )
}

pub(crate) fn padded_index(segment: &str) -> Option<&str> {
    (segment.starts_with('0') && segment.len() > 1 && is_array_index_segment(segment))
        .then(|| canonical_index(segment))
}

pub(crate) fn checked_array_len_for_index(index: usize) -> Result<usize, String> {
    if index > MAX_ARRAY_INDEX {
        return Err(format!(
            "array indices in configuration paths must be <= {MAX_ARRAY_INDEX}"
        ));
    }
    Ok(index + 1)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::render_path_with_explicit_array_segments;

    #[test]
    fn renders_explicit_array_segments_as_external_bracket_paths() {
        assert_eq!(
            render_path_with_explicit_array_segments(
                "matrix.0.1.password",
                &BTreeSet::from([1, 2]),
            ),
            "matrix[0][1].password"
        );
    }

    #[test]
    fn renders_dot_paths_without_explicit_array_segments_unchanged() {
        assert_eq!(
            render_path_with_explicit_array_segments("value.0.password", &BTreeSet::new()),
            "value.0.password"
        );
    }
}
