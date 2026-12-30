//! A destination chosen in the native dialog. Overwrite consent belongs to
//! one particular file, never to a name supplied by the web view.
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    io,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    ptr::null,
    time::SystemTime,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_READONLY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    GetFileInformationByHandle, ReplaceFileW,
};

/// Try the unnumbered name first, then the first free positive integer.
/// A directory or a dangling link also occupies its name.
pub fn available_name(dir: &Path, stem: &str, ext: &str) -> io::Result<String> {
    for n in 0..=u32::MAX {
        let name = if n == 0 {
            format!("{stem}.{ext}")
        } else {
            format!("{stem} ({n}).{ext}")
        };
        match fs::symlink_metadata(dir.join(&name)) {
            Ok(_) => continue,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(name),
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::other("空いているファイル名がありません。"))
}

#[derive(PartialEq, Eq)]
struct FileStamp {
    volume: u32,
    index: u64,
    created: u64,
    modified: u64,
    size: u64,
}
impl FileStamp {
    fn read(path: &Path) -> Result<Self> {
        let file = File::options()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .context("上書き先を確認できません。")?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the file owns the handle for this call.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error()).context("上書き先を確認できません。");
        }
        ensure!(
            info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) == 0,
            "リンクやフォルダーを上書きできません。別の名前を指定してください。"
        );
        ensure!(
            info.dwFileAttributes & FILE_ATTRIBUTE_READONLY == 0,
            "読み取り専用のファイルです。別の名前を指定してください。"
        );
        let pair = |hi: u32, lo: u32| (u64::from(hi) << 32) | u64::from(lo);
        Ok(Self {
            volume: info.dwVolumeSerialNumber,
            index: pair(info.nFileIndexHigh, info.nFileIndexLow),
            created: pair(
                info.ftCreationTime.dwHighDateTime,
                info.ftCreationTime.dwLowDateTime,
            ),
            modified: pair(
                info.ftLastWriteTime.dwHighDateTime,
                info.ftLastWriteTime.dwLowDateTime,
            ),
            size: pair(info.nFileSizeHigh, info.nFileSizeLow),
        })
    }
}

pub struct Output {
    path: PathBuf,
    original: Option<FileStamp>,
}

