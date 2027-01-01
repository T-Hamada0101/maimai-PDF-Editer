//! Compose an imposed face using the same geometry and worker rasters as Job::stream.
//! No device context, spooler, WebView, or printer driver is involved in preview.
use super::{Plan, Session, checked_raster, preview_url};
use anyhow::{Context, Result, ensure};
use image::{Rgba, RgbaImage, imageops};
use serde_json::{Value, json};

impl Session {
    pub(crate) fn print_face(&mut self, plan: &Plan, face: usize, edge: u32) -> Result<Value> {
        ensure!(
            self.meta["protected"] == false
                && self.meta["extract"] == true
                && self.meta["printDpi"].is_u64(),
            "この文書では印刷プレビューを取得できません。"
        );
        ensure!(
            (1..=plan.faces.len()).contains(&face) && (160..=2400).contains(&edge),
            "プレビューの面または寸法が範囲外です。"
        );
        let pages = &plan.faces[face - 1];
        let scale = edge as f64 / plan.paper.w.max(plan.paper.h);
        let px = |mm: f64| (mm * scale).round() as u32;
        let mut paper = RgbaImage::from_pixel(px(plan.paper.w), px(plan.paper.h), Rgba([255; 4]));
        for (slot, &page) in pages.iter().enumerate() {
            if page == 0 {
                continue;
            }
            let p = plan.placements[page - 1];
            let (x, y) = (
                px(p.x + slot as f64 * plan.paper.w / pages.len() as f64),
                px(p.y),
            );
            let (w, h) = (px(p.w).max(1), px(p.h).max(1));
            let (info,pixels)=self.worker.as_mut().context("文書を開いてください。")?.request(
                json!({"op":"printRaster","page":page,"edge":w.max(h),"color":plan.opts.color,"rev":self.meta["rev"]}),&[])?;
            let bmp = checked_raster(&info, pixels)?;
            // Keep the worker's BGRA order until the final PNG conversion.
            let img = RgbaImage::from_raw(bmp.width as u32, bmp.height as u32, bmp.pixels)
                .context("印刷用画像を確認できません。")?;
            let img = if img.dimensions() == (w, h) {
                img
            } else {
                imageops::resize(&img, w, h, imageops::FilterType::Triangle)
            };
            imageops::replace(&mut paper, &img, x.into(), y.into());
        }
        let raster = crate::pdf::Raster {
            width: paper.width() as i32,
            height: paper.height() as i32,
            pixels: paper.into_raw(),
        };
        Ok(preview_url(&raster.rgba_png()?))
    }
}
