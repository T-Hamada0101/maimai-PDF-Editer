//! PDFium is statically linked. Handles, backing bytes and the native library
//! stay together on the PDF worker. No PDF path is passed into the browser.
use crate::layout::Size;
use anyhow::{Context, Result, bail, ensure};
use std::{
    cell::RefCell,
    ffi::{c_char, c_void},
    ptr::{NonNull, null, null_mut},
    rc::{Rc, Weak},
    sync::{Mutex, MutexGuard},
};

// Restricted subset of public/fpdfview.h, chromium/8196, Windows x64.
// FPDF_BOOL and C int are 32 bits. Windows unsigned long is also 32 bits.
type Handle = *mut c_void;
#[repr(C)]
#[derive(Default)]
struct PageSize {
    width: f32,
    height: f32,
}
unsafe extern "C" {
    fn FPDF_InitLibrary();
    fn FPDF_DestroyLibrary();
    fn FPDF_LoadMemDocument64(data: *const c_void, size: usize, password: *const c_char) -> Handle;
    fn FPDF_GetLastError() -> u32;
    fn FPDF_GetPageCount(doc: Handle) -> i32;
    fn FPDF_GetPageSizeByIndexF(doc: Handle, page: i32, size: *mut PageSize) -> i32;
    fn FPDF_GetDocUserPermissions(doc: Handle) -> u32;
    fn FPDF_GetSecurityHandlerRevision(doc: Handle) -> i32;
    fn FPDF_CloseDocument(doc: Handle);
    fn FPDF_LoadPage(doc: Handle, index: i32) -> Handle;
    fn FPDF_ClosePage(page: Handle);
    fn FPDFBitmap_CreateEx(w: i32, h: i32, format: i32, data: *mut c_void, stride: i32) -> Handle;
    fn FPDFBitmap_Destroy(bitmap: Handle);
    fn FPDF_RenderPageBitmap(
        bitmap: Handle,
        page: Handle,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        rotation: i32,
        flags: i32,
    );
}

const BGRA: i32 = 4;
const ANNOTATIONS: i32 = 1;
const PRINTING: i32 = 0x800;
const MAX_BYTES: u64 = 512 * 1024 * 1024;
const MAX_PAGES: i32 = 10_000;

// PDFium is process-global and non-reentrant. The app has a single PDF worker.
// This gate also makes concurrent test cases safe. Multiple documents on the
// same thread share the library while a print-to-PDF result is checked.
static EXCLUSIVE: Mutex<()> = Mutex::new(());
thread_local! { static INSTANCE:RefCell<Weak<Library>>=const{RefCell::new(Weak::new())}; }
pub struct Library {
    _lock: MutexGuard<'static, ()>,
}
impl Library {
    pub fn acquire() -> Rc<Self> {
        INSTANCE.with(|instance| {
            if let Some(active) = instance.borrow().upgrade() {
                return active;
            }
            let lock = EXCLUSIVE.lock().unwrap_or_else(|e| e.into_inner());
            // SAFETY: This thread has exclusive use of the global library.
            unsafe {
                FPDF_InitLibrary();
            }
            let lib = Rc::new(Self { _lock: lock });
            instance.replace(Rc::downgrade(&lib));
            lib
        })
    }
}
impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: All native documents have closed before the last Rc is dropped.
        unsafe {
            FPDF_DestroyLibrary();
        }
    }
}

struct Page(NonNull<c_void>);
impl Drop for Page {
    fn drop(&mut self) {
        unsafe {
            FPDF_ClosePage(self.0.as_ptr());
        }
    }
}
struct Bitmap(NonNull<c_void>);
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            FPDFBitmap_Destroy(self.0.as_ptr());
        }
    }
}

pub struct Document {
    // At most one display page on this worker. No extra copy of its pixels.
    last_display: RefCell<Option<(usize, Page)>>,
    handle: NonNull<c_void>,
    _bytes: Rc<Vec<u8>>,
    _library: Rc<Library>,
    pub sizes: Vec<Size>,
    pub print_dpi: Option<u16>,
    pub protected: bool,
    pub extract: bool,
    pub rights: crate::print_edits::Rights,
}

impl Drop for Document {
    fn drop(&mut self) {
        // A PDFium page cannot outlive its document handle.
        self.last_display.take();
        // SAFETY: Both the memory snapshot and library outlive the native handle.
        unsafe {
            FPDF_CloseDocument(self.handle.as_ptr());
        }
    }
}

fn permitted_dpi(revision: i32, permissions: u32) -> Option<u16> {
    const PRINT: u32 = 1 << 2;
    const HIGH_QUALITY: u32 = 1 << 11;
    if revision == -1 {
        Some(300)
    } else if !(2..=6).contains(&revision) || permissions & PRINT == 0 {
        None
    } else if revision >= 3 && permissions & HIGH_QUALITY == 0 {
        Some(150)
    } else {
        Some(300)
    }
}

