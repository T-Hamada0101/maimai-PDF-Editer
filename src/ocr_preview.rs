//! Render the review rows of an already viewable protected page inside the
//! worker. Only the label bitmaps, placement and scores reach the WebView.
//! No PDF text objects, font subsets, clipboard or temporary files are used.
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{mem::size_of, ptr::null_mut};
use windows_sys::{
    Win32::{Foundation::SIZE, Graphics::Gdi::*},
    core::w,
};

pub(super) struct Labels(HDC);

// A selected object must be unselected before it can be deleted.
struct Selected(HDC, HGDIOBJ, HGDIOBJ);
impl Selected {
    fn new(dc: HDC, obj: HGDIOBJ) -> Result<Self> {
        ensure!(!obj.is_null(), "認識結果を描画できません。");
        // SAFETY: Both handles are owned by this thread. The caller keeps
        // the memory DC alive until the selection has been restored.
        let old = unsafe { SelectObject(dc, obj) };
        if old.is_null() {
            unsafe { DeleteObject(obj) };
            anyhow::bail!("認識結果の描画を開始できません。");
        }
        Ok(Self(dc, obj, old))
    }
}
impl Drop for Selected {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.0, self.2);
            DeleteObject(self.1);
        }
    }
}

impl Drop for Labels {
    fn drop(&mut self) {
        unsafe { DeleteDC(self.0) };
    }
}

impl Labels {
    pub(super) fn new() -> Result<Self> {
        // SAFETY: Create a private memory DC, never a screen or printer DC.
        let dc = unsafe { CreateCompatibleDC(null_mut()) };
        ensure!(!dc.is_null(), "認識結果の表示を準備できません。");
        Ok(Self(dc))
    }

    pub(super) fn draw(&self, label: &str) -> Result<String> {
        let units: Vec<u16> = label.encode_utf16().collect();
        ensure!(
            !units.is_empty() && units.len() <= 8192,
            "認識行が長すぎます。"
        );
        let n = units.len() as i32;
        let mut size = SIZE::default();
        // SAFETY: The face name is terminated. Both text APIs receive the
        // explicit UTF-16 length. All GDI objects outlive the drawing commands.
        let font = unsafe {
            CreateFontW(
                -28,
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                SHIFTJIS_CHARSET.into(),
                OUT_DEFAULT_PRECIS.into(),
                CLIP_DEFAULT_PRECIS.into(),
                ANTIALIASED_QUALITY.into(),
                DEFAULT_PITCH.into(),
                w!("Meiryo UI"),
            )
        };
        let _font = Selected::new(self.0, font)?;
        ensure!(
            unsafe { GetTextExtentPoint32W(self.0, units.as_ptr(), n, &mut size) } != 0
                && (0..=32760).contains(&size.cx)
                && (1..=128).contains(&size.cy),
            "認識行の寸法を確認できません。"
        );
        let (width, height) = (size.cx + 4, size.cy + 2);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = null_mut();
        // SAFETY: A top-down 32-bit DIB has exactly width*4 bytes per row.
        // Initialize the whole surface, then flush GDI before reading pixels.
        let bitmap =
            unsafe { CreateDIBSection(self.0, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0) };
        let _bitmap = Selected::new(self.0, bitmap)?;
        ensure!(!pixels.is_null(), "認識結果の画像を作成できません。");
        let len = width as usize * height as usize * 4;
        let alpha = unsafe {
            pixels.cast::<u8>().write_bytes(255, len);
            ensure!(
                TextOutW(self.0, 2, 1, units.as_ptr(), n) != 0 && GdiFlush() != 0,
                "認識行を描画できません。"
            );
            std::slice::from_raw_parts(pixels.cast::<u8>(), len)
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [32, 255 - p[0]])
                .collect::<Vec<u8>>()
        };
        let mut data = Vec::new();
        let mut png = png::Encoder::new(&mut data, width as u32, height as u32);
        png.set_color(png::ColorType::GrayscaleAlpha);
        png.set_depth(png::BitDepth::Eight);
        png.set_compression(png::Compression::Fast);
        let mut writer = png.write_header()?;
        writer.write_image_data(&alpha)?;
        writer.finish()?;
        Ok(STANDARD.encode(data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn screen_labels_are_nonempty_transparent_bitmaps() {
        let painter = Labels::new().unwrap();
        for line in ["取扱説明書", "型番 ABC-123", "操作 12345 - 手順"] {
            let png = STANDARD.decode(painter.draw(line).unwrap()).unwrap();
            let image = image::load_from_memory(&png).unwrap().into_luma_alpha8();
            assert!(image.width() > 12 && image.height() >= 28);
            assert!(image.pixels().any(|p| p[1] > 200));
            assert!(image.pixels().any(|p| p[1] == 0));
            assert!(!png.windows(line.len()).any(|s| s == line.as_bytes()));
        }
    }
}
