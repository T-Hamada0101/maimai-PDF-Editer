//! Walk the displayed page, including Form XObjects. Image editing needs the
//! individual placements in page coordinates. The inspector also reports the
//! containers, paths, text and shadings in paint order. The figure picker and
//! export share the same grouping of pixels, paths and labels.
use super::*;

unsafe extern "C" {
    fn FPDFFormObj_CountObjects(form: H) -> i32;
    fn FPDFFormObj_GetObject(form: H, index: u32) -> H;
    fn FPDFPath_CountSegments(path: H) -> i32;
    fn FPDFPath_GetPathSegment(path: H, index: i32) -> H;
    fn FPDFPageObj_GetStrokeWidth(object: H, width: *mut f32) -> i32;
    fn FPDFPageObj_HasTransparency(object: H) -> i32;
    fn FPDFPath_GetDrawMode(path: H, fill: *mut i32, stroke: *mut i32) -> i32;
    fn FPDFPageObj_GetClipPath(object: H) -> H;
    fn FPDFClipPath_CountPaths(clip: H) -> i32;
    fn FPDFClipPath_CountPathSegments(clip: H, path: i32) -> i32;
    fn FPDFClipPath_GetPathSegment(clip: H, path: i32, index: i32) -> H;
    fn FPDFPathSegment_GetPoint(segment: H, x: *mut f32, y: *mut f32) -> i32;
}

fn intersect([l, t, r, b]: BoxPt, [x, y, u, v]: BoxPt) -> Option<BoxPt> {
    let rect = [l.max(x), t.max(y), r.min(u), b.min(v)];
    (rect[2] > rect[0] && rect[3] > rect[1]).then_some(rect)
}
fn union([l, t, r, b]: BoxPt, [x, y, u, v]: BoxPt) -> BoxPt {
    [l.min(x), t.min(y), r.max(u), b.max(v)]
}
fn area([l, t, r, b]: BoxPt) -> f32 {
    (r - l) * (b - t)
}
fn grow([l, t, r, b]: BoxPt, margin: f32) -> BoxPt {
    [l - margin, t - margin, r + margin, b + margin]
}
fn transformed(matrix: Matrix, [l, t, r, b]: BoxPt) -> Option<BoxPt> {
    let mut out = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    // Nested forms can be skewed. Transform all four corners.
    for (x, y) in [(l, t), (l, b), (r, t), (r, b)] {
        let [u, v] = matrix.point(x, y);
        if !u.is_finite() || !v.is_finite() {
            return None;
        }
        out = union(out, [u, v, u, v]);
    }
    Some(out)
}

// Never send a native handle or a route supplied by the UI to PDFium.
// A page-level ID still matches the original object index. Negative IDs
// identify nested placements in this page revision, not shared XObjects.
#[derive(Serialize, Debug)]
pub struct ImagePlacement {
    pub(super) id: i32,
    // Full placement before clipping, and its visible part in page points.
    pub(super) bbox: BoxPt,
    pub(super) visible: Option<BoxPt>,
    pub(super) grouped: bool,
    #[serde(skip)]
    path: Vec<i32>,
}

impl ImagePlacement {
    /// A wrapper containing only this picture can be edited at page level.
    /// Never move or remove a form with any other objects in it.
    pub(super) fn edit_target(&self) -> Result<(i32, i32)> {
        ensure!(self.visible.is_some(), "表示範囲外の画像は編集できません。");
        ensure!(
            !self.grouped,
            "グループ内の画像はコピーと OCR のみ可能です。"
        );
        Ok((self.path[0], if self.path.len() == 1 { 3 } else { 5 }))
    }

