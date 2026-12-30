//! Windows GDI printer job. No machine-wide printer defaults are changed.
use crate::{
    layout::{Mode, Plan},
    output::Output,
    pdf::Raster,
    sandbox::Worker,
};
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::{
    fs,
    io::{self, Read, Seek},
    mem::size_of,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime},
};
use windows_sys::Win32::{
    Graphics::{Gdi::*, Printing::*},
    Storage::Xps::*,
};

pub const PDF_QUEUE: &str = "Microsoft Print to PDF";
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn os_error() -> io::Error {
    io::Error::last_os_error()
}

#[derive(Serialize, Debug)]
pub struct Printers {
    pub names: Vec<String>,
    pub default: String,
}

pub fn printers(physical_only: bool) -> Result<Printers> {
    let mut names = Vec::new();
    let mut needed = 0;
    let mut count = 0;
    let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    // SAFETY: Level 4 returns pointers into our aligned allocation, valid until it is dropped.
    unsafe {
        EnumPrintersW(flags, null(), 4, null_mut(), 0, &mut needed, &mut count);
        if needed > 0 {
            ensure!(needed < 64 * 1024 * 1024, "プリンター一覧が大きすぎます。");
            let mut buffer = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
            let ptr = buffer.as_mut_ptr().cast::<u8>();
            if EnumPrintersW(flags, null(), 4, ptr, needed, &mut needed, &mut count) == 0 {
                return Err(os_error()).context("プリンター一覧を取得できません。");
            }
            for p in std::slice::from_raw_parts(ptr.cast::<PRINTER_INFO_4W>(), count as usize) {
                if !p.pPrinterName.is_null() {
                    names.push(windows::core::PCWSTR(p.pPrinterName).to_string()?);
                }
            }
        }
        let mut len = 0;
        GetDefaultPrinterW(null_mut(), &mut len);
        let mut default = String::new();
        if len > 1 && len < 65536 {
            let mut buf = vec![0; len as usize];
            if GetDefaultPrinterW(buf.as_mut_ptr(), &mut len) != 0 {
                default = String::from_utf16_lossy(&buf[..len.saturating_sub(1) as usize]);
            }
        }
        // A network default may already be available to the spooler while
        // level-4 enumeration has not yet returned that connection.
        if !default.is_empty() && !names.iter().any(|n| n.eq_ignore_ascii_case(&default)) {
            names.push(default.clone());
        }
        names.sort();
        names.dedup();
        if physical_only {
            names.retain(|name| Printer::open(name).is_ok_and(|printer| printer.physical(name)));
            if !names.contains(&default) {
                default.clear();
            }
        }
        Ok(Printers { names, default })
    }
}

struct Printer(PRINTER_HANDLE);
impl Printer {
    fn open(name: &str) -> Result<Self> {
        ensure!(
            !name.is_empty() && !name.contains('\0'),
            "プリンターを選択してください。"
        );
        let mut handle = PRINTER_HANDLE::default();
        if unsafe { OpenPrinterW(wide(name).as_ptr(), &mut handle, null()) } == 0 {
            return Err(os_error()).context("プリンターを開けません。");
        }
        Ok(Self(handle))
    }
    fn physical(&self, name: &str) -> bool {
        // Do not rely on the friendly queue name: it can be renamed. Require
        // driver and port metadata, and check again on the actual job handle.
        let mut needed = 0;
        unsafe {
            GetPrinterW(self.0, 2, null_mut(), 0, &mut needed);
            if !(size_of::<PRINTER_INFO_2W>()..=16 * 1024 * 1024).contains(&(needed as usize)) {
                return false;
            }
            let mut buffer = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
            let ptr = buffer.as_mut_ptr().cast::<u8>();
            if GetPrinterW(self.0, 2, ptr, needed, &mut needed) == 0 {
                return false;
            }
            let data = &*ptr.cast::<PRINTER_INFO_2W>();
            if data.pPortName.is_null() || data.pDriverName.is_null() {
                return false;
            }
            let driver = windows::core::PCWSTR(data.pDriverName)
                .to_string()
                .unwrap_or_default();
            let ports = windows::core::PCWSTR(data.pPortName)
                .to_string()
                .unwrap_or_default();
            physical_queue(name, &driver, &ports, data.Attributes)
        }
    }
}

