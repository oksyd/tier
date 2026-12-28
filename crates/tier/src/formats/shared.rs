pub(super) fn has_valid_percent_escapes(value: &str) -> bool {
    let mut bytes = value.as_bytes();
    while let Some((_, tail)) = bytes.split_once(|&byte| byte == b'%') {
        let [first, second, rest @ ..] = tail else {
            return false;
        };
        if !first.is_ascii_hexdigit() || !second.is_ascii_hexdigit() {
            return false;
        }
        bytes = rest;
    }
    true
}

pub(super) fn has_no_space_or_control(value: &str) -> bool {
    value
        .chars()
        .all(|ch| !ch.is_whitespace() && !ch.is_control())
}