    /// This method is used only on a private copy of the document. Keep
    /// ancestor forms active (their clip, mask and transform must survive).
    pub(super) fn isolate(&self, page: H) -> Result<H> {
        let mut parent = page;
        for (level, &index) in self.path.iter().enumerate() {
            let count = object_count(parent, level);
            ensure!(
                (1..=100_000).contains(&count) && (0..count).contains(&index),
                "画像の位置が変わりました。"
            );
            let selected = object(parent, level, index)?;
            let kind = if level + 1 == self.path.len() { 3 } else { 5 };
            ensure!(
                unsafe { FPDFPageObj_GetType(selected) } == kind,
                "選択した画像が変わりました。"
            );
            for i in 0..count {
                if i != index {
                    let other = object(parent, level, i)?;
                    unsafe {
                        ok(FPDFPageObj_SetIsActive(other, 0))?;
                    }
                }
            }
            parent = selected;
        }
        Ok(parent)
    }
}

fn object_count(parent: H, depth: usize) -> i32 {
    unsafe {
        if depth == 0 {
            FPDFPage_CountObjects(parent)
        } else {
            FPDFFormObj_CountObjects(parent)
        }
    }
}
fn object(parent: H, depth: usize, index: i32) -> Result<H> {
    unsafe {
        valid(if depth == 0 {
            FPDFPage_GetObject(parent, index)
        } else {
            FPDFFormObj_GetObject(parent, index as u32)
        })
    }
}

// Read-only. Entries describe placements (including repeated Forms), never
// object IDs accepted by the PDF editing API.
#[derive(Debug, Serialize)]
pub struct PageObject {
    kind: &'static str,
    depth: usize,
    bbox: BoxPt,
    visible: Option<BoxPt>,
    hidden: bool,
}