fn physical_queue(name: &str, driver: &str, ports: &str, attributes: u32) -> bool {
    if driver.is_empty()
        || attributes & (PRINTER_ATTRIBUTE_FAX | PRINTER_ATTRIBUTE_KEEPPRINTEDJOBS) != 0
    {
        return false;
    }
    let description = format!("{name} {driver} {ports}").to_ascii_lowercase();
    if [
        "pdf",
        "xps",
        "onenote",
        "fax",
        "portprompt:",
        "file:",
        "nul:",
        "virtual",
        "document writer",
        "image writer",
        "docuworks",
        "print to file",
        "ファイル出力",
    ]
    .iter()
    .any(|s| description.contains(s))
    {
        return false;
    }
    ports.split(',').all(|port| {
        let port = port.trim().to_ascii_lowercase();
        if port.is_empty() || port.contains('\\') || port.contains('/') {
            return false;
        }
        let numbered = |prefix: &str| {
            port.strip_prefix(prefix)
                .is_some_and(|s| s.trim_end_matches(':').parse::<u32>().is_ok())
        };
        numbered("usb")
            || numbered("lpt")
            || numbered("com")
            || port.starts_with("wsd-")
            || port.starts_with("ip_")
            || port.starts_with("dot4_")
            || port.starts_with("cn bjnp_")
            || port.starts_with("cnbjnp_")
            || port
                .split('_')
                .next()
                .is_some_and(|s| s.parse::<std::net::IpAddr>().is_ok())
    })
}
impl Drop for Printer {
    fn drop(&mut self) {
        unsafe {
            ClosePrinter(self.0);
        }
    }
}

struct Device {
    dc: HDC,
    running: bool,
    px: f64,
    py: f64,
    ox: i32,
    oy: i32,
    print_w: i32,
    print_h: i32,
}
impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            if self.running {
                AbortDoc(self.dc);
            }
            DeleteDC(self.dc);
        }
    }
}

fn duplex(mode: Mode, virtual_pdf: bool) -> i16 {
    if virtual_pdf || mode == Mode::Single {
        DMDUP_SIMPLEX
    } else if mode == Mode::Long {
        DMDUP_VERTICAL
    } else {
        DMDUP_HORIZONTAL
    }
}

