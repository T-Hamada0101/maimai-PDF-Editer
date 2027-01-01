//! Capabilities are supplied at launch, never by JSON-RPC parameters.
//! Keep handles to every component across validation, worker I/O and output.
use super::problem;
use crate::output::{FileStamp, Output};
use anyhow::{Context, Result, bail, ensure};
use std::{
    ffi::OsString,
    fs::{self, File},
    io,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, GetDriveTypeW,
        GetFileInformationByHandle,
    },
    UI::WindowsAndMessaging::{IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_TOPMOST, MB_YESNO},
};

#[derive(Default)]
pub(super) struct Policy {
    root: Option<Root>,
    pub text: bool,
    pub images: bool,
    pub write: bool,
    pub gui: bool,
    pub print: bool,
    pub overwrite: bool,
}

struct Root {
    path: PathBuf,
    _anchors: Vec<File>,
}

pub(super) struct ScopedPath {
    pub path: PathBuf,
    _parents: Vec<File>,
    input: Option<File>,
}
impl ScopedPath {
    pub fn stamp(&self) -> Result<FileStamp> {
        FileStamp::snapshot(
            self.input
                .as_ref()
                .context("読み取り用ファイルがありません。")?,
        )
    }
    pub fn new_output(&self) -> Output {
        Output::new(self.path.clone())
    }
}

fn normal(s: &str) -> bool {
    if s.is_empty() || s.encode_utf16().count() > 255 || s.ends_with(['.', ' '])
        || s.chars().any(|c| c.is_control() || r#"\/:*?"<>|"#.contains(c)
            || matches!(c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{200e}'|'\u{200f}')) {
        return false;
    }
    let name = s
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        name.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$"
    ) && !["COM", "LPT"].iter().any(|p| {
        name.strip_prefix(p)
            .is_some_and(|tail| tail.chars().count() == 1 && "0123456789¹²³".contains(tail))
    })
}

fn parts<'a>(name: &'a str, extensions: &[&str]) -> Result<Vec<&'a str>> {
    let components: Vec<_> = name.split(['/', '\\']).collect();
    if components.len() > 64
        || name.len() > 4096
        || !components.iter().all(|s| normal(s))
        || !components
            .last()
            .and_then(|s| s.rsplit_once('.'))
            .is_some_and(|(stem, ext)| {
                !stem.is_empty()
                    && extensions
                        .iter()
                        .any(|allowed| ext.eq_ignore_ascii_case(allowed))
            })
    {
        return Err(problem(
            "invalid_path",
            "許可フォルダー内の相対パスと正しい拡張子を指定してください。",
        ));
    }
    Ok(components)
}

fn directory(path: &Path) -> Result<File> {
    let file = File::options()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .context("フォルダーを開けません。")?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "リンク・ジャンクションは使用できません。"
    );
    Ok(file)
}

impl Root {
    fn open(path: PathBuf) -> Result<Self> {
        let mut components = path.components();
        let Some(Component::Prefix(prefix)) = components.next() else {
            bail!("--root にはローカルフォルダーの絶対パスが必要です。")
        };
        let Prefix::Disk(letter) = prefix.kind() else {
            bail!("共有パスは使用できません。")
        };
        ensure!(
            components.next() == Some(Component::RootDir),
            "絶対パスを指定してください。"
        );
        let drive = [letter as u16, b':' as u16, b'\\' as u16, 0];
        // DRIVE_REMOVABLE, DRIVE_FIXED and DRIVE_RAMDISK. Never contact a network share.
        ensure!(
            matches!(unsafe { GetDriveTypeW(drive.as_ptr()) }, 2 | 3 | 6),
            "ローカルドライブのみ使用できます。"
        );
        let mut current = PathBuf::from(format!("{}:\\", char::from(letter)));
        let mut anchors = Vec::new();
        for part in components {
            let Component::Normal(part) = part else {
                bail!("--root の指定が不正です。")
            };
            ensure!(
                part.to_str().is_some_and(normal),
                "フォルダー名が不正です。"
            );
            current.push(part);
            anchors.push(directory(&current)?);
        }
        Ok(Self {
            path: current,
            _anchors: anchors,
        })
    }
    fn resolve(&self, name: &str, exts: &[&str]) -> Result<ScopedPath> {
        let mut parts = parts(name, exts)?;
        let file = parts.pop().unwrap();
        let mut path = self.path.clone();
        let mut parents = Vec::new();
        for part in parts {
            path.push(part);
            parents.push(directory(&path).map_err(|_| {
                problem(
                    "invalid_path",
                    "保存先または読み込み元のフォルダーを確認できません。",
                )
            })?);
        }
        path.push(file);
        Ok(ScopedPath {
            path,
            _parents: parents,
            input: None,
        })
    }
}

