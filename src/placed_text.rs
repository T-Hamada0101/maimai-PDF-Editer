//! Native type and ink for fixed-layout exports. The live document is never
//! rewritten. All object handles are scoped to one private, unsaved page.
use super::*;
use std::collections::HashMap;

unsafe extern "C" {
    fn FPDFText_GetTextObject(text: H, index: i32) -> H;
    fn FPDFText_GetMatrix(text: H, index: i32, matrix: *mut Matrix) -> i32;
    fn FPDFText_GetCharOrigin(text: H, index: i32, x: *mut f64, y: *mut f64) -> i32;
    fn FPDFText_GetFontSize(text: H, index: i32) -> f64;
    fn FPDFText_GetFontWeight(text: H, index: i32) -> i32;
    fn FPDFText_GetFillColor(
        text: H,
        index: i32,
        r: *mut u32,
        g: *mut u32,
        b: *mut u32,
        a: *mut u32,
    ) -> i32;
    fn FPDFPageObj_GetIsActive(object: H, active: *mut i32) -> i32;
    fn FPDFPageObj_SetIsActive(object: H, active: i32) -> i32;
}

pub(crate) struct PlacedGlyph {
    pub ch: char,
    pub space_before: bool,
    pub bounds: BoxPt,
    pub origin: [f32; 2],
    pub em: f32,
    pub rgb: [u8; 3],
    pub bold: bool,
    pub horizontal: bool,
}

struct InkSource {
    handle: H,
    chars: Vec<usize>,
    band: u8,
}

// Separate text objects sharing pixels. A covered older edition of a label
// can lie directly underneath the visible one. Hiding *all* text together
// would incorrectly index both, even when a panel covers the older one.
fn bands(objects: &mut [InkSource], rects: &[[usize; 4]], size: [usize; 2]) -> Result<u8> {
    let [w, h] = size;
    let mut map = vec![0u8; w * h];
    let mut budget = 8 * w * h + 2_000_000;
    let mut used = 0;
    for object in objects {
        let mut occupied = 0u8;
        for &idx in &object.chars {
            let [l, t, r, b] = rects[idx];
            budget = budget
                .checked_sub((r - l) * (b - t))
                .context("文字の重なりが多すぎます。")?;
            for y in t..b {
                for &v in &map[y * w + l..y * w + r] {
                    occupied |= v
                }
            }
        }
        // Bound the number of full-page probes. More complex overprints
        // remain rasterized rather than exposing uncertain text.
        let band = [1u8, 2, 4, 8]
            .into_iter()
            .find(|bit| occupied & bit == 0)
            .unwrap_or(0);
        object.band = band;
        used |= band;
        for &idx in &object.chars {
            let [l, t, r, b] = rects[idx];
            for y in t..b {
                for v in &mut map[y * w + l..y * w + r] {
                    *v |= band
                }
            }
        }
    }
    Ok(used)
}

struct MutedText(Vec<H>);
impl Drop for MutedText {
    fn drop(&mut self) {
        // SAFETY: This guard is dropped before the owning text page and page.
        for &o in &self.0 {
            unsafe {
                FPDFPageObj_SetIsActive(o, 1);
            }
        }
    }
}