impl Device {
    fn open(name: &str, plan: &Plan, physical_only: bool) -> Result<Self> {
        ensure!(
            !name.is_empty() && !name.contains('\0'),
            "プリンターを選択してください。"
        );
        let name_w = wide(name);
        let queue = name_w.as_ptr();
        let duplex = duplex(plan.opts.mode, name == PDF_QUEUE);
        let orientation = if plan.paper.w > plan.paper.h {
            DMORIENT_LANDSCAPE
        } else {
            DMORIENT_PORTRAIT
        } as i16;
        // SAFETY: Query the driver's full DEVMODE size, including private bytes. The handles
        // and backing memory stay alive until CreateDCW copies the settings for this job.
        unsafe {
            let handle = Printer::open(name)?;
            ensure!(
                !physical_only || handle.physical(name),
                "印刷専用モードでは実機プリンターを選択してください。"
            );
            let n = DocumentPropertiesW(null_mut(), handle.0, queue, null_mut(), null(), 0);
            ensure!(
                (size_of::<DEVMODEW>() as i32..=16 * 1024 * 1024).contains(&n),
                "プリンタードライバーの情報を取得できません。"
            );
            let mut memory = vec![0u64; (n as usize).div_ceil(8)];
            let ptr = memory.as_mut_ptr().cast::<DEVMODEW>();
            ensure!(
                DocumentPropertiesW(null_mut(), handle.0, queue, ptr, null(), DM_OUT_BUFFER) == 1,
                "プリンターの既定値を取得できません。"
            );
            if duplex != DMDUP_SIMPLEX {
                ensure!(
                    DeviceCapabilitiesW(queue, null(), DC_DUPLEX, null_mut(), ptr) == 1,
                    "このプリンターでは両面印刷を確認できません。片面または印刷用PDFの保存を選んでください。"
                );
            }
            let d = &mut *ptr;
            // Use the job's own DEVMODE. The raster is also grayscaled so
            // virtual printers and drivers without a color option agree.
            if d.dmFields & DM_COLOR != 0 {
                d.dmColor = if plan.opts.color {
                    DMCOLOR_COLOR
                } else {
                    DMCOLOR_MONOCHROME
                };
            }
            d.dmFields &= !(DM_FORMNAME | DM_PAPERLENGTH | DM_PAPERWIDTH);
            d.dmFields |= DM_ORIENTATION | DM_PAPERSIZE | DM_COPIES | DM_SCALE;
            if duplex != DMDUP_SIMPLEX {
                d.dmFields |= DM_DUPLEX;
            }
            d.Anonymous1.Anonymous1.dmOrientation = orientation;
            d.Anonymous1.Anonymous1.dmPaperSize = DMPAPER_A4 as i16;
            d.Anonymous1.Anonymous1.dmCopies = 1;
            d.Anonymous1.Anonymous1.dmScale = 100;
            d.dmDuplex = duplex;
            if d.dmFields & DM_NUP != 0 {
                d.Anonymous2.dmNup = DMNUP_ONEUP;
            }
            ensure!(
                DocumentPropertiesW(
                    null_mut(),
                    handle.0,
                    queue,
                    ptr,
                    ptr,
                    DM_IN_BUFFER | DM_OUT_BUFFER
                ) == 1,
                "プリンターが印刷設定を受け付けませんでした。"
            );
            let applied = &*ptr;
            ensure!(
                !plan.opts.color
                    || applied.dmFields & DM_COLOR == 0
                    || applied.dmColor == DMCOLOR_COLOR,
                "プリンターにカラー設定を反映できません。白黒またはカラー対応のプリンターを選択してください。"
            );
            ensure!(
                applied.dmFields & DM_DUPLEX == 0 && duplex == DMDUP_SIMPLEX
                    || (applied.dmFields & DM_DUPLEX != 0 && applied.dmDuplex == duplex),
                "プリンターが指定のとじ方向を反映できません。"
            );
            ensure!(
                applied.dmFields & DM_COPIES == 0 || applied.Anonymous1.Anonymous1.dmCopies == 1,
                "プリンターの部数を1に設定してください。"
            );
            let driver = wide("WINSPOOL");
            let dc = CreateDCW(driver.as_ptr(), queue, null(), ptr);
            if dc.is_null() {
                return Err(os_error()).context("印刷を準備できません。");
            }
            let cap = |idx: u32| GetDeviceCaps(dc, idx as i32);
            let (width, height) = (cap(PHYSICALWIDTH), cap(PHYSICALHEIGHT));
            let device = Self {
                dc,
                running: false,
                px: width as f64 / plan.paper.w,
                py: height as f64 / plan.paper.h,
                ox: cap(PHYSICALOFFSETX),
                oy: cap(PHYSICALOFFSETY),
                print_w: cap(HORZRES),
                print_h: cap(VERTRES),
            };
            let mm_w = width as f64 * 25.4 / cap(LOGPIXELSX) as f64;
            let mm_h = height as f64 * 25.4 / cap(LOGPIXELSY) as f64;
            ensure!(
                width > 0
                    && height > 0
                    && (mm_w - plan.paper.w).abs() < 2.
                    && (mm_h - plan.paper.h).abs() < 2.,
                "A4用紙と指定の向きが反映されません（実際の寸法 {mm_w:.0}×{mm_h:.0} mm）。プリンターの用紙設定を確認してください。"
            );
            Ok(device)
        }
    }

