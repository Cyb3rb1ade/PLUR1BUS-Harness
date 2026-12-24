//! Size-rotated append-only log files (ruling S17): `<file>.1` is the newest rotated file and `<file>.<keep>` the
//! oldest. The size is checked before each write, so a file only exceeds `max_bytes` when a single write is larger
//! than `max_bytes` on its own (that write then lands in a fresh file). Same rule as the core's `rotatingSink`.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub struct RotatingFile {
    path: PathBuf,
    max_bytes: u64,
    keep: u32,
    file: Option<File>,
    size: u64,
}

impl RotatingFile {
    /// Opens `path` for appending (creating its parent directory), continuing from its current size. `keep` is at
    /// least 1.
    pub fn open(path: impl AsRef<Path>, max_bytes: u64, keep: u32) -> io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(dir) = path.parent() {
            super::create_private_log_dir(dir)?;
        }
        let file = append(&path)?;
        let size = file.metadata()?.len();
        Ok(Self {
            path,
            max_bytes,
            keep: keep.max(1),
            file: Some(file),
            size,
        })
    }

    /// New limits (`logs.maxBytes` / `logs.keep` changed live); they apply from the next write on. Rotated files
    /// beyond a smaller `keep` are left alone until the next rotation drops `<file>.<keep>`.
    pub fn set_limits(&mut self, max_bytes: u64, keep: u32) {
        self.max_bytes = max_bytes;
        self.keep = keep.max(1);
    }

    fn rotated(&self, n: u32) -> PathBuf {
        let mut s = self.path.clone().into_os_string();
        s.push(format!(".{n}"));
        PathBuf::from(s)
    }

    /// Shifts `<file>.i` to `<file>.i+1` (dropping `<file>.<keep>`), moves the live file to `<file>.1` and reopens
    /// an empty one. A failed rename (e.g. a Windows reader holding the file) is not an error: the writer keeps
    /// appending to the file it has and tries again on the next write.
    fn rotate(&mut self) -> io::Result<()> {
        self.file = None; // Windows cannot rename an open file
        let _ = fs::remove_file(self.rotated(self.keep));
        for i in (1..self.keep).rev() {
            let from = self.rotated(i);
            if from.exists() {
                let _ = fs::rename(&from, self.rotated(i + 1));
            }
        }
        let renamed = fs::rename(&self.path, self.rotated(1)).is_ok();
        let file = append(&self.path)?;
        self.size = if renamed { 0 } else { file.metadata()?.len() };
        self.file = Some(file);
        Ok(())
    }
}

pub(super) fn open_private_append(path: &Path) -> io::Result<File> {
    open_private(path, true)
}

/// Makes a log that already exists private; `NotFound` when it does not. Never creates one: a file that its owner has
/// just deleted must not come back empty.
#[cfg(unix)]
pub(super) fn secure_existing_file(path: &Path) -> io::Result<()> {
    open_private(path, false).map(drop)
}

fn open_private(path: &Path, create: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(create).append(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_APPEND_DATA, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, READ_CONTROL,
            SYNCHRONIZE, WRITE_DAC,
        };
        // SetSecurityInfo also reads the existing descriptor when protecting the DACL, so the handle
        // needs READ_CONTROL as well as WRITE_DAC. Neither grants access to the file contents.
        // An explicit access mask replaces what `append(true)` would grant, and FILE_WRITE_DATA (in GENERIC_WRITE)
        // would make every write start at offset 0 of a reopened file. Append-only access keeps appending.
        options
            .access_mode(
                FILE_APPEND_DATA | FILE_READ_ATTRIBUTES | READ_CONTROL | SYNCHRONIZE | WRITE_DAC,
            )
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    if file.metadata()?.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "log path is a symbolic link",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        plur1bus_rpc::win::restrict_to_user(file.as_raw_handle())?;
    }
    Ok(file)
}

#[cfg(windows)]
pub(super) fn secure_existing_file(path: &Path) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, READ_CONTROL, SYNCHRONIZE, WRITE_DAC,
    };

    // Protecting the DACL needs descriptor read access too, but no data read/write access.
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | READ_CONTROL | SYNCHRONIZE | WRITE_DAC)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    if file.metadata()?.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "log path is a symbolic link",
        ));
    }
    plur1bus_rpc::win::restrict_to_user(file.as_raw_handle())
}

fn append(path: &Path) -> io::Result<File> {
    open_private_append(path)
}