impl Output {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            original: None,
        }
    }

    /// Capture the file identity *before* asking the user. Release this
    /// destination to the service only when the answer is affirmative.
    pub fn overwrite_candidate(path: PathBuf) -> Result<Self> {
        let original = Some(FileStamp::read(&path)?);
        Ok(Self { path, original })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn write(&self, fill: impl FnOnce(&mut File) -> io::Result<()>) -> Result<()> {
        ensure!(self.path.is_absolute(), "保存先が不正です。");
        // Existing files stay intact until all data has been generated and
        // flushed. New files always use exclusive creation, even after OCR.
        let staging = if self.original.is_some() {
            let unique = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)?
                .as_nanos();
            Some(
                self.path
                    .with_file_name(format!(".pdf-edit-{}-{unique}.tmp", std::process::id())),
            )
        } else {
            None
        };
        let path = staging.as_ref().unwrap_or(&self.path);
        let mut file = File::create_new(path).map_err(|err| {
            let message = if err.kind() == io::ErrorKind::AlreadyExists {
                "同名のファイルが作成されました。保存先をもう一度選んでください。"
            } else {
                "ファイルを作成できません。保存先とアクセス権を確認してください。"
            };
            anyhow::Error::new(err).context(message)
        })?;
        let result = fill(&mut file).and_then(|_| file.sync_all());
        drop(file);
        if let Err(err) = result {
            let _ = fs::remove_file(path);
            return Err(err).context("書き込みに失敗しました。");
        }
        if let Some(original) = &self.original
            && let Err(err) = self.replace(path, original)
        {
            let _ = fs::remove_file(path);
            return Err(err);
        }
        Ok(())
    }

    fn replace(&self, staging: &Path, original: &FileStamp) -> Result<()> {
        let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
        let destination = wide(&self.path);
        let replacement = wide(staging);
        ensure!(
            FileStamp::read(&self.path).as_ref().ok() == Some(original),
            "確認後に保存先が変更されました。上書きせずに中止しました。保存先をもう一度選んでください。"
        );
        // Windows keeps the destination's security attributes. No delete-
        // then-rename fallback if the target is busy or permission is denied.
        if unsafe {
            ReplaceFileW(
                destination.as_ptr(),
                replacement.as_ptr(),
                null(),
                0,
                null(),
                null(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error()).context(
                "上書きできません。他のアプリで開いている場合は閉じてからお試しください。",
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn folder(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pdf-output-{}-{label}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn first_available_suffix_per_folder_and_extension() {
        let dir = folder("names");
        let stem = "取説 v2.1_本文";
        let suggest = |ext| available_name(&dir, stem, ext).unwrap();
        assert_eq!(suggest("txt"), "取説 v2.1_本文.txt");
        fs::write(dir.join("取説 v2.1_本文.TXT"), b"original").unwrap();
        fs::write(dir.join("取説 v2.1_本文 (2).txt"), b"second").unwrap();
        assert_eq!(suggest("txt"), "取説 v2.1_本文 (1).txt");
        assert_eq!(suggest("zip"), "取説 v2.1_本文.zip");
        let subdir = dir.join(suggest("txt"));
        fs::create_dir(&subdir).unwrap();
        assert_eq!(suggest("txt"), "取説 v2.1_本文 (3).txt");
        assert_eq!(
            available_name(&subdir, stem, "txt").unwrap(),
            "取説 v2.1_本文.txt"
        );
        fs::remove_dir(subdir).unwrap();
        fs::remove_file(dir.join("取説 v2.1_本文.TXT")).unwrap();
        fs::remove_file(dir.join("取説 v2.1_本文 (2).txt")).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn failed_write_preserves_original_then_confirmed_replace_succeeds() {
        let dir = folder("overwrite");
        let path = dir.join("画像を含む取説.zip");
        fs::write(&path, b"original").unwrap();
        let target = Output::overwrite_candidate(path.clone()).unwrap();
        assert!(
            target
                .write(|f| {
                    f.write_all(b"partial")?;
                    Err(io::Error::other("disk full"))
                })
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), b"original");
        target.write(|f| f.write_all(b"new")).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap(); // no staging files left
    }

    #[test]
    fn new_edited_replaced_or_removed_targets_are_not_overwritten() {
        let dir = folder("race");
        let path = dir.join("本文.txt");
        let target = Output::new(path.clone());
        fs::write(&path, b"other").unwrap();
        assert!(target.write(|f| f.write_all(b"new")).is_err());
        let target = Output::overwrite_candidate(path.clone()).unwrap();
        fs::write(&path, b"newer document").unwrap();
        assert!(target.write(|f| f.write_all(b"new")).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"newer document");
        let target = Output::overwrite_candidate(path.clone()).unwrap();
        let previous = dir.join("old.txt");
        fs::rename(&path, &previous).unwrap();
        fs::write(&path, b"same size file").unwrap();
        assert!(target.write(|f| f.write_all(b"new")).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"same size file");
        let target = Output::overwrite_candidate(path.clone()).unwrap();
        fs::remove_file(&path).unwrap();
        assert!(target.write(|f| f.write_all(b"new")).is_err());
        assert!(!path.exists());
        fs::remove_file(previous).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn locked_file_is_not_truncated_and_staging_is_cleaned_up() {
        let dir = folder("locked");
        let path = dir.join("保存先.pdf");
        fs::write(&path, b"original").unwrap();
        let target = Output::overwrite_candidate(path.clone()).unwrap();
        let lock = File::options()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        assert!(target.write(|f| f.write_all(b"replacement")).is_err());
        drop(lock);
        assert_eq!(fs::read(&path).unwrap(), b"original");
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
