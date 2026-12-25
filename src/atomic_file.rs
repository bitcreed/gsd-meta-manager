//! The one writer for small files that are replaced as a whole.

use std::io::{self, Write};
use std::path::Path;

/// Replace the file at `path` with `contents`, with the permission bits `mode` on Unix.
///
/// The bytes go to a new temp file in the folder of `path`, which is then renamed onto
/// `path`. So a link at `path` is replaced and not followed, two writers never share a
/// temp file, and a write that fails leaves the old file and no temp file behind.
/// Nothing is synced to the disk.
pub(crate) fn write_atomic(path: &Path, contents: &[u8], mode: u32) -> io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(contents)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file()
            .set_permissions(std::fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn a_written_file_has_its_mode_and_replaces_a_link() {
        for mode in [0o600, 0o644] {
            let dir = tempfile::tempdir().unwrap();
            let target = dir.path().join("target");
            fs::write(&target, "kept").unwrap();
            let path = dir.path().join("file");
            symlink(&target, &path).unwrap();

            write_atomic(&path, b"new", mode).unwrap();

            let meta = fs::symlink_metadata(&path).unwrap();
            assert!(meta.is_file(), "the link is replaced");
            assert_eq!(meta.permissions().mode() & 0o777, mode);
            assert_eq!(fs::read_to_string(&path).unwrap(), "new");
            assert_eq!(fs::read_to_string(&target).unwrap(), "kept");
        }
    }
}
