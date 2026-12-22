//! Owner-only creation for Weave data. Never change the process umask.
//! Windows inherits the ACL of the containing user folder.
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

/// Create each missing component privately, preserving existing parents.
pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    #[cfg(not(unix))]
    return fs::create_dir_all(path);
    #[cfg(unix)]
    {
        let missing: Vec<_> = path
            .ancestors()
            .take_while(|dir| !dir.as_os_str().is_empty() && !dir.is_dir())
            .collect();
        for dir in missing.into_iter().rev() {
            match fs::DirBuilder::new().mode(0o700).create(dir) {
                // Restore owner bits even when the umask removes them.
                Ok(()) => fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?,
                Err(e) if e.kind() == ErrorKind::AlreadyExists && dir.is_dir() => (),
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

/// A temporary file replacing an existing file should retain its access bits.
#[cfg(unix)]
pub fn replacement_permissions(path: &Path) -> io::Result<fs::Permissions> {
    let mode = match path.metadata() {
        Ok(meta) => meta.permissions().mode() & 0o777,
        Err(e) if e.kind() == ErrorKind::NotFound => 0o600,
        Err(e) => return Err(e),
    };
    Ok(fs::Permissions::from_mode(mode))
}

/// Exclusive creation, also used by profile locks.
pub fn create_new(path: &Path) -> io::Result<File> {
    open_new(path, false)
}

fn open_new(path: &Path, append: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).append(append).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let file = options.open(path)?;
    #[cfg(unix)]
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    Ok(file)
}

/// Reserve an empty file before handing its path to SQLite.
pub fn ensure_file(path: &Path) -> io::Result<()> {
    match create_new(path) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == ErrorKind::AlreadyExists && path.is_file() => Ok(()),
        Err(e) => Err(e),
    }
}

pub fn append(path: &Path) -> io::Result<File> {
    match open_new(path, true) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            OpenOptions::new().append(true).open(path)
        }
        result => result,
    }
}

pub fn create(path: &Path) -> io::Result<File> {
    match create_new(path) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            OpenOptions::new().write(true).truncate(true).open(path)
        }
        result => result,
    }
}

pub fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    create(path.as_ref())?.write_all(bytes.as_ref())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn private_creation_preserves_existing_modes() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().join("shared");
        fs::create_dir(&parent).unwrap();
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o750)).unwrap();
        let nested = parent.join("out/run-1");
        create_dir_all(&nested).unwrap();
        let mode = |p: &Path| p.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&parent), 0o750);
        assert_eq!(mode(&parent.join("out")), 0o700);
        assert_eq!(mode(&nested), 0o700);
        let path = nested.join("report.csv");
        write(&path, "first").unwrap();
        assert_eq!(mode(&path), 0o600);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        write(&path, "second").unwrap();
        append(&path).unwrap().write_all(b" row").unwrap();
        assert_eq!(mode(&path), 0o640);
        assert_eq!(fs::read_to_string(path).unwrap(), "second row");
    }
}