impl Document {
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        Self::from_shared(Rc::new(bytes))
    }
    pub fn snapshot(&self) -> Rc<Vec<u8>> {
        self._bytes.clone()
    }
    pub fn from_shared(bytes: Rc<Vec<u8>>) -> Result<Self> {
        ensure!(
            (8..=MAX_BYTES).contains(&(bytes.len() as u64)),
            "PDFファイルの大きさが不正です。"
        );
        ensure!(
            bytes[..bytes.len().min(1024)]
                .windows(5)
                .any(|s| s == b"%PDF-"),
            "有効なPDFではありません。"
        );
        let library = Library::acquire();
        // SAFETY: The allocation is immutable for the full lifetime of the
        // document. No password prompt, script, attachment, or link is invoked.
        let raw = unsafe { FPDF_LoadMemDocument64(bytes.as_ptr().cast(), bytes.len(), null()) };
        let Some(handle) = NonNull::new(raw) else {
            let code = unsafe { FPDF_GetLastError() };
            match code {
                4 => bail!("パスワードが必要なPDFは開けません。"),
                5 => bail!("このPDFの保護方式には対応していません。"),
                _ => bail!(
                    "PDFを読み込めません。破損やファイル形式を確認してください（エラー {code}）。"
                ),
            }
        };
        let mut doc = Self {
            last_display: RefCell::new(None),
            handle,
            _bytes: bytes,
            _library: library,
            sizes: Vec::new(),
            print_dpi: None,
            protected: false,
            extract: true,
            rights: Default::default(),
        };
        // Always use user rights, independent of how PDFium opened the document.
        unsafe {
            let revision = FPDF_GetSecurityHandlerRevision(raw);
            let flags = FPDF_GetDocUserPermissions(raw);
            doc.protected = revision != -1;
            doc.extract = !doc.protected || ((2..=6).contains(&revision) && flags & 16 != 0);
            doc.print_dpi = permitted_dpi(revision, flags);
            if doc.protected && doc.print_dpi.is_some() {
                doc.rights = crate::print_edits::Rights::from_user(revision, flags);
            }
        }
        doc.refresh_sizes()?;
        Ok(doc)
    }

    pub fn print_only(&self) -> bool {
        self.protected && self.print_dpi.is_some()
    }

    fn refresh_sizes(&mut self) -> Result<()> {
        self.last_display.take();
        let raw = self.handle.as_ptr();
        // SAFETY: The document guard closes the handle even on validation errors.
        unsafe {
            let count = FPDF_GetPageCount(raw);
            ensure!(
                (1..=MAX_PAGES).contains(&count),
                "対応ページ数は1～10,000ページです。"
            );
            self.sizes.clear();
            for n in 0..count {
                let mut size = PageSize::default();
                ensure!(
                    FPDF_GetPageSizeByIndexF(raw, n, &mut size) != 0
                        && size.width.is_finite()
                        && size.height.is_finite()
                        && size.width > 0.
                        && size.height > 0.,
                    "{}ページ目の寸法が不正です。",
                    n + 1
                );
                self.sizes.push(Size {
                    w: f64::from(size.width) * 25.4 / 72.,
                    h: f64::from(size.height) * 25.4 / 72.,
                });
            }
        }
        Ok(())
    }

    pub fn points(&self, number: usize) -> Result<[f32; 2]> {
        ensure!(
            (1..=self.sizes.len()).contains(&number),
            "ページ番号が範囲外です。"
        );
        let s = self.sizes[number - 1];
        Ok([(s.w * 72. / 25.4) as f32, (s.h * 72. / 25.4) as f32])
    }
    pub fn raster(&self, number: usize, long_edge: u32, color: bool) -> Result<Raster> {
        ensure!(
            (1..=self.sizes.len()).contains(&number),
            "ページ番号が範囲外です。"
        );
        let page = self.nth(number)?;
        self.raster_page(&page, number, long_edge, color)
    }

    fn raster_page(
        &self,
        page: &Page,
        number: usize,
        long_edge: u32,
        color: bool,
    ) -> Result<Raster> {
        let size = self.sizes[number - 1];
        let factor = f64::from(long_edge.clamp(64, 5200)) / size.w.max(size.h);
        let width = (size.w * factor).round().clamp(1., 5200.) as i32;
        let height = (size.h * factor).round().clamp(1., 5200.) as i32;
        let stride = width * 4;
        let mut pixels = vec![255u8; stride as usize * height as usize];
        // SAFETY: The page and bitmap guards live for the render call. The
        // caller-owned BGRA buffer is sized for the specified height and stride.
        unsafe {
            let bitmap = Bitmap(
                NonNull::new(FPDFBitmap_CreateEx(
                    width,
                    height,
                    BGRA,
                    pixels.as_mut_ptr().cast(),
                    stride,
                ))
                .context("ページの描画領域を作成できません。")?,
            );
            FPDF_RenderPageBitmap(
                bitmap.0.as_ptr(),
                page.0.as_ptr(),
                0,
                0,
                width,
                height,
                0,
                ANNOTATIONS | PRINTING,
            );
        }
        if !color {
            grayscale_bgra(&mut pixels);
        }
        Ok(Raster {
            width,
            height,
            pixels,
        })
    }

    pub fn render(&self, number: usize, long_edge: u32, color: bool) -> Result<Vec<u8>> {
        self.raster(number, long_edge, color)?.rgba_png()
    }

    pub fn preview(&self, number: usize, long_edge: u32, color: bool) -> Result<Vec<u8>> {
        let page = self.nth(number)?;
        let image = self.raster_page(&page, number, long_edge, true)?;
        if !self.protected && long_edge >= 480 {
            self.last_display.replace(Some((number, page)));
        }
        if color {
            image.rgba_png()
        } else {
            image.gray_png()
        }
    }
}

