//! Artwork exported alongside text. Every bitmap is local to one page.
//! Only the user-requested output contains persistent image data.
use super::*;
use crate::pdf::Raster;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Pictures {
    None,
    Figures,
    Pages,
}
impl Pictures {
    pub fn parse(q: &Value) -> Result<Self> {
        match q.get("images") {
            None | Some(Value::Null | Value::Bool(false)) => Ok(Self::None),
            Some(Value::String(v)) if v == "figures" => Ok(Self::Figures),
            Some(Value::String(v)) if v == "pages" => Ok(Self::Pages),
            _ => bail!("画像の書き出し方法が不正です。"),
        }
    }
}

pub(super) struct Picture {
    pub name: String,
    pub data: Vec<u8>,
    pub label: String,
    width_pt: f64,
    height_pt: f64,
}
impl Picture {
    // Keep the physical size and aspect ratio, fitting large pictures to
    // an A4 text column or a single Excel row (409 pt limit).
    pub fn fit(&self, excel: bool) -> (u32, u32) {
        let (w, h) = if excel { (460., 380.) } else { (446., 656.) };
        let scale = 1_f64.min(w / self.width_pt).min(h / self.height_pt);
        let emu = |v: f64| (v * scale * 12700.).round().max(1.) as u32;
        (emu(self.width_pt), emu(self.height_pt))
    }
}

#[derive(Default)]
pub(super) struct ImageBudget {
    pub count: usize,
    bytes: usize,
    pixels: usize,
}

impl ImageBudget {
    pub fn collect(
        &mut self,
        doc: &Document,
        page: usize,
        mode: Pictures,
        dpi: u64,
        omit: &[usize],
    ) -> Result<Vec<Picture>> {
        if mode == Pictures::None {
            return Ok(Vec::new());
        }
        let [w, h] = doc.points(page)?;
        let mut boxes = if mode == Pictures::Pages {
            vec![[0., 0., w, h]]
        } else {
            doc.figure_boxes(page)?
        };
        ensure!(
            omit.is_empty()
                || (mode == Pictures::Figures
                    && omit.windows(2).all(|p| p[0] < p[1])
                    && omit.last().is_some_and(|&i| i < boxes.len())),
            "画像の選択が変わりました。抽出する図を確認してください。"
        );
        for &i in omit.iter().rev() {
            boxes.remove(i);
        }
        if boxes.is_empty() {
            return Ok(Vec::new());
        }
        let edge = (w.max(h) * dpi as f32 / 72.).round() as u32;
        let bmp = doc.raster(page, edge, true)?;
        let sx = bmp.width as f64 / f64::from(w);
        let sy = bmp.height as f64 / f64::from(h);
        let mut pictures = Vec::with_capacity(boxes.len());
        for [l, t, r, b] in boxes {
            let col = |x: f32| (f64::from(x) * sx).round().clamp(0., bmp.width as f64) as usize;
            let row = |y: f32| (f64::from(y) * sy).round().clamp(0., bmp.height as f64) as usize;
            let (x, y, right, bottom) = (col(l), row(t), col(r), row(b));
            let (width, height) = (right - x, bottom - y);
            if width == 0 || height == 0 {
                continue;
            }
            self.pixels += width * height;
            ensure!(
                self.count < 10_000 && self.pixels <= 1_500_000_000,
                "画像が多すぎます。ページを分けるか、解像度を下げてください。"
            );
            let data = png_crop(&bmp, x, y, width, height)?;
            self.bytes += data.len();
            ensure!(
                self.bytes <= 256 * 1024 * 1024,
                "画像データが大きすぎます。ページを分けるか、解像度を下げてください。"
            );
            self.count += 1;
            let index = pictures.len() + 1;
            let (name, label) = if mode == Pictures::Pages {
                (format!("page-{page:04}.png"), format!("{page} ページ全体"))
            } else {
                (
                    format!("page-{page:04}-{index:03}.png"),
                    format!("{page} ページ　図 {index}"),
                )
            };
            pictures.push(Picture {
                name,
                data,
                label,
                width_pt: width as f64 / sx,
                height_pt: height as f64 / sy,
            });
        }
        Ok(pictures)
    }
}

// PDFium supplies top-down BGRA on white. Encode one row at a time instead
// of holding a whole RGB duplicate of the rendered page for each region.
fn png_crop(page: &Raster, x: usize, y: usize, w: usize, h: usize) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    let mut encoder = png::Encoder::new(&mut output, w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header()?;
    {
        let mut stream = writer.stream_writer()?;
        let mut rgb = vec![0u8; w * 3];
        for row in y..y + h {
            let offset = (row * page.width as usize + x) * 4;
            let pixels = &page.pixels[offset..offset + w * 4];
            for (src, dest) in pixels
                .as_chunks::<4>()
                .0
                .iter()
                .zip(rgb.as_chunks_mut::<3>().0)
            {
                dest.copy_from_slice(&[src[2], src[1], src[0]]);
            }
            stream.write_all(&rgb)?;
        }
        stream.finish()?;
    }
    writer.finish()?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn png_crop_is_top_down_rgb_without_neighbors() {
        let page = Raster {
            width: 3,
            height: 2,
            pixels: vec![
                0, 0, 0, 255, 1, 2, 3, 255, 4, 5, 6, 255, 0, 0, 0, 255, 7, 8, 9, 255, 10, 11, 12,
                255,
            ],
        };
        let data = png_crop(&page, 1, 0, 2, 2).unwrap();
        let img = image::load_from_memory(&data).unwrap().to_rgb8();
        assert_eq!(img.dimensions(), (2, 2));
        assert_eq!(img.as_raw(), &[3, 2, 1, 6, 5, 4, 9, 8, 7, 12, 11, 10]);
    }
}
