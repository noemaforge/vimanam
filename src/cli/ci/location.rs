//! The spec file a finding points at, as a URI and as a plain path.

use std::ffi::OsStr;
use std::path::{Component, Path, Prefix};

/// Where the compared spec is. Code scanning and annotations match files by
/// their path from the repository root, so that is what is used when the file
/// is inside a Git work tree, whatever directory the command ran in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::cli) struct SpecLocation {
    /// RFC 3986 reference: relative and percent-encoded, or `file://`.
    pub(super) uri: String,
    /// The same path unencoded, with `/` separators.
    pub(super) path: String,
    /// Whether `uri` is relative to the source root.
    pub(super) relative: bool,
}

impl SpecLocation {
    /// A path that is already relative to the repository root (Git-ref mode).
    pub(in crate::cli) fn in_repository(path: &Path) -> Self {
        let (mut uri, mut text) = (Vec::new(), Vec::new());
        for component in path.components() {
            if let Component::Normal(name) = component {
                uri.push(encode(name));
                text.push(name.to_string_lossy());
            }
        }
        if uri.is_empty() {
            uri.push(".".into());
            text.push(".".into());
        }
        Self {
            uri: uri.join("/"),
            path: text.join("/"),
            relative: true,
        }
    }

    /// A file or directory on disk: relative to its Git work tree, else to the
    /// current directory, else absolute. Symlinks are resolved, because code
    /// scanning does not show results for a symlinked path. A pipe such as
    /// `/dev/fd/63` has no path to resolve and is named as given.
    pub(in crate::cli) fn on_disk(path: &Path) -> Self {
        let full = path
            .canonicalize()
            .or_else(|_| std::path::absolute(path))
            .unwrap_or_else(|_| path.to_path_buf());
        let cwd = std::env::current_dir().and_then(|dir| dir.canonicalize());
        let root = full
            .ancestors()
            .find(|dir| dir.join(".git").exists())
            .or(cwd.as_deref().ok());
        match root.and_then(|root| full.strip_prefix(root).ok()) {
            Some(relative) => Self::in_repository(relative),
            None => Self::absolute(&full),
        }
    }

    fn absolute(path: &Path) -> Self {
        let (mut uri, mut text) = (String::from("file://"), String::new());
        for component in path.components() {
            match component {
                Component::Prefix(prefix) => match prefix.kind() {
                    Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => {
                        let drive = format!("{}:", drive as char);
                        uri.push('/');
                        uri.push_str(&drive);
                        text.push_str(&drive);
                    }
                    Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                        uri.push_str(&format!("{}/{}", encode(server), encode(share)));
                        text.push_str(&format!(
                            "//{}/{}",
                            server.to_string_lossy(),
                            share.to_string_lossy()
                        ));
                    }
                    _ => {
                        uri.push('/');
                        uri.push_str(&encode(prefix.as_os_str()));
                        text.push_str(&prefix.as_os_str().to_string_lossy());
                    }
                },
                Component::Normal(name) => {
                    uri.push('/');
                    uri.push_str(&encode(name));
                    text.push('/');
                    text.push_str(&name.to_string_lossy());
                }
                Component::RootDir | Component::CurDir | Component::ParentDir => {}
            }
        }
        Self {
            uri,
            path: text,
            relative: false,
        }
    }
}

/// Percent-encodes one path segment: everything but RFC 3986 unreserved
/// characters, so a `:` cannot read as a scheme nor `#` as a fragment.
fn encode(segment: &OsStr) -> String {
    #[cfg(unix)]
    let bytes = std::os::unix::ffi::OsStrExt::as_bytes(segment);
    #[cfg(not(unix))]
    let text = segment.to_string_lossy();
    #[cfg(not(unix))]
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_paths_are_relative_and_percent_encoded() {
        let location = SpecLocation::in_repository(Path::new("./api specs/v1:a#b%c,é.json"));
        assert_eq!(location.uri, "api%20specs/v1%3Aa%23b%25c%2C%C3%A9.json");
        assert_eq!(location.path, "api specs/v1:a#b%c,é.json");
        assert!(location.relative);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_outside_any_root_is_a_file_uri() {
        let location = SpecLocation::absolute(Path::new("/tmp/a b/spec.json"));
        assert_eq!(location.uri, "file:///tmp/a%20b/spec.json");
        assert_eq!(location.path, "/tmp/a b/spec.json");
        assert!(!location.relative);
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_use_forward_slashes() {
        let location = SpecLocation::absolute(Path::new(r"\\?\C:\a b\spec.json"));
        assert_eq!(location.uri, "file:///C:/a%20b/spec.json");
        assert_eq!(location.path, "C:/a b/spec.json");
    }

    #[test]
    fn a_work_tree_file_is_relative_to_its_root() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("repo/.git")).unwrap();
        std::fs::create_dir_all(dir.path().join("repo/api")).unwrap();
        let spec = dir.path().join("repo/api/spec.json");
        std::fs::write(&spec, "{}").unwrap();
        let location = SpecLocation::on_disk(&spec);
        assert_eq!(location.uri, "api/spec.json");
        assert!(location.relative);
    }
}
