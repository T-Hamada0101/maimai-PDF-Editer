//! File locations are provided by the launch arguments, native drag/drop or
//! the shell. The web UI cannot supply an arbitrary filesystem path.
use crate::output::{Output, available_name};
use anyhow::{Result, bail, ensure};
use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
};
use webview2_com::CoTaskMemPWSTR;
use windows::Win32::{
    Foundation::HWND as Owner,
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    UI::Shell::{
        Common::COMDLG_FILTERSPEC, FDE_OVERWRITE_RESPONSE, FDE_SHAREVIOLATION_RESPONSE,
        FDEOR_ACCEPT, FDEOR_REFUSE, FDESVR_DEFAULT, FOS_DONTADDTORECENT, FOS_FILEMUSTEXIST,
        FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST,
        FileOpenDialog, FileSaveDialog, IFileDialog, IFileDialogEvents, IFileDialogEvents_Impl,
        IShellItem, SIGDN_FILESYSPATH,
    },
};
use windows::core::{ComObject, HSTRING, Ref, Result as ComResult, implement};
use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn message(
    parent: HWND,
    title: &str,
    text: &str,
    style: MESSAGEBOX_STYLE,
) -> MESSAGEBOX_RESULT {
    unsafe { MessageBoxW(parent, wide(text).as_ptr(), wide(title).as_ptr(), style) }
}

pub enum Selection {
    Open(PathBuf),
    Save(Output),
}

fn shell_path(item: &IShellItem) -> ComResult<PathBuf> {
    unsafe {
        let path = CoTaskMemPWSTR::from(item.GetDisplayName(SIGDN_FILESYSPATH)?);
        Ok(OsString::from_wide(path.as_ref().as_pcwstr().as_wide()).into())
    }
}

// Use the folder actually displayed by Explorer, including its remembered
// initial location. Never replace a name the user typed when navigating.
#[implement(IFileDialogEvents)]
struct SaveEvents {
    parent: HWND,
    stem: String,
    extension: String,
    initial: Cell<bool>,
    proposed: RefCell<String>,
    confirmed: Cell<Option<Output>>,
}

impl IFileDialogEvents_Impl for SaveEvents_Impl {
    fn OnFolderChange(&self, dialog: Ref<IFileDialog>) -> ComResult<()> {
        self.confirmed.set(None);
        let dialog = dialog.ok()?;
        // On the first notification Explorer has not populated the edit box yet.
        let initial = self.initial.replace(false);
        let Ok(folder) = (unsafe { dialog.GetFolder() }).and_then(|f| shell_path(&f)) else {
            return Ok(()); // Quick Access and other virtual folders
        };
        let previous = self.proposed.borrow().clone();
        if !initial {
            let current = unsafe { CoTaskMemPWSTR::from(dialog.GetFileName()?).to_string() };
            if current != previous
                && previous.strip_suffix(&format!(".{}", self.extension)) != Some(&current)
            {
                return Ok(());
            }
        }
        if let Ok(next) = available_name(&folder, &self.stem, &self.extension)
            && next != previous
        {
            unsafe { dialog.SetFileName(&HSTRING::from(&next))? };
            self.proposed.replace(next);
        }
        Ok(())
    }

    fn OnOverwrite(
        &self,
        _: Ref<IFileDialog>,
        item: Ref<IShellItem>,
    ) -> ComResult<FDE_OVERWRITE_RESPONSE> {
        self.confirmed.set(None);
        let path = shell_path(item.ok()?)?;
        let owner = unsafe { GetLastActivePopup(self.parent) };
        let label = path.file_name().unwrap_or_default().to_string_lossy();
        let prompt = format!("「{label}」は既に存在します。\n上書きしますか？");
        let target = match Output::overwrite_candidate(path) {
            Ok(target) => target,
            Err(err) => {
                message(
                    owner,
                    "保存先の確認",
                    &format!("{err:#}"),
                    MB_OK | MB_ICONWARNING,
                );
                return Ok(FDEOR_REFUSE);
            }
        };
        if message(
            owner,
            "上書きの確認",
            &prompt,
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) == IDYES
        {
            self.confirmed.set(Some(target));
            Ok(FDEOR_ACCEPT)
        } else {
            // Refusal keeps the save dialog open with its current folder.
            Ok(FDEOR_REFUSE)
        }
    }