impl Policy {
    pub fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Self> {
        let mut policy = Self::default();
        while let Some(key) = args.next() {
            match key.to_str() {
                Some("--root") if policy.root.is_none() => {
                    let root = args.next().context("--root の値がありません。")?;
                    policy.root = Some(Root::open(root.into())?);
                }
                Some("--allow-text") => policy.text = true,
                Some("--allow-images") => policy.images = true,
                Some("--allow-write") => policy.write = true,
                Some("--allow-gui") => policy.gui = true,
                Some("--allow-print") => policy.print = true,
                Some("--allow-overwrite") => policy.overwrite = true,
                _ => bail!(
                    "--mcp [--root <local directory>] [--allow-text] [--allow-images] [--allow-write] [--allow-overwrite] [--allow-print] [--allow-gui]"
                ),
            }
        }
        ensure!(
            !policy.overwrite || policy.write,
            "--allow-overwrite には --allow-write が必要です。"
        );
        Ok(policy)
    }
    pub fn has_root(&self) -> bool {
        self.root.is_some()
    }
    fn root(&self) -> Result<&Root> {
        self.root.as_ref().ok_or_else(|| {
            problem(
                "permission_denied",
                "起動時に --root でローカルフォルダーを許可してください。",
            )
        })
    }
    pub fn input(&self, name: &str, exts: &[&str]) -> Result<ScopedPath> {
        let mut path = self.root()?.resolve(name, exts)?;
        let file = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path.path)
            .map_err(|_| problem("file_unavailable", "指定したファイルを開けません。"))?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // Reject hard links as well: a directory check alone cannot restrict them.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
            || info.nNumberOfLinks != 1
            || !file.metadata()?.is_file()
            || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        {
            return Err(problem(
                "invalid_path",
                "通常の単一ファイルだけを読み取れます。",
            ));
        }
        path.input = Some(file);
        Ok(path)
    }
    pub fn output(&self, name: &str, ext: &str) -> Result<ScopedPath> {
        if !self.write {
            return Err(problem(
                "permission_denied",
                "ファイルの作成には --allow-write が必要です。",
            ));
        }
        let scoped = self.root()?.resolve(name, &[ext])?;
        match fs::symlink_metadata(&scoped.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(scoped),
            Ok(_) => Err(problem(
                "already_exists",
                "同名のファイルがあります。新しい名前を指定してください。",
            )),
            Err(_) => Err(problem("invalid_path", "保存先を確認できません。")),
        }
    }
    fn check_original(
        &self,
        name: &str,
        stamp: Option<&FileStamp>,
    ) -> Result<(ScopedPath, Output)> {
        if !self.write || !self.overwrite {
            return Err(problem(
                "permission_denied",
                "原本の上書きには --allow-write、--allow-overwrite と利用者の確認が必要です。",
            ));
        }
        let scoped = self.input(name, &["pdf"])?;
        let target = Output::overwrite_candidate(scoped.path.clone())?;
        if !stamp.is_some_and(|s| target.matches(s)) {
            return Err(problem(
                "conflict",
                "開いた後に元のファイルが変更されました。別名で保存してください。",
            ));
        }
        Ok((scoped, target))
    }
    pub fn original(&self, name: &str, stamp: Option<&FileStamp>) -> Result<(ScopedPath, Output)> {
        let (mut scoped, target) = self.check_original(name, stamp)?;
        confirm(&format!(
            "次のPDFを上書きしますか？\n\n{}\n\n現在のファイルの内容が置き換わります。",
            scoped.path.display()
        ))?;
        // Output compares the same identity again immediately before replacement.
        scoped.input = None;
        Ok((scoped, target))
    }
}

pub(super) fn confirm(text: &str) -> Result<()> {
    let choice = crate::dialogs::message(
        std::ptr::null_mut(),
        "PDF Editor — AI からの操作の確認",
        text,
        MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_TOPMOST,
    );
    if choice != IDYES {
        return Err(problem("declined", "利用者の承認が得られませんでした。"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_windows_escape_aliases_and_devices() {
        for p in [
            "",
            "../a.pdf",
            r"x\..\a.pdf",
            "a/./b.pdf",
            "x//b.pdf",
            "a. /b.pdf",
            r"C:a.pdf",
            r"C:\a.pdf",
            r"\\srv\folder\a.pdf",
            r"\\?\C:\a.pdf",
            "a:b.pdf",
            "NUL.pdf",
            "Lpt¹.pdf",
            "COM1 .foo.pdf",
            "a.pdf:abc.pdf",
            "a.pdf.",
            "a.pdf ",
            "a.pdf.exe",
            "a\u{202e}fdp.pdf",
            "f\0ile.pdf",
            "a\nx.pdf",
            "x/CONOUT$.pdf",
        ] {
            assert!(parts(p, &["pdf"]).is_err(), "{p}");
        }
        assert_eq!(
            parts("資料/見本.PDF", &["pdf"]).unwrap(),
            vec!["資料", "見本.PDF"]
        );
    }
    #[test]
    fn no_implicit_permissions() {
        let p = Policy::parse(std::iter::empty()).unwrap();
        assert!(
            !p.has_root() && !p.images && !p.text && !p.print && !p.gui && !p.write && !p.overwrite
        );
        assert!(p.input("demo.pdf", &["pdf"]).is_err());
        assert!(Policy::parse(["--allow-overwrite".into()].into_iter()).is_err());
        assert!(Policy::parse(["--root".into(), ".".into()].into_iter()).is_err());
    }

    #[test]
    fn detect_external_changes_before_asking_for_overwrite() -> Result<()> {
        let root = std::env::temp_dir().join(super::super::document_id()?);
        fs::create_dir(&root)?;
        let name = "source.pdf";
        let path = root.join(name);
        fs::write(&path, b"first")?;
        let policy = Policy::parse(
            [
                "--root".into(),
                root.clone().into_os_string(),
                "--allow-write".into(),
                "--allow-overwrite".into(),
            ]
            .into_iter(),
        )?;
        let stamp = policy.input(name, &["pdf"])?.stamp()?;
        assert!(policy.check_original(name, None).is_err());
        assert!(policy.check_original(name, Some(&stamp)).is_ok());
        fs::write(&path, b"external update")?;
        let Err(error) = policy.check_original(name, Some(&stamp)) else {
            panic!("outdated stamp accepted")
        };
        assert_eq!(
            error.downcast_ref::<super::super::Fault>().unwrap().code,
            "conflict"
        );
        assert_eq!(fs::read(&path)?, b"external update");
        drop(policy);
        fs::remove_file(path)?;
        fs::remove_dir(root)?;
        Ok(())
    }
}