    fn rect(&self, plan: &Plan, index: usize, slot: usize) -> Result<[i32; 4]> {
        let p = plan.placements[index - 1];
        let shift = slot as f64 * plan.paper.w / 2.;
        let x = ((p.x + shift) * self.px).round() as i32 - self.ox;
        let y = (p.y * self.py).round() as i32 - self.oy;
        let w = (p.w * self.px).round() as i32;
        let h = (p.h * self.py).round() as i32;
        ensure!(
            x >= -1 && y >= -1 && x + w <= self.print_w + 1 && y + h <= self.print_h + 1,
            "余白がプリンターの印刷可能範囲より小さいため、見切れるおそれがあります。「詳細設定」で余白を広げてください。"
        );
        Ok([x, y, w, h])
    }

    fn draw(&self, rect: [i32; 4], image: &Raster) -> Result<()> {
        let [x, y, w, h] = rect;
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: image.width,
                biHeight: -image.height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        ensure!(
            image.pixels.len() == image.width as usize * image.height as usize * 4,
            "印刷用データのサイズが一致しません。"
        );
        // SAFETY: Raster contains one tightly packed BGRA scanline per row, top to bottom.
        unsafe {
            SetStretchBltMode(self.dc, HALFTONE);
            SetBrushOrgEx(self.dc, 0, 0, null_mut());
            let lines = StretchDIBits(
                self.dc,
                x,
                y,
                w,
                h,
                0,
                0,
                image.width,
                image.height,
                image.pixels.as_ptr().cast(),
                &bmi,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            ensure!(
                lines != 0 && lines != -1,
                "プリンターにページを送れません。"
            );
        }
        Ok(())
    }
}

struct StagedPdf {
    path: PathBuf,
}
impl Drop for StagedPdf {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
impl StagedPdf {
    fn new() -> Result<Self> {
        let dir = crate::config::profile().join("spool");
        fs::create_dir_all(&dir)?;
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_nanos();
        let path = dir.join(format!("sheet-{}-{unique}.pdf", std::process::id()));
        ensure!(!path.exists(), "一時ファイル名が重複しました。");
        Ok(Self { path })
    }
    fn finish(&self, out: &Output, expected: usize) -> Result<()> {
        // Some drivers close the file shortly after EndDoc returns.
        for _ in 0..150 {
            use std::os::windows::fs::OpenOptionsExt;
            if let Ok(mut input) = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&self.path)
                && input.metadata()?.len() > 8
            {
                let mut head = [0; 5];
                input.read_exact(&mut head)?;
                ensure!(
                    &head == b"%PDF-",
                    "仮想プリンターの出力がPDFではありません。"
                );
                let mut verifier = Worker::new()?;
                let check = verifier
                    .request(
                        serde_json::json!({"op":"load"}),
                        &crate::service::read(&self.path, true)?,
                    )
                    .context("出力PDFを確認できません。")?
                    .0;
                ensure!(
                    check["sizes"]
                        .as_array()
                        .is_some_and(|s| s.len() == expected),
                    "出力ページ数を確認できませんでした。"
                );
                input.rewind()?;
                return out.write(|dest| io::copy(&mut input, dest).map(|_| ()));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        bail!("仮想プリンターの出力が完了しませんでした。")
    }
}

pub struct Job<'a> {
    pub name: &'a str,
    pub queue: &'a str,
    pub output: Option<&'a Output>,
    pub plan: &'a Plan,
    pub cancel: &'a AtomicBool,
    pub physical_only: bool,
}
// The imposition, raster buffer checks and cancellation points are shared by
// GDI and the memory-only test consumer. No page data is queued here.
enum OutputStep<'a> {
    Begin,
    Image(usize, usize, &'a Raster),
    End,
}
impl Job<'_> {
    fn check_cancel(&self) -> Result<()> {
        ensure!(!self.cancel.load(Ordering::Acquire), "印刷を中止しました。");
        Ok(())
    }