    fn OnFileOk(&self, _: Ref<IFileDialog>) -> ComResult<()> {
        Ok(())
    }
    fn OnFolderChanging(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> ComResult<()> {
        Ok(())
    }
    fn OnSelectionChange(&self, _: Ref<IFileDialog>) -> ComResult<()> {
        Ok(())
    }
    fn OnTypeChange(&self, _: Ref<IFileDialog>) -> ComResult<()> {
        Ok(())
    }
    fn OnShareViolation(
        &self,
        _: Ref<IFileDialog>,
        _: Ref<IShellItem>,
    ) -> ComResult<FDE_SHAREVIOLATION_RESPONSE> {
        Ok(FDESVR_DEFAULT)
    }
}

pub fn pick(parent: HWND, kind: &str, suggestion: &str) -> Result<Option<Selection>> {
    let (title, name, filter, save) = match kind {
        "open" => ("PDF を開く", "PDF 文書", "*.pdf".to_owned(), false),
        "insert" => (
            "ページを挿入",
            "PDF または画像",
            "*.pdf;*.png;*.jpg;*.jpeg".to_owned(),
            false,
        ),
        "image" => (
            "画像を選択",
            "PNG または JPEG",
            "*.png;*.jpg;*.jpeg".to_owned(),
            false,
        ),
        "pdf" | "txt" | "md" | "docx" | "xlsx" | "pptx" | "html" | "jpg" | "png" | "zip" => (
            "名前を付けて保存",
            "保存するファイル",
            format!("*.{kind}"),
            true,
        ),
        _ => bail!("保存形式が不正です。"),
    };
    // Shell COM dialogs run on the STA, outside WebView2 callbacks.
    unsafe {
        let picker: IFileDialog = CoCreateInstance(
            if save {
                &FileSaveDialog
            } else {
                &FileOpenDialog
            },
            None,
            CLSCTX_INPROC_SERVER,
        )?;
        #[cfg(feature = "ui-test")]
        let test_dir = if (save || kind == "open")
            && std::env::var("PDF_EDITOR_TEST_CASE").as_deref() == Ok("save-dialog")
        {
            // Use a separate shell history and only the disposable fixtures.
            let dir = crate::config::profile().join("files");
            let folder: IShellItem = windows::Win32::UI::Shell::SHCreateItemFromParsingName(
                &HSTRING::from(dir.as_os_str()),
                None,
            )?;
            picker.SetClientGuid(&windows::core::GUID::from_u128(
                0xc004e29a_4df5_4b14_a624_19035569e921,
            ))?;
            picker.SetFolder(&folder)?;
            Some(dir)
        } else {
            None
        };
        let mut opts =
            FOS_FORCEFILESYSTEM | FOS_DONTADDTORECENT | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR;
        if save {
            opts |= FOS_OVERWRITEPROMPT;
        } else {
            opts |= FOS_FILEMUSTEXIST | windows::Win32::UI::Shell::FOS_NODEREFERENCELINKS;
        }
        picker.SetOptions(opts)?;
        picker.SetTitle(&HSTRING::from(title))?;
        let label = HSTRING::from(format!("{name} ({filter})"));
        let spec = HSTRING::from(filter);
        picker.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: windows::core::PCWSTR(label.as_ptr()),
            pszSpec: windows::core::PCWSTR(spec.as_ptr()),
        }])?;
        let events = if save {
            picker.SetDefaultExtension(&HSTRING::from(kind))?;
            let stem: String = suggestion
                .chars()
                .filter(|c| !r#"\/:*?"<>|"#.contains(*c) && !c.is_control())
                .take(92)
                .collect();
            let name = format!("{stem}.{kind}");
            picker.SetFileName(&HSTRING::from(&name))?;
            let handler = ComObject::new(SaveEvents {
                parent,
                stem,
                extension: kind.into(),
                initial: Cell::new(true),
                proposed: RefCell::new(name),
                confirmed: Cell::new(None),
            });
            let cookie = picker.Advise(&handler.to_interface::<IFileDialogEvents>())?;
            Some((handler, cookie))
        } else {
            None
        };
        let shown = picker.Show(Some(Owner(parent)));
        if let Some((_, cookie)) = &events {
            picker.Unadvise(*cookie)?;
        }
        if let Err(e) = shown {
            if e.code().0 as u32 == 0x800704c7 {
                return Ok(None);
            }
            return Err(e.into());
        }
        let path = shell_path(&picker.GetResult()?)?;
        if let Some((handler, _)) = events {
            ensure!(
                path.extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case(kind)),
                "拡張子 .{kind} を指定してください。"
            );
            #[cfg(feature = "ui-test")]
            if let Some(dir) = test_dir {
                ensure!(
                    path.parent().is_some_and(|p| p.starts_with(dir)),
                    "Invalid test path"
                );
            }
            let target = handler
                .confirmed
                .take()
                .filter(|file| file.path() == path)
                .unwrap_or_else(|| Output::new(path));
            return Ok(Some(Selection::Save(target)));
        }
        Ok(Some(Selection::Open(path)))
    }
}