impl Write for RotatingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.file.is_none()
            || (self.size > 0 && self.size.saturating_add(buf.len() as u64) > self.max_bytes)
        {
            self.rotate()?;
        }
        let file = self.file.as_mut().expect("rotate reopened the file");
        file.write_all(buf)?;
        self.size += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.file.as_mut() {
            Some(f) => f.flush(),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_log_can_be_secured_while_open_and_reopened_without_losing_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("supervisor.log");
        let mut first = open_private_append(&path).unwrap();
        first.write_all(b"before\n").unwrap();
        // Startup tightens existing logs while an adopted child may still have a writer open.
        super::super::tighten_log_file(&path, &mut |_, _| {})
            .expect("secure an existing log with an open writer");
        let mut second = open_private_append(&path).unwrap();
        second.write_all(b"after\n").unwrap();
        first.write_all(b"still open\n").unwrap();
        drop((first, second));
        assert_eq!(fs::read(&path).unwrap(), b"before\nafter\nstill open\n");
    }

    #[test]
    fn rotates_at_max_bytes_keeping_n() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("supervisor.log");
        let mut f = RotatingFile::open(&path, 200, 2).unwrap();
        for i in 0..50 {
            f.write_all(format!("line {i:04} ................\n").as_bytes())
                .unwrap();
        }
        f.flush().unwrap();
        let rotated = |n: u32| dir.path().join(format!("supervisor.log.{n}"));
        assert!(path.exists() && rotated(1).exists() && rotated(2).exists());
        assert!(!rotated(3).exists(), "keep = 2 drops the third file");
        for p in [path.clone(), rotated(1), rotated(2)] {
            assert!(
                fs::metadata(&p).unwrap().len() <= 200,
                "{p:?} exceeds max_bytes"
            );
        }
        // Oldest to newest, the surviving lines are one gap-free run ending at the last line written.
        let text: String = [rotated(2), rotated(1), path]
            .iter()
            .map(|p| fs::read_to_string(p).unwrap())
            .collect();
        let nums: Vec<u32> = text.lines().map(|l| l[5..9].parse().unwrap()).collect();
        assert_eq!(*nums.last().unwrap(), 49);
        assert!(nums.windows(2).all(|w| w[1] == w[0] + 1), "{nums:?}");

        // Reopening continues from the current size instead of truncating.
        let before = fs::metadata(dir.path().join("supervisor.log"))
            .unwrap()
            .len();
        let mut again = RotatingFile::open(dir.path().join("supervisor.log"), 200, 2).unwrap();
        again.write_all(b"x\n").unwrap();
        let after = fs::metadata(dir.path().join("supervisor.log"))
            .unwrap()
            .len();
        assert!(after == before + 2 || after == 2);
    }

    #[test]
    fn set_limits_applies_from_the_next_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("supervisor.log");
        let mut f = RotatingFile::open(&path, 1_000_000, 5).unwrap();
        for _ in 0..20 {
            f.write_all(b"0123456789012345678\n").unwrap();
        }
        assert!(!dir.path().join("supervisor.log.1").exists());
        f.set_limits(100, 1);
        for _ in 0..20 {
            f.write_all(b"0123456789012345678\n").unwrap();
        }
        f.flush().unwrap();
        assert!(dir.path().join("supervisor.log.1").exists());
        assert!(!dir.path().join("supervisor.log.2").exists(), "keep = 1");
        assert!(fs::metadata(&path).unwrap().len() <= 100);
    }

    #[cfg(unix)]
    #[test]
    fn existing_and_rotated_logs_are_private() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("supervisor.log");
        fs::write(&path, b"existing\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();

        let mut log = RotatingFile::open(&path, 2, 2).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        log.write_all(b"one\n").unwrap();
        log.write_all(b"two\n").unwrap();
        log.flush().unwrap();
        drop(log);

        let rotated = |n: u32| dir.path().join(format!("supervisor.log.{n}"));
        for file in [&path, &rotated(1), &rotated(2)] {
            assert_eq!(
                fs::metadata(file).unwrap().permissions().mode() & 0o777,
                0o600,
                "{file:?}"
            );
        }

        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        drop(RotatingFile::open(&path, 2, 2).unwrap());
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_log_is_refused_without_changing_its_target() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("logs");
        fs::create_dir(&logs).unwrap();
        let target = dir.path().join("outside.log");
        fs::write(&target, b"leave this alone\n").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
        symlink(&target, logs.join("supervisor.log")).unwrap();

        let error = RotatingFile::open(logs.join("supervisor.log"), 1024, 1)
            .err()
            .expect("a symbolic-link log must be refused");
        assert!(error.raw_os_error().is_some(), "{error}");
        assert_eq!(fs::read(&target).unwrap(), b"leave this alone\n");
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o644
        );
    }
}
