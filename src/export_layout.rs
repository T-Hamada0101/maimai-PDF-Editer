//! One page at a time, in screen-oriented PDF points. Pictures have integer
//! pixel edges on the same grid so adjacent pieces can be recomposed exactly.
use super::*;
use crate::pdf::{PlacedGlyph, Raster};
use anyhow::Context;
use serde::Deserialize;

type Rect = [f32; 4];
type Pixels = [usize; 4];

pub(super) struct Tile {
    pub rect: Pixels,
    pub png: Vec<u8>,
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Layers {
    Original,
    Editable,
    Facsimile,
}
pub(super) enum Ink {
    Printed,
    Editable,
    Original(Tile),
}
pub(super) struct Line {
    pub text: String,
    pub bounds: Rect,
    // First baseline origin and distance to the last glyph origin. Ink
    // bounds alone underestimate the advance of punctuation and spaces.
    pub origin: [f32; 2],
    pub advance: f32,
    pub em: f32,
    pub rgb: [u8; 3],
    pub bold: bool,
    weight_changes: Vec<usize>,
    pub ink: Ink,
    pub ocr: bool,
}
impl Line {
    pub fn spans(&self) -> impl Iterator<Item = (&str, bool)> {
        let mut start = 0;
        let mut bold = self.bold;
        self.weight_changes
            .iter()
            .copied()
            .chain(std::iter::once(self.text.len()))
            .map(move |end| {
                let span = (&self.text[start..end], bold);
                start = end;
                bold = !bold;
                span
            })
    }
}
pub(super) struct LayoutPage {
    pub number: usize,
    pub points: [f32; 2],
    pub grid: [usize; 2],
    pub background: Tile,
    pub figures: Vec<Tile>,
    pub lines: Vec<Line>,
}

#[derive(Deserialize)]
struct Recognition {
    text: String,
    bbox: Rect,
}

fn union(a: Rect, b: Rect) -> Rect {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}
fn area(r: Rect) -> f32 {
    (r[2] - r[0]).max(0.) * (r[3] - r[1]).max(0.)
}
fn overlap(a: Rect, b: Rect) -> f32 {
    area([
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ])
}
fn pixel_rect([x, y, r, b]: Rect, [sx, sy]: [f32; 2], [w, h]: [usize; 2], margin: usize) -> Pixels {
    [
        ((x * sx).floor() as usize).saturating_sub(margin).min(w),
        ((y * sy).floor() as usize).saturating_sub(margin).min(h),
        ((r * sx).ceil() as usize + margin).min(w),
        ((b * sy).ceil() as usize + margin).min(h),
    ]
}

fn merge_figures(mut boxes: Vec<Rect>) -> Vec<Rect> {
    // Joining substantially overlapping fragments keeps a masked image and
    // its foot/shadow together. A small overlap between columns is incidental.
    let mut i = 0;
    while i < boxes.len() {
        let a = boxes[i];
        if let Some(j) = (i + 1..boxes.len())
            .find(|&j| overlap(a, boxes[j]) > 0.35 * area(a).min(area(boxes[j])))
        {
            boxes[i] = union(a, boxes.remove(j));
        } else {
            i += 1
        }
    }
    boxes
}

// PDF placements often include a wide white matte, a neighboring column
// divider, or the edge of a colored heading. Find connected ink on the
// text-free sheet at roughly 1 pt per cell. Components crossing the
// placement's boundary belong to the surrounding page.
fn tighten(
    sheet: &Raster,
    bounds: Rect,
    scale: [f32; 2],
    grid: [usize; 2],
    budget: &mut usize,
) -> Result<Rect> {
    let [sx, sy] = scale;
    let step = (sx.min(sy) * 1.2).round().clamp(1., 12.) as usize;
    let [x, y, r, b] = pixel_rect(bounds, scale, grid, step * 4);
    let (w, h) = ((r - x).div_ceil(step), (b - y).div_ceil(step));
    if w < 12 || h < 12 || w * h > 2_000_000 {
        return Ok(bounds);
    }
    *budget = budget
        .checked_sub((r - x) * (b - y))
        .context("図の重なりが多すぎます。")?;
    let mut dark = vec![false; w * h];
    for py in y..b {
        for px in x..r {
            let k = (py * grid[0] + px) * 4;
            if sheet.pixels[k..k + 3].iter().any(|v| *v < 244) {
                dark[((py - y) / step) * w + (px - x) / step] = true;
            }
        }
    }
    let mut result: Option<Rect> = None;
    let mut stack = Vec::new();
    for seed in 0..dark.len() {
        if !dark[seed] {
            continue;
        }
        stack.push(seed);
        dark[seed] = false;
        let (mut left, mut top, mut right, mut bottom, mut n) = (w, h, 0, 0, 0);
        while let Some(k) = stack.pop() {
            let (cx, cy) = (k % w, k / w);
            left = left.min(cx);
            top = top.min(cy);
            right = right.max(cx + 1);
            bottom = bottom.max(cy + 1);
            n += 1;
            for dy in cy.saturating_sub(1)..=(cy + 1).min(h - 1) {
                for dx in cx.saturating_sub(1)..=(cx + 1).min(w - 1) {
                    let neighbor = dy * w + dx;
                    if dark[neighbor] {
                        dark[neighbor] = false;
                        stack.push(neighbor)
                    }
                }
            }
        }
        if n < 9 || right - left < 3 || bottom - top < 3 {
            continue;
        }
        let c = [
            (x + left * step) as f32 / sx,
            (y + top * step) as f32 / sy,
            (x + right * step) as f32 / sx,
            (y + bottom * step) as f32 / sy,
        ];
        if overlap(bounds, c) >= area(c) * 0.91 {
            result = Some(result.map_or(c, |old| union(old, c)))
        }
    }
    if let Some([l, t, r, b]) = result {
        let tight = [
            (l - 2.).max(bounds[0]),
            (t - 2.).max(bounds[1]),
            (r + 2.).min(bounds[2]),
            (b + 2.).min(bounds[3]),
        ];
        if area(tight) >= area(bounds) * 0.22 {
            return Ok(tight);
        }
    }
    Ok(bounds)
}

struct Run {
    line: Line,
    last: [f32; 2],
    last_bold: bool,
    horizontal: bool,
}
impl Run {
    fn start(g: PlacedGlyph) -> Self {
        Self {
            line: Line {
                text: g.ch.to_string(),
                bounds: g.bounds,
                origin: g.origin,
                advance: 0.,
                em: g.em,
                rgb: g.rgb,
                bold: g.bold,
                weight_changes: Vec::new(),
                ink: Ink::Printed,
                ocr: false,
            },
            last: g.origin,
            last_bold: g.bold,
            horizontal: g.horizontal,
        }
    }
    fn append(&mut self, g: &PlacedGlyph) -> bool {
        let t = &mut self.line;
        let em = t.em.min(g.em);
        let dx = g.origin[0] - self.last[0];
        let gap = g.bounds[0] - t.bounds[2];
        if t.text.ends_with(g.ch)
            && dx.abs() < em * 0.065
            && (g.origin[1] - self.last[1]).abs() < em * 0.08
        {
            return true;
        }
        if g.horizontal != self.horizontal
            || (g.em - t.em).abs() > em * 0.21
            || (g.origin[1] - self.last[1]).abs() > em * 0.15
            || t.rgb != g.rgb
            || dx < 0.
            || gap > em * 0.70
            || dx > em * 1.64
            || (!g.space_before && gap > em * 0.39 && dx > em * 1.26)
        {
            return false;
        }
        if g.space_before && gap > em * 0.1 {
            t.text.push(' ');
        }
        if self.last_bold != g.bold {
            t.weight_changes.push(t.text.len());
            self.last_bold = g.bold;
        }
        t.text.push(g.ch);
        t.bounds = union(t.bounds, g.bounds);
        t.advance = g.origin[0] - t.origin[0];
        self.last = g.origin;
        true
    }
}

fn lines(mut glyphs: Vec<PlacedGlyph>) -> Vec<Run> {
    // Adjacent objects may each contain only one character. Group by visual
    // baseline, then split on column gaps, style or direction changes.
    glyphs.sort_by(|a, b| a.origin[1].total_cmp(&b.origin[1]));
    let mut out = Vec::new();
    let mut it = glyphs.into_iter().peekable();
    while let Some(first) = it.next() {
        let y = first.origin[1];
        let tolerance = (first.em * 0.11).min(1.6);
        let mut band = vec![first];
        while it.peek().is_some_and(|g| g.origin[1] - y <= tolerance) {
            band.push(it.next().unwrap());
        }
        band.sort_by(|a, b| a.origin[0].total_cmp(&b.origin[0]));
        let mut run: Option<Run> = None;
        for g in band {
            if run.as_mut().is_some_and(|r| r.append(&g)) {
                continue;
            }
            if let Some(prev) = run.replace(Run::start(g)) {
                out.push(prev)
            }
        }
        if let Some(prev) = run {
            out.push(prev)
        }
    }
    out
}

fn positions([l, t, r, b]: Pixels, stride: usize) -> impl Iterator<Item = usize> {
    (t..b).flat_map(move |y| y * stride + l..y * stride + r)
}
fn pixels(r: Pixels) -> usize {
    r[2].saturating_sub(r[0]) * r[3].saturating_sub(r[1])
}

fn make_tile(rect: Pixels, data: Vec<u8>) -> Result<Tile> {
    let [x, y, r, b] = rect;
    let bitmap = Raster {
        width: (r - x) as i32,
        height: (b - y) as i32,
        pixels: data,
    };
    Ok(Tile {
        rect,
        png: bitmap.rgba_png()?,
    })
}

// Move the original glyph pixels, including antialiasing, into their own
// layer. Restore only those same pixels on the backing plane. A moved text
// object should never leave the original words behind.
fn lift_type(rect: Pixels, sheet: &mut Raster, clean: &Raster, layers: Layers) -> Result<Ink> {
    let mut ink = (layers == Layers::Original).then(|| Vec::with_capacity(pixels(rect) * 4));
    let mut any = false;
    for p in positions(rect, sheet.width as usize) {
        let src = &mut sheet.pixels[4 * p..4 * p + 4];
        let back = &clean.pixels[4 * p..4 * p + 4];
        if let Some(data) = ink.as_mut() {
            data.extend_from_slice(if src == back { &[0; 4] } else { src });
        }
        if src != back {
            src.copy_from_slice(back);
            any = true;
        }
    }
    Ok(match (any, ink) {
        (false, _) => Ink::Printed,
        (true, Some(bytes)) => Ink::Original(make_tile(rect, bytes)?),
        (true, None) => Ink::Editable,
    })
}

// A title bar can dip into one corner of the rectangular figure without
// touching the illustration. Keep shallow, disconnected bands that enter
// from outside on the paper. Never cut a photograph spanning the edge.
fn page_border(sheet: &Raster, [x, y, r, b]: Pixels, bottom: bool) -> Vec<bool> {
    let (w, h) = (r - x, b - y);
    let depth = (h / 8).min(80);
    if w < 20 || depth < 2 || (!bottom && y == 0) || (bottom && b >= sheet.height as usize) {
        return Vec::new();
    }
    let color = |px: usize, py: usize| {
        let i = 4 * (py * sheet.width as usize + x + px);
        sheet.pixels[i..i + 3].iter().copied().min().unwrap()
    };
    let row = |d: usize| if bottom { b - 1 - d } else { y + d };
    let outer = if bottom { b } else { y - 1 };
    let min_span = (w / 12).max(12);
    if (0..w)
        .filter(|&u| color(u, outer) < 244 && color(u, row(0)) < 255)
        .take(min_span)
        .count()
        < min_span
    {
        return Vec::new();
    }
    let mut seen = vec![false; w * depth];
    let mut keep = vec![false; w * depth];
    let mut cells = Vec::new();
    for seed in 0..w {
        if seen[seed] || color(seed, row(0)) == 255 {
            continue;
        }
        cells.clear();
        cells.push(seed);
        seen[seed] = true;
        let (mut frontier, mut outside, mut inside) = (0, 0, false);
        while frontier < cells.len() {
            let p = cells[frontier];
            frontier += 1;
            let (u, v) = (p % w, p / w);
            inside |= v + 1 == depth;
            outside += usize::from(v == 0 && color(u, outer) < 244);
            for ny in v.saturating_sub(1)..=(v + 1).min(depth - 1) {
                for nx in u.saturating_sub(1)..=(u + 1).min(w - 1) {
                    let next = ny * w + nx;
                    if !seen[next] && color(nx, row(ny)) < 255 {
                        seen[next] = true;
                        cells.push(next);
                    }
                }
            }
        }
        if !inside && outside >= min_span {
            for &p in &cells {
                keep[p] = true;
            }
        }
    }
    keep
}

// Keep the paper behind figures white. At an overlap the already lifted
// pixels become transparent on the next picture, never a duplicate.
fn lift_picture(rect: Pixels, sheet: &mut Raster) -> Result<Option<Tile>> {
    let [x, y, r, b] = rect;
    let w = r - x;
    let top = page_border(sheet, rect, false);
    let bottom = page_border(sheet, rect, true);
    let mut picture = Vec::with_capacity(pixels(rect) * 4);
    let mut any = false;
    for (i, p) in positions(rect, sheet.width as usize).enumerate() {
        let src = &mut sheet.pixels[4 * p..4 * p + 4];
        if src == [255; 4]
            || top.get(i) == Some(&true)
            || (!bottom.is_empty() && bottom.get((b - y - 1 - i / w) * w + i % w) == Some(&true))
        {
            picture.extend_from_slice(&[0; 4])
        } else {
            picture.extend_from_slice(src);
            src.fill(255);
            any = true;
        }
    }
    any.then(|| make_tile(rect, picture)).transpose()
}

#[derive(Default)]
pub(super) struct LayoutBudget {
    pixels: usize,
    bytes: usize,
    nodes: usize,
    figures: usize,
    text: usize,
    separate: usize,
    ocr: usize,
}
impl LayoutBudget {
    pub fn report(&self) -> Value {
        json!({"images":self.figures,"layout":true,"textLines":self.text,"separate":self.separate,"ocrLines":self.ocr})
    }
    pub fn extract(
        &mut self,
        doc: &Document,
        number: usize,
        dpi: u64,
        recognized: &Value,
        layers: Layers,
    ) -> Result<LayoutPage> {
        let points @ [w, h] = doc.points(number)?;
        let edge = (w.max(h) * dpi as f32 / 72.).round() as u32;
        let (mut raster, clean, mut glyphs) = doc.layout_rasters(number, edge)?;
        let grid = [raster.width as usize, raster.height as usize];
        let scale = [grid[0] as f32 / w, grid[1] as f32 / h];
        let count = grid[0] * grid[1];
        self.pixels += count;
        ensure!(
            self.pixels <= 1_500_000_000,
            "画像が多すぎます。解像度を下げるかページを分けてください。"
        );
        let boxes = if layers == Layers::Facsimile {
            Vec::new()
        } else {
            doc.figure_boxes(number)?
        };
        ensure!(boxes.len() <= 1024, "1ページの図が多すぎます。");
        let boxes = merge_figures(boxes);
        let mut placed = Vec::new();
        let mut work = 8 * count + 2_000_000;
        let mut regions = boxes.clone();
        if let Some(clean) = clean {
            for r in &mut regions {
                *r = tighten(&clean, *r, scale, grid, &mut work)?;
            }
            // Only retain glyphs that can actually be seen on this page.
            // This also rejects clipped and completely covered PDF text.
            glyphs.retain(|g| {
                let rect = pixel_rect(g.bounds, scale, grid, 0);
                work = work.saturating_sub(pixels(rect));
                work > 0
                    && positions(rect, grid[0])
                        .any(|p| raster.pixels[p * 4..p * 4 + 3] != clean.pixels[p * 4..p * 4 + 3])
            });
            ensure!(work > 0, "文字の重なりが多すぎます。");
            let runs = lines(glyphs);
            ensure!(runs.len() <= 16_384, "1ページの文字列が多すぎます。");
            for Run {
                mut line,
                horizontal,
                ..
            } in runs
            {
                let r = line.bounds;
                // Labels within the drawing's vertical span travel with the
                // artwork. Keep captions above and below it as editable text.
                let in_diagram = boxes.iter().zip(regions.iter_mut()).any(|(&b, region)| {
                    let cy = (r[1] + r[3]) * 0.5;
                    if cy >= region[1] && cy <= region[3] && overlap(r, b) > area(r) * 0.7 {
                        *region = union(*region, [r[0] - 0.8, r[1] - 0.8, r[2] + 0.8, r[3] + 0.8]);
                        true
                    } else {
                        false
                    }
                });
                if layers != Layers::Facsimile
                    && horizontal
                    && !in_diagram
                    && (2.0..=300.0).contains(&line.em)
                {
                    let rect = pixel_rect(r, scale, grid, 1);
                    work = work
                        .checked_sub(pixels(rect))
                        .context("文字の配置が複雑すぎます。")?;
                    line.ink = lift_type(rect, &mut raster, &clean, layers)?;
                    if !matches!(line.ink, Ink::Printed) {
                        self.separate += 1
                    }
                }
                placed.push(line);
            }
        }
        self.text += placed.len();
        if !recognized.is_null() {
            let extra = recognized
                .as_array()
                .context("OCR の配置情報を確認できません。")?;
            ensure!(extra.len() <= 16_384, "1ページのOCR結果が多すぎます。");
            for value in extra {
                let Recognition { text, bbox } = serde_json::from_value(value.clone())?;
                let [x, y, r, b] = bbox;
                ensure!(
                    bbox.iter().all(|v| v.is_finite())
                        && x >= 0.
                        && y >= 0.
                        && r <= w + 0.05
                        && b <= h + 0.05
                        && r > x
                        && b > y,
                    "OCR の位置がページの範囲外です。"
                );
                if !text.trim().is_empty() {
                    placed.push(Line {
                        text,
                        bounds: [x, y, r.min(w), b.min(h)],
                        origin: [x, b],
                        advance: 0.,
                        em: b - y,
                        rgb: [0; 3],
                        bold: false,
                        weight_changes: Vec::new(),
                        ink: Ink::Printed,
                        ocr: true,
                    });
                    self.ocr += 1;
                }
            }
        }
        let mut figures = Vec::new();
        for region in regions {
            let mut rect = pixel_rect(region, scale, grid, 0);
            // Capture the faint bottom of a shadow past a vector object's
            // bounding box, stopping at a gap or the next strong rule.
            let [x, _, r, b] = rect;
            if b > 0 && r > x {
                let soft_row = |i: usize| {
                    let row = &raster.pixels[4 * (grid[0] * i + x)..4 * (grid[0] * i + r)];
                    let m = row.iter().copied().min().unwrap_or(255);
                    (226..244).contains(&m)
                };
                if soft_row(b - 1) {
                    while rect[3] < (b + (scale[1] * 4.) as usize).min(grid[1]) && soft_row(rect[3])
                    {
                        rect[3] += 1;
                    }
                }
            }
            work = work
                .checked_sub(pixels(rect))
                .context("図の重なりが多すぎます。")?;
            if let Some(part) = lift_picture(rect, &mut raster)? {
                figures.push(part)
            }
        }
        let background = Tile {
            rect: [0, 0, grid[0], grid[1]],
            png: raster.rgba_png()?,
        };
        self.figures += figures.len();
        self.nodes += 1
            + figures.len()
            + placed
                .iter()
                .map(|l| 1 + l.weight_changes.len())
                .sum::<usize>();
        self.bytes += background.png.len()
            + figures.iter().map(|t| t.png.len()).sum::<usize>()
            + placed
                .iter()
                .map(|l| {
                    l.text.len()
                        + match &l.ink {
                            Ink::Original(t) => t.png.len(),
                            _ => 0,
                        }
                })
                .sum::<usize>();
        ensure!(
            self.nodes <= 200_000 && self.bytes <= 256 * 1024 * 1024,
            "データ量が多すぎます。対象ページを分けるか、解像度を下げてください。"
        );
        Ok(LayoutPage {
            number,
            points,
            grid,
            background,
            figures,
            lines: placed,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn glyph(ch: char, x: f32, y: f32) -> PlacedGlyph {
        PlacedGlyph {
            ch,
            space_before: false,
            origin: [x, y],
            bounds: [x, y - 8., x + 9., y + 1.],
            em: 10.,
            rgb: [0; 3],
            bold: false,
            horizontal: true,
        }
    }
    #[test]
    fn order_characters_and_break_at_columns() {
        let v = lines(vec![
            glyph('列', 92., 10.),
            glyph('の', 81., 10.),
            glyph('字', 10., 10.1),
            glyph('文', 0., 10.),
            glyph('文', 0.1, 10.),
            glyph('次', 1., 24.),
        ]);
        assert_eq!(
            v.iter().map(|l| l.line.text.as_str()).collect::<Vec<_>>(),
            ["文字", "の列", "次"]
        );
    }
    #[test]
    fn mixed_weight_is_one_editable_line() {
        let mut b = glyph('題', 10., 12.);
        b.bold = true;
        let runs = lines(vec![glyph('表', 0., 12.), b, glyph('。', 20., 12.)]);
        assert_eq!(runs.len(), 1);
        assert_eq!(
            runs[0].line.spans().collect::<Vec<_>>(),
            [("表", false), ("題", true), ("。", false)]
        );
    }
    #[test]
    fn moving_picture_does_not_cut_a_heading() {
        let mut sheet = Raster {
            width: 60,
            height: 80,
            pixels: vec![255; 60 * 80 * 4],
        };
        for i in positions([0, 0, 28, 11], 60).chain(positions([20, 25, 40, 48], 60)) {
            sheet.pixels[4 * i] = 0;
        }
        let tile = lift_picture([5, 9, 55, 75], &mut sheet).unwrap().unwrap();
        assert_eq!(sheet.pixels[4 * (9 * 60 + 12)], 0);
        assert_eq!(sheet.pixels[4 * (27 * 60 + 22)], 255);
        let img = image::load_from_memory(&tile.png).unwrap().into_rgba8();
        assert_eq!(img.get_pixel(7, 0)[3], 0);
        assert_eq!(img.get_pixel(17, 18)[3], 255);
    }
    #[test]
    fn fragments_merge_but_not_adjacent_columns() {
        let boxes = merge_figures(vec![
            [5., 10., 55., 100.],
            [50., 20., 105., 107.],
            [3., 69., 57., 128.],
        ]);
        assert_eq!(boxes, [[3., 10., 57., 128.], [50., 20., 105., 107.]]);
    }
}