pub fn copy_text(parent: HWND, text: &str) -> Result<()> {
    ensure!(
        !text.contains('\0') && text.len() <= 8 * 1024 * 1024,
        "コピーする文字を確認してください。"
    );
    let data = wide(text);
    // CF_UNICODETEXT
    let bytes = unsafe { std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), data.len() * 2) };
    clipboard(parent, 13, &[], bytes)
}

pub fn copy_image(parent: HWND, width: u32, height: u32, pixels: &[u8]) -> Result<()> {
    ensure!(
        (1..=5200).contains(&width)
            && (1..=5200).contains(&height)
            && pixels.len() == (width * height * 4) as usize,
        "画像サイズが不正です。"
    );
    // CF_DIB / BITMAPINFOHEADER. Construct our own 32-bit uncompressed header
    // from checked sizes; never accept native structures from the worker.
    let mut head = [0u8; 40];
    head[..4].copy_from_slice(&40u32.to_le_bytes());
    head[4..8].copy_from_slice(&width.to_le_bytes());
    head[8..12].copy_from_slice(&(-(height as i32)).to_le_bytes());
    head[12..14].copy_from_slice(&1u16.to_le_bytes());
    head[14..16].copy_from_slice(&32u16.to_le_bytes());
    head[20..24].copy_from_slice(&(pixels.len() as u32).to_le_bytes());
    clipboard(parent, 8, &head, pixels)
}
fn clipboard(parent: HWND, format: u32, head: &[u8], bytes: &[u8]) -> Result<()> {
    use windows_sys::Win32::{
        Foundation::GlobalFree,
        System::{DataExchange::*, Memory::*},
    };
    unsafe {
        ensure!(
            OpenClipboard(parent) != 0,
            "クリップボードを利用できません。"
        );
        let handle = GlobalAlloc(GMEM_MOVEABLE, head.len() + bytes.len());
        if !handle.is_null() {
            let dest = GlobalLock(handle).cast::<u8>();
            if !dest.is_null() {
                std::ptr::copy_nonoverlapping(head.as_ptr(), dest, head.len());
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), dest.add(head.len()), bytes.len());
                GlobalUnlock(handle);
                if EmptyClipboard() != 0 && !SetClipboardData(format, handle).is_null() {
                    CloseClipboard();
                    return Ok(());
                }
            }
            GlobalFree(handle);
        }
        CloseClipboard();
    }
    bail!("コピーできませんでした。")
}