    pub fn send(
        &self,
        worker: &mut Worker,
        print_dpi: Option<u16>,
        progress: impl FnMut(usize, usize),
    ) -> Result<()> {
        let plan = self.plan;
        let dpi = print_dpi.context("このPDFでは印刷が許可されていません。")?;
        let pdf = self.queue == PDF_QUEUE;
        ensure!(
            !self.physical_only || (!pdf && self.output.is_none()),
            "印刷専用モードではファイルに出力できません。"
        );
        ensure!(pdf == self.output.is_some(), "印刷先を確認してください。");
        if let Some(out) = self.output {
            let out = out.path();
            ensure!(
                out.is_absolute()
                    && out
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("pdf")),
                "PDF の保存先を選択してください。"
            );
        }
        self.check_cancel()?;
        #[cfg(feature = "ui-test")]
        if crate::checks::print_test() {
            return self.test_print(worker, dpi, progress);
        }
        ensure!(
            printers(self.physical_only)?
                .names
                .iter()
                .any(|p| p == self.queue),
            "このプリンターを利用できません。"
        );
        self.check_cancel()?;
        let mut device = Device::open(self.queue, plan, self.physical_only)?;
        for face in &plan.faces {
            for (slot, &n) in face.iter().enumerate() {
                if n != 0 {
                    device.rect(plan, n, slot)?;
                }
            }
        }
        let stage = if pdf { Some(StagedPdf::new()?) } else { None };
        let out_w = stage.as_ref().map(|s| wide(&s.path.to_string_lossy()));
        let name = wide(self.name);
        let desc = DOCINFOW {
            cbSize: size_of::<DOCINFOW>() as i32,
            lpszDocName: name.as_ptr(),
            lpszOutput: out_w.as_ref().map_or(null(), |v| v.as_ptr()),
            ..Default::default()
        };
        let dc = device.dc;
        self.check_cancel()?;
        if unsafe { StartDocW(dc, &desc) } <= 0 {
            return Err(os_error()).context("印刷ジョブを開始できません。");
        }
        device.running = true;
        let total = self.stream(worker, dpi, progress, |step| {
            match step {
                OutputStep::Begin => {
                    ensure!(unsafe { StartPage(dc) } > 0, "印刷面の開始に失敗しました。")
                }
                OutputStep::Image(page, slot, image) => {
                    device.draw(device.rect(plan, page, slot)?, image)?
                }
                OutputStep::End => ensure!(unsafe { EndPage(dc) } > 0, "印刷面を完了できません。"),
            }
            Ok(())
        })?;
        ensure!(
            unsafe { EndDoc(dc) } > 0,
            "印刷ジョブの処理に失敗しました。"
        );
        device.running = false;
        drop(device);
        if let (Some(stage), Some(out)) = (stage, self.output) {
            stage.finish(out, total)?;
        }
        Ok(())
    }