struct Scan {
    page: BoxPt,
    remaining: i32,
    clip_points: i32,
    path: Vec<i32>,
}
enum Target<'a> {
    Images(&'a mut Vec<ImagePlacement>),
    Figures(&'a mut Figures),
    Objects(&'a mut dyn FnMut(PageObject)),
}
#[derive(Default)]
struct Figures {
    bounds: BoxPt,
    parts: Vec<Part>,
    labels: Vec<BoxPt>,
    masks: Vec<Part>,
    mask_checks: usize,
    last_panel: Option<(BoxPt, i32)>,
    path_points: i32,
}
#[derive(Clone, Copy, Debug)]
struct Part {
    rect: BoxPt,
    photo: bool,
    paths: usize,
    detail: bool,
}

// Clip paths are already in the object's parent coordinate system. A curve's
// control points give a conservative box; PDFium performs the exact clipping.
impl Scan {
    fn clipped(&mut self, obj: H, matrix: Matrix, mut rect: BoxPt) -> Option<BoxPt> {
        unsafe {
            let clip = FPDFPageObj_GetClipPath(obj);
            if clip.is_null() {
                return Some(rect);
            }
            let count = FPDFClipPath_CountPaths(clip);
            for i in 0..count.min(32) {
                let n = FPDFClipPath_CountPathSegments(clip, i);
                if n <= 0 || n > self.clip_points {
                    break;
                }
                self.clip_points -= n;
                let mut clip_box = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
                let mut valid = true;
                for k in 0..n {
                    let seg = FPDFClipPath_GetPathSegment(clip, i, k);
                    let (mut x, mut y) = (0., 0.);
                    if seg.is_null() || FPDFPathSegment_GetPoint(seg, &mut x, &mut y) == 0 {
                        valid = false;
                        break;
                    }
                    let [u, v] = matrix.point(x, y);
                    if !u.is_finite() || !v.is_finite() {
                        valid = false;
                        break;
                    }
                    clip_box = union(clip_box, [u, v, u, v]);
                }
                if valid {
                    rect = intersect(rect, clip_box)?
                }
            }
        }
        Some(rect)
    }

    fn walk(page: H, width: f32, height: f32, output: &mut Target<'_>) -> Result<()> {
        let matrix = Matrix::from_page(page, width, height)?.inv();
        let bounds = [0., 0., width, height];
        Self {
            page: bounds,
            remaining: 100_000,
            clip_points: 150_000,
            path: Vec::new(),
        }
        .visit(page, matrix, Some(bounds), false, output)
    }

    fn visit(
        &mut self,
        parent: H,
        matrix: Matrix,
        crop: Option<BoxPt>,
        grouped: bool,
        output: &mut Target<'_>,
    ) -> Result<()> {
        // Page, form, object and clip handles are borrowed only during this walk.
        let depth = self.path.len();
        let count = object_count(parent, depth);
        ensure!(
            (0..=self.remaining).contains(&count) && depth <= 16,
            "このページのオブジェクト構造が複雑すぎます。"
        );
        self.remaining -= count;
        let grouped = grouped || (depth > 0 && count != 1);
        for i in 0..count {
            let obj = object(parent, depth, i)?;
            let kind = unsafe { FPDFPageObj_GetType(obj) };
            let inspect = matches!(output, Target::Objects(_));
            if !(1..=5).contains(&kind)
                || (matches!(output, Target::Images(_)) && !matches!(kind, 3 | 5))
                || (kind == 4 && !inspect)
            {
                continue;
            }
            let hidden =
                kind == 1 && matches!(unsafe { FPDFTextObj_GetTextRenderMode(obj) }, 3 | 7);
            if hidden && !inspect {
                continue;
            }
            // Images map a unit square into the parent. Compose *before*
            // taking the axis-aligned bounds so nested rotations can cancel.
            let mut local = Matrix::default();
            if matches!(kind, 3 | 5) && unsafe { FPDFPageObj_GetMatrix(obj, &mut local) } == 0 {
                continue;
            }
            let raw = if kind == 3 {
                transformed(local.then(matrix), [0., 0., 1., 1.])
            } else {
                bounds(obj).ok().and_then(|bb| transformed(matrix, bb))
            };
            let Some(raw) = raw else { continue };
            // A zero-width stroked hairline is still visible. Retain its
            // exact bounds in the inspector and give it a small hit area.
            let hit = if inspect && kind == 2 && area(raw) == 0. {
                grow(raw, 0.25)
            } else {
                raw
            };
            let visible = crop
                .filter(|_| !hidden)
                .and_then(|c| intersect(c, hit))
                .and_then(|r| self.clipped(obj, matrix, r));
            if let Target::Objects(visit) = output {
                visit(PageObject {
                    kind: ["", "text", "path", "image", "shading", "form"][kind as usize],
                    depth,
                    bbox: raw,
                    visible,
                    hidden,
                });
            }
            // Imposed spreads often draw the same photo on both halves.
            // Keep its original placement for inspection, even if a parent
            // clip completely hides this instance. Never copy hidden pixels.
            if visible.is_none()
                && !inspect
                && (matches!(output, Target::Figures(_)) || intersect(self.page, raw).is_none())
            {
                continue;
            }
            if kind == 5 {
                self.path.push(i);
                self.visit(obj, local.then(matrix), visible, grouped, output)?;
                self.path.pop();
            } else {
                match output {
                    Target::Images(images) => {
                        ensure!(
                            images.len() < 4096,
                            "1 ページの画像数が上限を超えています。"
                        );
                        let id = if depth == 0 {
                            i
                        } else {
                            -(images.len() as i32) - 1
                        };
                        let mut path = self.path.clone();
                        path.push(i);
                        images.push(ImagePlacement {
                            id,
                            bbox: raw,
                            visible,
                            grouped,
                            path,
                        });
                    }
                    Target::Figures(figures) => {
                        if let Some(rect) = visible {
                            figures.add(obj, kind, matrix, rect)?;
                        }
                    }
                    Target::Objects(_) => {}
                }
            }
        }
        Ok(())
    }
}

impl Figures {
    // GetBounds can extend a thin join hundreds of points beyond the
    // actual lines. Cap such outliers at the hull of the transformed
    // control points plus a stroke allowance, for grouping only.
    fn stroke_bounds(&mut self, obj: H, parent: Matrix, n: i32, rect: BoxPt) -> Option<BoxPt> {
        if n <= 0 || n > self.path_points {
            return None;
        }
        self.path_points -= n;
        let mut matrix = Matrix::default();
        let mut stroke = 0.;
        // All segments are borrowed from the current page object.
        unsafe {
            if FPDFPageObj_GetMatrix(obj, &mut matrix) == 0
                || FPDFPageObj_GetStrokeWidth(obj, &mut stroke) == 0
            {
                return None;
            }
            let m = matrix.then(parent);
            let scale = m.a.hypot(m.b).max(m.c.hypot(m.d));
            let margin = (stroke * scale).max(1.);
            let mut hull = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            for k in 0..n {
                let segment = FPDFPath_GetPathSegment(obj, k);
                let (mut x, mut y) = (0., 0.);
                if segment.is_null() || FPDFPathSegment_GetPoint(segment, &mut x, &mut y) == 0 {
                    return None;
                }
                let [x, y] = m.point(x, y);
                if !x.is_finite() || !y.is_finite() {
                    return None;
                }
                hull = union(hull, [x, y, x, y]);
            }
            intersect(rect, grow(hull, margin))
        }
    }

    // Outlined text is commonly one path per glyph, in reading order.
    // Reassemble short labels separately so they cannot seed a "photo".
    fn label(&mut self, rect: BoxPt) {
        let [x, y, u, v] = rect;
        if let Some(prev) = self.labels.last_mut() {
            let [l, t, r, b] = *prev;
            if (x - r).abs() <= 3. && ((y + v) - (t + b)).abs() < 5. && u > r && x >= l {
                *prev = union(*prev, rect);
                return;
            }
        }
        if self.labels.len() < 8000 {
            self.labels.push(rect)
        }
    }

    fn add(&mut self, obj: H, kind: i32, parent: Matrix, rect: BoxPt) -> Result<()> {
        let previous_panel = self.last_panel.take();
        let width = rect[2] - rect[0];
        let height = rect[3] - rect[1];
        let small = width.min(height);
        let large = width.max(height);
        if (kind == 1 || kind == 2)
            && (1.0..=16.).contains(&height)
            && (0.8..=105.).contains(&width)
        {
            self.label(rect);
        }
        if kind == 1 {
            return Ok(());
        }
        if kind == 3 {
            // Skip page-sized scans/backgrounds, spacers and pixel
            // masks. The full-page option is explicit in the UI.
            if small >= 4. && area(rect) >= 72. && area(rect) < area(self.bounds) * 0.88 {
                let photo = Part {
                    rect,
                    photo: true,
                    paths: 0,
                    detail: false,
                };
                if unsafe { FPDFPageObj_HasTransparency(obj) } != 0 {
                    self.masks.push(photo);
                } else {
                    self.parts.push(photo);
                }
            }
        } else {
            // Text outlines are often one small filled path per glyph.
            // Discard these, horizontal bands, frames and table rules
            // before clustering nearby pieces of a line drawing.
            if large < 10.
                || small < 3.
                || large > small * 8.
                || width > self.bounds[2] * 0.79
                || height > self.bounds[3] * 0.82
            {
                return Ok(());
            }
            let (mut fill, mut stroke) = (0, 0);
            if unsafe { FPDFPath_GetDrawMode(obj, &mut fill, &mut stroke) } == 0 {
                return Ok(());
            }
            let segments = unsafe { FPDFPath_CountSegments(obj) };
            // Publishers often draw the rim of a numbered badge as one more
            // stroke immediately after the fill. Do not let it bridge figures.
            if stroke != 0
                && let Some((face, count)) = previous_panel
                && count == segments
                && face.iter().zip(rect).all(|(v, w)| (v - w).abs() <= 3.)
            {
                return Ok(());
            }
            if fill != 0 && stroke == 0 {
                let (mut r, mut g, mut b, mut a) = (0, 0, 0, 0);
                if unsafe { FPDFPageObj_GetFillColor(obj, &mut r, &mut g, &mut b, &mut a) } != 0 {
                    // A masked bitmap immediately behind an inset, opaque
                    // disk or rounded panel is usually its soft shadow.
                    let n = self.masks.len();
                    if a >= 250
                        && (5..=20).contains(&segments)
                        && small >= 10.
                        && n <= self.mask_checks
                    {
                        self.mask_checks -= n;
                        self.masks.retain(|p| !shadow_under(p.rect, rect));
                        if self.masks.len() < n {
                            self.last_panel = Some((rect, segments));
                            return Ok(());
                        }
                    }
                    // Very pale fills often form a feathered shadow far
                    // beyond the visible figure. Keep them in the rendering.
                    if r.min(g).min(b) >= 236 || a == 0 {
                        return Ok(());
                    }
                }
            }
            if segments < 3
                || (segments <= 5 && large > self.bounds[2] * 0.50)
                || (segments <= 5
                    && stroke == 0
                    && width > self.bounds[2] * 0.35
                    && width > height * 2.)
                || (stroke == 0 && (fill == 0 || small < 32.))
            {
                return Ok(());
            }
            let rect = if stroke != 0 {
                self.stroke_bounds(obj, parent, segments, rect)
                    .unwrap_or(rect)
            } else {
                rect
            };
            let detail = segments >= 30 && (rect[2] - rect[0]).min(rect[3] - rect[1]) >= 32.;
            self.parts.push(Part {
                rect,
                photo: false,
                paths: 1,
                detail,
            });
        }
        ensure!(
            self.parts.len() + self.masks.len() <= 12000,
            "図の要素が多すぎます。「ページ全体」を選択してください。"
        );
        Ok(())
    }
}

fn shadow_under([l, t, r, b]: BoxPt, [x, y, u, v]: BoxPt) -> bool {
    // Require a border on every side, similar insets and a common center.
    // A transparent photo beside a label must remain a separate candidate.
    let margins = [x - l, y - t, r - u, b - v];
    let lo = margins.iter().copied().fold(f32::MAX, f32::min);
    let hi = margins.iter().copied().fold(f32::MIN, f32::max);
    lo >= 0.5 && hi <= 20. && hi - lo <= 4. && (u - x).min(v - y) >= (r - l).min(b - t) * 0.45
}

// A photo and its mask may be represented by several overlapping objects.
// Keep adjacent, distinct photographs separate. Allow a small gap between
// the strokes of diagrams because the PDF bounds omit the pen width.
fn connected(a: Part, b: Part) -> bool {
    let (x, y) = (a.rect, b.rect);
    if a.photo && b.photo {
        return intersect(x, y).is_some_and(|v| area(v) > area(x).min(area(y)) * 0.73);
    }
    if a.photo || b.photo {
        return intersect(x, y).is_some_and(|v| area(v) > area(x).min(area(y)) * 0.5);
    }
    intersect(grow(x, 2.5), y).is_some()
}
fn include_labels(rect: BoxPt, labels: &[BoxPt]) -> BoxPt {
    let [l, t, r, b] = rect;
    let mut out = rect;
    for _ in 0..2 {
        for &label in labels {
            let [x, y, u, v] = label;
            let mid = (v + y) * 0.5;
            if u - x > 96. || mid < t || mid > b {
                continue;
            }
            // A paragraph ending at the upper/lower corner of a drawing
            // is not a dimension label. Do not grow into its next line.
            if (mid - t).min(b - mid) < (b - t) * 0.15 && u - x > 16. && (u < l + 2. || x > r - 2.)
            {
                continue;
            }
            let extended = union(label, out);
            if intersect(grow(out, 2.), label).is_some()
                && extended[2] - extended[0] < (r - l) * 1.9
                && extended[3] - extended[1] < (b - t) * 1.25
            {
                out = extended;
            }
        }
    }
    out
}
fn groups(mut parts: Vec<Part>, bounds: BoxPt, labels: &[BoxPt]) -> Result<Vec<BoxPt>> {
    parts.sort_unstable_by(|a, b| area(b.rect).total_cmp(&area(a.rect)));
    let mut groups: Vec<Part> = Vec::new();
    for mut part in parts {
        let mut i = 0;
        while i < groups.len() {
            if !connected(part, groups[i]) {
                i += 1;
                continue;
            }
            let other = groups.swap_remove(i);
            let original = part.rect;
            part.rect = union(part.rect, other.rect);
            part.paths += other.paths;
            part.photo |= other.photo;
            part.detail |= other.detail;
            // A line can connect the far corner of a callout to the drawing.
            // Recheck earlier neighbors once the merged rectangle expands.
            if part.rect != original {
                i = 0
            }
        }
        groups.push(part);
        ensure!(
            groups.len() <= 1500,
            "図が多すぎます。「ページ全体」を選択してください。"
        );
    }
    let mut boxes = Vec::new();
    for part in groups {
        let [l, t, r, b] = part.rect;
        let w = r - l;
        let h = b - t;
        if area(part.rect) > area(bounds) * 0.88 {
            continue;
        }
        if !part.photo
            && (!(part.detail || part.paths >= 3)
                || w.min(h) < 26.
                || w.max(h) < 42.
                || w.max(h) > w.min(h) * 5.)
        {
            continue;
        }
        let mut rect = part.rect;
        if !part.photo && part.paths >= 3 {
            rect = include_labels(rect, labels)
        }
        let margin = if part.paths > 0 { 1.0 } else { 0. };
        if let Some(rect) = intersect(bounds, grow(rect, margin)) {
            boxes.push(rect)
        }
    }
    reading_order(&mut boxes);
    ensure!(
        boxes.len() <= 256,
        "画像が多すぎます。「ページ全体」を選択してください。"
    );
    Ok(boxes)
}

// Adjacent photos often differ in top position by a point or two. Form
// rows first, then order within each row. A fuzzy comparison inside a
// single sort would not be transitive.
fn reading_order(boxes: &mut [BoxPt]) {
    boxes.sort_by(|a, b| a[1].total_cmp(&b[1]).then(a[0].total_cmp(&b[0])));
    let mut start = 0;
    while start < boxes.len() {
        let [_, top, _, bottom] = boxes[start];
        let band = ((bottom - top) * 0.15).clamp(3., 14.);
        let mut end = start + 1;
        while end < boxes.len() && boxes[end][1] - top <= band {
            end += 1
        }
        boxes[start..end].sort_by(|a, b| a[0].total_cmp(&b[0]));
        start = end;
    }
}

pub(super) fn placements(page: H, [w, h]: [f32; 2]) -> Result<Vec<ImagePlacement>> {
    let mut images = Vec::new();
    Scan::walk(page, w, h, &mut Target::Images(&mut images))?;
    // Match the reference editor's reading order. When positions are
    // identical, put the visible placement first.
    images.sort_by(|a, b| {
        a.bbox[1]
            .total_cmp(&b.bbox[1])
            .then(a.bbox[0].total_cmp(&b.bbox[0]))
            .then(a.visible.is_none().cmp(&b.visible.is_none()))
    });
    Ok(images)
}

pub(super) fn find_image(page: H, size: [f32; 2], id: i32) -> Result<ImagePlacement> {
    placements(page, size)?
        .into_iter()
        .find(|image| image.id == id)
        .context("選択した画像が見つかりません。")
}

impl Document {
    fn visit_objects(&self, number: usize, mut visit: impl FnMut(PageObject)) -> Result<()> {
        ensure!(
            self.extract && !self.protected,
            "この PDF のオブジェクトは選択できません。"
        );
        let [w, h] = self.points(number)?;
        let page = self.nth(number)?;
        Scan::walk(page.0.as_ptr(), w, h, &mut Target::Objects(&mut visit))
    }

    // The inactive inspector only needs its default (visible) count.
    // Use the same clipping and permission checks without storing or
    // sending thousands of page objects to the WebView for a badge.
    pub fn visible_object_count(&self, number: usize) -> Result<usize> {
        let mut count = 0;
        self.visit_objects(number, |obj| count += usize::from(obj.visible.is_some()))?;
        Ok(count)
    }

    pub fn object_boxes(&self, number: usize) -> Result<Vec<PageObject>> {
        let mut objects = Vec::new();
        self.visit_objects(number, |obj| objects.push(obj))?;
        Ok(objects)
    }

    pub fn image_boxes(&self, number: usize) -> Result<Vec<ImagePlacement>> {
        ensure!(
            (self.extract && !self.protected) || (self.print_only() && self.rights.content),
            "この PDF の画像は選択できません。"
        );
        let page = self.nth(number)?;
        placements(page.0.as_ptr(), self.points(number)?)
    }

    pub fn figure_boxes(&self, number: usize) -> Result<Vec<BoxPt>> {
        ensure!(
            self.extract && !self.protected,
            "この PDF の画像は抽出できません。"
        );
        let [w, h] = self.points(number)?;
        let page = self.nth(number)?;
        let bounds = [0., 0., w, h];
        let mut figures = Figures {
            bounds,
            mask_checks: 500_000,
            path_points: 250_000,
            ..Default::default()
        };
        Scan::walk(page.0.as_ptr(), w, h, &mut Target::Figures(&mut figures))?;
        figures.parts.append(&mut figures.masks);
        groups(figures.parts, bounds, &figures.labels)
    }
}

#[cfg(test)]
#[path = "image_bounds_tests.rs"]
mod image_bounds_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aligned_figures_follow_horizontal_reading_order() {
        let header = [226., 298., 281., 314.];
        let left = [74., 468., 246., 601.];
        let right = [289., 466., 436., 646.];
        let last = [32., 677., 89., 719.];
        let mut boxes = [right, last, left, header];
        reading_order(&mut boxes);
        assert_eq!(boxes, [header, left, right, last]);
    }
    #[test]
    fn photos_masks_and_drawings_group_by_position() {
        let photo = |rect| Part {
            rect,
            photo: true,
            paths: 0,
            detail: false,
        };
        let path = |rect| Part {
            rect,
            photo: false,
            paths: 1,
            detail: false,
        };
        let parts = vec![
            photo([11., 12., 80., 70.]),
            photo([10., 10., 80., 70.]),
            photo([81., 10., 201., 70.]),
            path([20., 90., 66., 126.]),
            path([65., 100., 90., 136.]),
            path([40., 126., 105., 145.]),
            path([200., 220., 310., 270.]),
        ];
        assert_eq!(
            groups(parts, [0., 0., 550., 760.], &[]).unwrap(),
            vec![
                [10., 10., 80., 70.],
                [81., 10., 201., 70.],
                [19., 89., 106., 146.]
            ]
        );
    }
    #[test]
    fn diagram_preserves_nearby_labels_without_taking_a_paragraph() {
        assert_eq!(
            include_labels(
                [123., 636., 185., 716.],
                &[
                    [74., 696., 127., 705.],
                    [74., 686., 101., 694.],
                    [127., 708., 133., 719.],
                    [40., 630., 222., 641.],
                    [110., 615., 150., 624.]
                ]
            ),
            [74., 636., 185., 719.]
        );
    }
    #[test]
    fn a_caption_grazing_the_corner_does_not_grow_the_drawing() {
        let body = [140., 440., 196., 536.];
        assert_eq!(
            include_labels(body, &[[106., 520., 141., 527.], [97., 511., 130., 518.]]),
            body
        );
        assert!(shadow_under([10., 20., 55., 65.], [19., 29., 46., 56.]));
        assert!(!shadow_under([10., 20., 55., 65.], [19., 29., 55., 56.]));
        assert!(!shadow_under([10., 20., 55., 65.], [19., 26., 52., 50.]));
    }
    #[test]
    fn form_skew_includes_all_corners() {
        let t = Matrix {
            a: 1.,
            b: 0.,
            c: -1.,
            d: 1.,
            e: 5.,
            f: 10.,
        };
        assert_eq!(
            transformed(t, [0., 0., 40., 20.]),
            Some([-15., 10., 45., 30.])
        );
    }
}
