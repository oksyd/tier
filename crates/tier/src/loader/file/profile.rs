use std::path::PathBuf;

use crate::ConfigError;

pub(super) fn resolve_profile_path(
    path: PathBuf,
    profile: Option<&str>,
) -> Result<PathBuf, ConfigError> {
    const PLACEHOLDER: &[u8] = b"{profile}";
    if !path
        .as_os_str()
        .as_encoded_bytes()
        .windows(PLACEHOLDER.len())
        .any(|part| part == PLACEHOLDER)
    {
        return Ok(path);
    }
    let Some(profile) = profile else {
        return Err(ConfigError::MissingProfile { path });
    };

    #[cfg(unix)]
    {
        use std::ffi::OsString;
        use std::os::unix::ffi::{OsStrExt, OsStringExt};

        Ok(PathBuf::from(OsString::from_vec(replace_units(
            path.as_os_str().as_bytes(),
            PLACEHOLDER,
            profile.as_bytes(),
        ))))
    }
    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::{OsStrExt, OsStringExt};

        Ok(PathBuf::from(OsString::from_wide(&replace_units(
            &path.as_os_str().encode_wide().collect::<Vec<_>>(),
            &"{profile}".encode_utf16().collect::<Vec<_>>(),
            &profile.encode_utf16().collect::<Vec<_>>(),
        ))))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let raw = path.to_str().ok_or_else(|| ConfigError::InvalidArg {
            arg: path.display().to_string(),
            message: "profile placeholders require a Unicode path on this platform".to_owned(),
        })?;
        Ok(PathBuf::from(raw.replace("{profile}", profile)))
    }
}

#[cfg(any(unix, windows))]
fn replace_units<T: Copy + PartialEq>(mut path: &[T], placeholder: &[T], profile: &[T]) -> Vec<T> {
    let mut resolved = Vec::with_capacity(path.len());
    while let Some(start) = path
        .windows(placeholder.len())
        .position(|part| part == placeholder)
    {
        resolved.extend_from_slice(&path[..start]);
        resolved.extend_from_slice(profile);
        path = &path[start + placeholder.len()..];
    }
    resolved.extend_from_slice(path);
    resolved
}

#[cfg(all(test, any(unix, windows)))]
mod tests {
    use super::replace_units;

    #[test]
    fn utf16_profile_replacement_preserves_unpaired_surrogates() {
        let mut path = vec![0xd800];
        path.extend("{profile}-{profile}".encode_utf16());
        let placeholder: Vec<_> = "{profile}".encode_utf16().collect();
        let profile: Vec<_> = "生产🚀".encode_utf16().collect();
        let mut expected = vec![0xd800];
        expected.extend("生产🚀-生产🚀".encode_utf16());
        assert_eq!(replace_units(&path, &placeholder, &profile), expected);
    }
}