    fn stream(
        &self,
        worker: &mut Worker,
        dpi: u16,
        mut progress: impl FnMut(usize, usize),
        mut emit: impl FnMut(OutputStep<'_>) -> Result<()>,
    ) -> Result<usize> {
        let plan = self.plan;
        let copies = plan.opts.copies as usize;
        let need_separator = plan.opts.mode != Mode::Single && plan.faces.len() % 2 == 1;
        let total = plan.faces.len() * copies + if need_separator { copies - 1 } else { 0 };
        let mut done = 0;
        for copy in 0..copies {
            for face in &plan.faces {
                self.check_cancel()?;
                emit(OutputStep::Begin)?;
                for (slot, &page) in face.iter().enumerate() {
                    if page == 0 {
                        continue;
                    }
                    self.check_cancel()?;
                    let pos = plan.placements[page - 1];
                    let long = (pos.w.max(pos.h) / 25.4 * f64::from(dpi)).round() as u32;
                    let (info,pixels)=worker.request(serde_json::json!({"op":"printRaster","page":page,"edge":long,"color":plan.opts.color}),&[])?;
                    let (width, height) = (
                        info["w"].as_i64().unwrap_or(0),
                        info["h"].as_i64().unwrap_or(0),
                    );
                    ensure!(
                        (1..=5200).contains(&width)
                            && (1..=5200).contains(&height)
                            && pixels.len() == (width * height * 4) as usize,
                        "印刷画像のサイズが不正です。"
                    );
                    let image = Raster {
                        width: width as i32,
                        height: height as i32,
                        pixels,
                    };
                    self.check_cancel()?;
                    emit(OutputStep::Image(page, slot, &image))?;
                }
                self.check_cancel()?;
                emit(OutputStep::End)?;
                done += 1;
                progress(done, total);
            }
            // 部の途中で次の原稿が前の部の最終用紙の裏面に来ないようにする。
            if need_separator && copy + 1 < copies {
                self.check_cancel()?;
                emit(OutputStep::Begin)?;
                emit(OutputStep::End)?;
                done += 1;
                progress(done, total);
            }
        }
        self.check_cancel()?;
        Ok(done)
    }

    #[cfg(feature = "ui-test")]
    fn test_print(
        &self,
        worker: &mut Worker,
        dpi: u16,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<()> {
        ensure!(self.physical_only && self.output.is_none());
        ensure!(
            matches!(self.queue, "test-finish" | "test-stop" | "test-error"),
            "Unexpected test target"
        );
        let mut images = 0;
        self.stream(
            worker,
            dpi,
            |done, total| {
                progress(done, total);
                if self.queue == "test-stop" && done == 1 {
                    // Give the UI a bounded window to send the real cancel command.
                    for _ in 0..200 {
                        if self.cancel.load(Ordering::Acquire) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
            },
            |step| {
                if let OutputStep::Image(_, _, image) = step {
                    ensure!(self.queue != "test-error", "test driver error");
                    ensure!(image.width.max(image.height) <= i32::from(dpi) * 12);
                    images += 1;
                }
                Ok(())
            },
        )?;
        ensure!(images > 0);
        crate::browser::trace(&format!("print stream {images} images {dpi} dpi"));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn print_only_rejects_file_drivers_ports_and_unknown_devices() {
        for (name, driver, port) in [
            ("Local", "Microsoft Print To PDF", "USB001"),
            ("Local", "Microsoft XPS Document Writer v4", "PORTPROMPT:"),
            ("Office", "Generic", "FILE:"),
            ("Office", "Generic", r"C:\test\output.prn"),
            ("Office", "Generic", "USB001,FILE:"),
            ("Office", "", "USB001"),
            ("Office", "Generic", ""),
            ("Office", "Generic", "unknown"),
        ] {
            assert!(!physical_queue(name, driver, port, 0));
        }
        for port in [
            "USB001",
            "192.168.10.22",
            "IP_192.168.2.15",
            "WSD-example",
            "LPT1:",
        ] {
            assert!(physical_queue("Office", "Printer", port, 0));
        }
        assert!(!physical_queue(
            "Office",
            "Printer",
            "USB001",
            PRINTER_ATTRIBUTE_KEEPPRINTEDJOBS
        ));
        assert!(!physical_queue(
            "Office",
            "Printer",
            "unknown",
            PRINTER_ATTRIBUTE_NETWORK
        ));
        assert!(physical_queue(
            "Office",
            "Printer",
            "IP_192.168.2.15",
            PRINTER_ATTRIBUTE_NETWORK
        ));
    }
}