// Both preview and GDI apply the same rounding to the final rendered pixel,
// including images and annotations. Keep alpha and all 256 levels of gray.
fn luminance([b, g, r, _]: [u8; 4]) -> u8 {
    ((2126 * u32::from(r) + 7152 * u32::from(g) + 722 * u32::from(b) + 5000) / 10000) as u8
}
fn grayscale_bgra(bytes: &mut [u8]) {
    for px in bytes.as_chunks_mut::<4>().0 {
        let y = luminance(*px);
        *px = [y, y, y, px[3]];
    }
}

// Top-down BGRA. GDI consumes this directly, with no intermediate PNG.
pub struct Raster {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u8>,
}

impl Raster {
    pub(crate) fn rgba_png(mut self) -> Result<Vec<u8>> {
        // Exchange blue and red with one word load/store. The green and
        // alpha lanes are unchanged. PNG exports keep the same RGBA bytes.
        for px in self.pixels.as_chunks_mut::<4>().0 {
            let bgra = u32::from_le_bytes(*px);
            *px = ((bgra & 0xff00_ff00) | (bgra.rotate_left(16) & 0x00ff_00ff)).to_le_bytes();
        }
        self.png(png::ColorType::Rgba)
    }

    fn gray_png(mut self) -> Result<Vec<u8>> {
        // Pack directly to gray + alpha. Each output pair precedes the next
        // unread BGRA pixel, so the original allocation can be reused.
        let count = self.pixels.len() / 4;
        for i in 0..count {
            let px = self.pixels.as_chunks::<4>().0[i];
            self.pixels.as_chunks_mut::<2>().0[i] = [luminance(px), px[3]];
        }
        self.pixels.truncate(count * 2);
        self.png(png::ColorType::GrayscaleAlpha)
    }

    fn png(self, format: png::ColorType) -> Result<Vec<u8>> {
        let mut output = Vec::new();
        let mut encoder = png::Encoder::new(&mut output, self.width as u32, self.height as u32);
        encoder.set_color(format);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&self.pixels)?;
        writer.finish()?;
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grayscale_preserves_levels_and_alpha() {
        let mut gray: Vec<_> = (0..=255u8).flat_map(|n| [n, n, n, 111]).collect();
        let original = gray.clone();
        grayscale_bgra(&mut gray);
        assert_eq!(original, gray);
        let mut colors = [0, 0, 255, 255, 0, 255, 0, 192, 255, 0, 0, 100];
        grayscale_bgra(&mut colors);
        assert_eq!(
            colors,
            [54, 54, 54, 255, 182, 182, 182, 192, 18, 18, 18, 100]
        );
    }
    #[test]
    fn respect_print_permissions() {
        assert_eq!(permitted_dpi(-1, 0), Some(300));
        assert_eq!(permitted_dpi(2, 4), Some(300));
        assert_eq!(permitted_dpi(3, 4), Some(150));
        assert_eq!(permitted_dpi(6, 0x800), None);
        assert_eq!(permitted_dpi(6, 0x804), Some(300));
        assert_eq!(permitted_dpi(0, u32::MAX), None);
        assert_eq!(permitted_dpi(7, u32::MAX), None);
    }
    #[test]
    fn render_document() -> Result<()> {
        let doc = Document::from_bytes(native::test_pdf()?)?;
        for (n, color) in [(1, false), (1, true)] {
            let encoded = doc.render(n, 1400, color)?;
            let decoder = png::Decoder::new(std::io::Cursor::new(encoded));
            let mut reader = decoder.read_info()?;
            let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
            let info = reader.next_frame(&mut pixels)?;
            assert_eq!(info.width.max(info.height), 1400);
            let r = doc.raster(n, 1400, color)?;
            for px in pixels.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
            assert!(r.pixels == pixels, "印刷画像とプレビューが一致しません。");
            let preview = doc.preview(n, 1400, color)?;
            let decoded = image::load_from_memory(&preview)?.into_rgba8();
            assert_eq!(decoded.dimensions(), (r.width as u32, r.height as u32));
            assert!(
                decoded
                    .as_raw()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(r.pixels.as_chunks::<4>().0)
                    .all(|([r, g, b, a], px)| [*b, *g, *r, *a] == *px)
            );
            assert!(pixels.as_chunks::<4>().0.iter().any(|p| p[0] < 200));
            assert_eq!(
                pixels.as_chunks::<4>().0.iter().any(|p| p[0] != p[1]),
                color
            );
        }
        assert!(doc.render(0, 800, false).is_err());
        assert!(doc.preview(2, 800, true).is_err());
        Ok(())
    }

