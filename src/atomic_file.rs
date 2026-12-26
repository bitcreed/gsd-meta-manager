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
    let mut tmp = tempfile::NamedTempFile::new_in(folder_of(path))?;
    tmp.write_all(contents)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file()
            .set_permissions(std::fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    put_in_place(tmp, path)
}

/// [`write_atomic`] with the permission bits `path` has or, when no regular file is
/// there, those the umask leaves a new file. A link at `path` is replaced like any other
/// thing that is not a regular file; what it points to is neither read nor changed.
///
/// The temp file has its final bits before the content goes in, so nobody can read the
/// content there who could not read the file. An error to look at `path` is returned, for
/// its bits are unknown then.
pub(crate) fn write_atomic_keeping_mode(path: &Path, contents: &[u8]) -> io::Result<()> {
    let mut tmp = temp_file_with_mode_of(path)?;
    tmp.write_all(contents)?;
    put_in_place(tmp, path)
}

#[cfg(unix)]
fn temp_file_with_mode_of(path: &Path) -> io::Result<tempfile::NamedTempFile> {
    use std::fs::Permissions;
    use std::os::unix::fs::PermissionsExt;
    let kept = match std::fs::symlink_metadata(path) {
        Ok(found) => found
            .is_file()
            .then(|| Permissions::from_mode(found.permissions().mode() & 0o777)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let dir = folder_of(path);
    let Some(kept) = kept else {
        // The umask narrows this, as it does for every new file.
        return tempfile::Builder::new()
            .permissions(Permissions::from_mode(0o666))
            .tempfile_in(dir);
    };
    let tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.as_file().set_permissions(kept)?;
    Ok(tmp)
}

#[cfg(not(unix))]
fn temp_file_with_mode_of(path: &Path) -> io::Result<tempfile::NamedTempFile> {
    tempfile::NamedTempFile::new_in(folder_of(path))
}

fn folder_of(path: &Path) -> &Path {
    path.parent().unwrap_or_else(|| Path::new("."))
}

fn put_in_place(tmp: tempfile::NamedTempFile, path: &Path) -> io::Result<()> {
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

    #[test]
    fn a_link_is_replaced_by_a_file_of_its_own_mode() {
        let dir = tempfile::tempdir().unwrap();
        let mode = |name: &str| {
            let meta = fs::symlink_metadata(dir.path().join(name)).unwrap();
            assert!(meta.is_file(), "{name}");
            meta.permissions().mode() & 0o777
        };
        let target = dir.path().join("target");
        fs::write(&target, "kept").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o400)).unwrap();
        fs::write(dir.path().join("beside"), "").unwrap();
        let path = dir.path().join("file");
        symlink(&target, &path).unwrap();

        write_atomic_keeping_mode(&path, b"new").unwrap();

        assert_eq!(mode("file"), mode("beside"), "the mode of any new file");
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(mode("target"), 0o400);
        assert_eq!(fs::read_to_string(&target).unwrap(), "kept");
    }
}