impl Document {
    pub(crate) fn layout_rasters(
        &self,
        n: usize,
        edge: u32,
    ) -> Result<(Raster, Option<Raster>, Vec<PlacedGlyph>)> {
        ensure!(
            !self.protected && self.extract,
            "保護された文書は書き出せません。"
        );
        let [w, h] = self.points(n)?;
        let page = self.nth(n)?;
        let p = page.0.as_ptr();
        let screen = Matrix::from_page(p, w, h)?.inv();
        let original = self.raster_page(&page, n, edge, true)?;
        let mut glyphs = Vec::new();
        // SAFETY: The text and graphics objects borrow the page. Only active
        // painting text is muted after reading, never clipping paths or forms.
        unsafe {
            let text = TextPage(valid(FPDFText_LoadPage(p))?);
            let count = FPDFText_CountChars(text.0);
            ensure!(
                (0..=500_000).contains(&count),
                "ページの文字数が上限を超えています。"
            );
            let mut ids = HashMap::new();
            let mut objects = Vec::<InkSource>::new();
            for i in 0..count {
                let Some(ch) = char::from_u32(FPDFText_GetUnicode(text.0, i)) else {
                    continue;
                };
                if ch.is_control()
                    || ch.is_whitespace()
                    || matches!(
                        ch,
                        '\u{fffd}' | '\u{fffe}' | '\u{ffff}' | '\u{200b}' | '\u{ad}'
                    )
                {
                    continue;
                }
                let (mut l, mut r, mut b, mut t) = (0., 0., 0., 0.);
                if FPDFText_GetCharBox(text.0, i, &mut l, &mut r, &mut b, &mut t) == 0
                    || ![l, r, b, t].iter().all(|v| v.is_finite())
                {
                    continue;
                }
                let rect = screen.rect([l as f32, b as f32, r as f32, t as f32]);
                let [x, y, right, bottom] = rect;
                // Pages cropped from a spread often still contain the other
                // page's entire text stream. Do not emit off-page characters.
                if !rect.iter().all(|v| v.is_finite())
                    || right <= x
                    || bottom <= y
                    || right <= 0.
                    || bottom <= 0.
                    || x >= w
                    || y >= h
                    || x < -0.5
                    || y < -0.5
                    || right > w + 0.5
                    || bottom > h + 0.5
                {
                    continue;
                }
                let o = FPDFText_GetTextObject(text.0, i);
                if o.is_null() || FPDFPageObj_GetType(o) != 1 {
                    continue;
                }
                let mode = FPDFTextObj_GetTextRenderMode(o);
                if !matches!(mode, 0..=2) {
                    continue;
                }
                let mut active = 0;
                if FPDFPageObj_GetIsActive(o, &mut active) == 0 || active == 0 {
                    continue;
                }
                let (mut red, mut green, mut blue, mut alpha) = (0, 0, 0, 0);
                if FPDFText_GetFillColor(text.0, i, &mut red, &mut green, &mut blue, &mut alpha)
                    == 0
                    || alpha == 0
                {
                    continue;
                }
                let mut m = Matrix::default();
                let (mut ox, mut oy) = (0., 0.);
                if FPDFText_GetMatrix(text.0, i, &mut m) == 0
                    || FPDFText_GetCharOrigin(text.0, i, &mut ox, &mut oy) == 0
                {
                    continue;
                }
                let origin = screen.point(ox as f32, oy as f32);
                let transform = m.then(screen);
                let em = transform.c.hypot(transform.d) * FPDFText_GetFontSize(text.0, i) as f32;
                if !origin.iter().all(|v| v.is_finite()) || !(0.2..=4096.).contains(&em) {
                    continue;
                }
                let horizontal = transform.a > 0.
                    && transform.b.abs() < 0.015 * transform.a
                    && transform.d < 0.
                    && transform.c.abs() < 0.25 * transform.d.abs()
                    && mode == 0
                    && alpha == 255
                    && (origin[1] - bottom).abs() < em;
                glyphs.push(PlacedGlyph {
                    ch,
                    space_before: i > 0
                        && matches!(FPDFText_GetUnicode(text.0, i - 1), 0x20 | 0x3000 | 0xa0),
                    bounds: [x.max(0.), y.max(0.), right.min(w), bottom.min(h)],
                    origin,
                    em,
                    rgb: [red as u8, green as u8, blue as u8],
                    // Most Japanese substitute families only offer regular
                    // and bold. Map a medium-weight heading to the latter.
                    bold: FPDFText_GetFontWeight(text.0, i) >= 500,
                    horizontal,
                });
                let id = *ids.entry(o).or_insert_with(|| {
                    objects.push(InkSource {
                        handle: o,
                        chars: Vec::new(),
                        band: 0,
                    });
                    objects.len() - 1
                });
                objects[id].chars.push(glyphs.len() - 1);
            }
            if objects.is_empty() {
                return Ok((original, None, glyphs));
            }
            let width = original.width as usize;
            let height = original.height as usize;
            let rects = glyphs
                .iter()
                .map(|g| {
                    let [l, t, r, b] = g.bounds;
                    let x = width as f32 / w;
                    let y = height as f32 / h;
                    [
                        ((l * x).floor() as usize).min(width),
                        ((t * y).floor() as usize).min(height),
                        ((r * x).ceil() as usize).min(width),
                        ((b * y).ceil() as usize).min(height),
                    ]
                })
                .collect::<Vec<_>>();
            let used = bands(&mut objects, &rects, [width, height])?;
            if used > 1 {
                let mut visible = vec![false; glyphs.len()];
                for band in [1, 2, 4, 8] {
                    if used & band == 0 {
                        continue;
                    }
                    let mut muted = MutedText(Vec::new());
                    for obj in objects.iter().filter(|obj| obj.band == band) {
                        if FPDFPageObj_SetIsActive(obj.handle, 0) != 0 {
                            muted.0.push(obj.handle)
                        }
                    }
                    let probe = self.raster_page(&page, n, edge, true)?;
                    for obj in objects.iter().filter(|obj| obj.band == band) {
                        for &idx in &obj.chars {
                            let [l, t, r, b] = rects[idx];
                            visible[idx] = (t..b).any(|y| {
                                let row = 4 * (y * width + l)..4 * (y * width + r);
                                probe.pixels[row.clone()] != original.pixels[row]
                            });
                        }
                    }
                }
                glyphs = glyphs
                    .into_iter()
                    .zip(visible)
                    .filter_map(|(g, ok)| ok.then_some(g))
                    .collect();
            }
            let mut muted = MutedText(Vec::with_capacity(objects.len()));
            for obj in objects {
                if obj.band != 0 && FPDFPageObj_SetIsActive(obj.handle, 0) != 0 {
                    muted.0.push(obj.handle);
                }
            }
            let graphics = self.raster_page(&page, n, edge, true)?;
            Ok((original, Some(graphics), glyphs))
        }
    }
}