    #[test]
    fn preview_reuses_only_the_current_unprotected_page() -> Result<()> {
        let mut doc = Document::from_bytes(native::test_pdf()?)?;
        doc.preview(1, 192, true)?;
        assert!(doc.last_display.borrow().is_none());
        doc.preview(1, 720, true)?;
        assert_eq!(doc.last_display.borrow().as_ref().map(|p| p.0), Some(1));
        let second = doc.preview(1, 1080, false)?;
        let fresh = Document::from_shared(doc.snapshot())?;
        assert!(second == fresh.preview(1, 1080, false)?);
        doc.refresh_sizes()?;
        assert!(doc.last_display.borrow().is_none());
        doc.protected = true;
        doc.preview(1, 720, true)?;
        assert!(doc.last_display.borrow().is_none());
        Ok(())
    }

    #[test]
    fn preview_is_lossless_for_gray_color_and_partial_alpha() -> Result<()> {
        let pixels: Vec<u8> = (0..=255u8)
            .flat_map(|v| [v, v.wrapping_mul(11), !v, v.wrapping_mul(7)])
            .collect();
        for color in [true, false] {
            let image = Raster {
                width: 16,
                height: 16,
                pixels: pixels.clone(),
            };
            let mut expected = pixels.clone();
            let encoded = if color {
                image.rgba_png()?
            } else {
                grayscale_bgra(&mut expected);
                image.gray_png()?
            };
            for pixel in expected.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
            let preview = image::load_from_memory(&encoded)?;
            assert_eq!(
                preview.color(),
                if color {
                    image::ColorType::Rgba8
                } else {
                    image::ColorType::La8
                }
            );
            assert_eq!(preview.into_rgba8().into_raw(), expected);
        }
        Ok(())
    }

    #[test]
    #[ignore = "timing only: run cargo test --release preview_benchmark -- --ignored --nocapture"]
    fn preview_benchmark() -> Result<()> {
        use std::time::Instant;
        // Compare both encodings on the exact same PDFium pixels. Exclude
        // rendering, the input clone, IPC and WebView decoding from the timer.
        let doc = Document::from_bytes(native::test_pdf()?)?;
        for (edge, color) in [(320, true), (1280, true), (2240, true), (1280, false)] {
            let raw = doc.raster(1, edge, true)?;
            let mut samples = [Vec::new(), Vec::new()];
            let mut sizes = [0; 2];
            for round in 0..10 {
                for i in [round % 2, 1 - round % 2] {
                    let mut bitmap = Raster {
                        width: raw.width,
                        height: raw.height,
                        pixels: raw.pixels.clone(),
                    };
                    let start = Instant::now();
                    let png = if i == 0 {
                        if !color {
                            grayscale_bgra(&mut bitmap.pixels);
                        }
                        for p in bitmap.pixels.as_chunks_mut::<4>().0 {
                            p.swap(0, 2);
                        }
                        bitmap.png(png::ColorType::Rgba)?
                    } else if color {
                        bitmap.rgba_png()?
                    } else {
                        bitmap.gray_png()?
                    };
                    let elapsed = start.elapsed().as_micros();
                    if round > 0 {
                        samples[i].push(elapsed);
                    }
                    sizes[i] = png.len();
                }
            }
            let median = samples.map(|mut times| {
                times.sort_unstable();
                times[times.len() / 2]
            });
            eprintln!("edge={edge} color={color} RGBA / preview: {median:?} us, {sizes:?} bytes");
        }
        Ok(())
    }
}
#[path = "native.rs"]
mod native;
#[cfg(test)]
pub(crate) use native::test_pdf;
pub(crate) use native::{Element, PlacedGlyph, SearchArea, TextPaint, validate_box};
pub use native::{ImageEdit, Overlay, PageEdit};
