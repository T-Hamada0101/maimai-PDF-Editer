//! Manual OCR reads the rendered page, including images and vector outlines.
//! Detect already searchable parts in page coordinates, not by matching the
//! recognized spelling. Another occurrence elsewhere on the page is distinct.
use super::{Document, Line, PageResult, bounding};
use serde::Serialize;
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;

type Rect = [f32; 4];

#[derive(Serialize)]
struct Row {
    text: String,
    bbox: Rect,
    angle: i32,
    confidence: f32,
    existing: bool,
    continuation: bool,
}

impl PageResult {
    // Only the matched snippets and their page-space rectangles go to the
    // WebView. The search never creates a draft, runs OCR or writes to PDF.
    pub(super) fn find(&self, doc: &Document, page: usize, term: &str) -> anyhow::Result<Value> {
        self.matches(page, term, || doc.searchable_areas(page))
    }
    fn matches(
        &self,
        page: usize,
        term: &str,
        coverage: impl FnOnce() -> anyhow::Result<Vec<Rect>>,
    ) -> anyhow::Result<Value> {
        let key = normalized(term);
        if key.is_empty() {
            return Ok(json!([]));
        }
        let mut text = String::new();
        let mut original = String::new();
        let mut offsets = Vec::new();
        for (i, line) in self.lines.iter().enumerate() {
            if i > 0 {
                original.push(' ');
            }
            let mut rest = line.text.as_str();
            for (j, word) in line.words.iter().enumerate() {
                if let Some((gap, next)) = rest.split_once(&word.text) {
                    if !gap.is_empty() && gap.trim().is_empty() {
                        original.push(' ');
                    }
                    rest = next;
                }
                let left = original.len();
                original.push_str(&word.text);
                let start = text.len();
                text.push_str(&normalized(&word.text));
                if text.len() > start {
                    offsets.push((start, i, j, left, original.len()));
                }
            }
        }
        if !text.contains(&key) {
            return Ok(json!([]));
        }
        let areas = coverage()?;
        let mut hits = Vec::new();
        let mut previous = None;
        let mut ranges = Vec::new();
        for (start, _) in text.match_indices(&key) {
            let end = start + key.len();
            let (_, first, from, left, _) = offsets[offsets.partition_point(|p| p.0 <= start) - 1];
            let (_, last, to, _, right) = offsets[offsets.partition_point(|p| p.0 < end) - 1];
            let mut boxes = Vec::new();
            let mut extra = false;
            for (i, line) in self.lines.iter().enumerate().take(last + 1).skip(first) {
                let a = if i == first { from } else { 0 };
                let b = if i == last { to + 1 } else { line.words.len() };
                if b <= a {
                    continue;
                }
                let part = &line.words[a..b];
                let vertical = line.angle.rem_euclid(180) == 90;
                if previous != Some(i) {
                    ranges = spans(line.bbox, vertical, &areas);
                    previous = Some(i);
                }
                extra |= part
                    .iter()
                    .any(|w| !present(axes(bounding(std::slice::from_ref(w)), vertical), &ranges));
                boxes.push(bounding(part));
            }
            if !extra {
                continue;
            }
            let before = original[..left]
                .char_indices()
                .rev()
                .nth(10)
                .map_or(0, |p| p.0);
            let after = original[right..]
                .char_indices()
                .nth(15)
                .map_or(original.len(), |p| right + p.0);
            hits.push(
                json!({"page":page,"ocr":true,"boxes":boxes,"display":&original[before..after]}),
            );
            if hits.len() == 1000 {
                break;
            }
        }
        Ok(Value::Array(hits))
    }

    fn review_inner(&self, areas: &[Rect], region: Option<Rect>) -> Vec<Row> {
        let mut out = Vec::with_capacity(self.lines.len());
        for line in &self.lines {
            review_line(&mut out, line, areas, region);
        }
        out
    }

    pub(super) fn screen_rows(&self, region: Option<Rect>) -> anyhow::Result<Value> {
        // Never inspect the native text layer or serialize Row for protected PDFs.
        let labels = super::preview::Labels::new()?;
        let mut lines = Vec::new();
        let mut bytes = 0;
        for row in self.review_inner(&[], region) {
            let preview = labels.draw(&row.text)?;
            bytes += preview.len();
            anyhow::ensure!(
                bytes <= 32 * 1024 * 1024,
                "認識結果が大きすぎます。範囲を絞ってください。"
            );
            lines.push(json!({
                "preview": preview, "bbox": row.bbox,
                "angle": row.angle, "confidence": row.confidence
            }));
        }
        Ok(json!({
            "displayOnly": true, "ms": self.ms, "model": self.model,
            "angle": self.angle, "lines": lines
        }))
    }

    pub fn review(&self, doc: &Document, page: usize, region: Option<Rect>) -> Value {
        // If a malformed text layer cannot be inspected, recognition must
        // still be available for review and copying, but do not add duplicates.
        // Re-evaluate native coverage even on a cache hit: a transparent
        // overlay can change searchable text without changing a single pixel.
        let regions = doc.searchable_areas(page);
        let warning = regions.as_ref().err().map(|e| e.to_string());
        let areas = regions.unwrap_or_default();
        json!({
            "ms": self.ms, "model": self.model,
            "angle": self.angle, "lines": self.review_inner(&areas, region),
            "coverageError": warning
        })
    }
}

fn normalized(s: &str) -> String {
    s.nfkc()
        .flat_map(char::to_lowercase)
        .filter(|c| !c.is_whitespace())
        .collect()
}

// Put the writing direction on the first axis. Both PDFium and OCR already
// account for page rotation and cropping; no device coordinates are used here.
fn axes([l, t, r, b]: Rect, vertical: bool) -> Rect {
    if vertical { [t, l, b, r] } else { [l, t, r, b] }
}

fn spans(line: Rect, vertical: bool, areas: &[Rect]) -> Vec<(f32, f32)> {
    let [x, y, r, b] = axes(line, vertical);
    let h = b - y;
    let mut spans = Vec::new();
    for &rect in areas {
        let [l, t, u, v] = axes(rect, vertical);
        if u <= x
            || l >= r
            || t >= b
            || v <= y
            || u <= l
            || v <= t
            || !rect.iter().all(|v| v.is_finite())
        {
            continue;
        }
        // A box touching an adjacent row is not evidence for this row.
        let cross = b.min(v) - y.max(t);
        if cross < 0.54 * h.min(v - t) || v - t > h * 3.0 {
            continue;
        }
        spans.push((l, u));
    }
    spans.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for (l, r) in spans {
        // Bridge small gaps between individual glyphs, not a separate image
        // beside a native heading on the same baseline.
        if let Some(last) = merged.last_mut()
            && l <= last.1 + h * 0.32
        {
            last.1 = last.1.max(r);
        } else {
            merged.push((l, r));
        }
    }
    merged
}

fn present([x, y, r, b]: Rect, spans: &[(f32, f32)]) -> bool {
    if r <= x || b <= y {
        return false;
    }
    let start = spans.partition_point(|&(_, end)| end <= x);
    // A Latin/numeric OCR word may cover several disjoint narrow glyphs
    // (e.g. "10"). The intervals are disjoint, so their union counts once.
    let mut occupied = 0.;
    for &(l, u) in &spans[start..] {
        if l >= r {
            break;
        }
        let overlap = r.min(u) - x.max(l);
        occupied += overlap;
        if occupied >= (r - x) * 0.45
            || ((r - x) <= (b - y) * 1.45
                && overlap >= (u - l) * 0.75
                && ((l + u) - (x + r)).abs() < (r - x) * 0.7)
        {
            return true;
        }
    }
    false
}

fn review_line(out: &mut Vec<Row>, line: &Line, areas: &[Rect], region: Option<Rect>) {
    let words = &line.words;
    if let Some([l, t, r, b]) = region {
        let [x, y, u, v] = line.bbox;
        if r <= x || l >= u || t >= v || b <= y {
            return;
        }
    }
    let vertical = line.angle.rem_euclid(180) == 90;
    let ranges = spans(line.bbox, vertical, areas);
    // Slice the original page result at word boundaries. A later selection,
    // overlapping rectangle or full-page export all share one recognition.
    let classify = |i: usize| {
        let rect = bounding(&words[i..=i]);
        let inside = region.is_none_or(|[l, t, r, b]| {
            let x = (rect[0] + rect[2]) * 0.5;
            let y = (rect[1] + rect[3]) * 0.5;
            (l..r).contains(&x) && (t..b).contains(&y)
        });
        (
            inside,
            !ranges.is_empty() && present(axes(rect, vertical), &ranges),
        )
    };
    let mut start = 0;
    let mut offset = 0;
    let mut continuation = false;
    while start < words.len() {
        let (inside, existing) = classify(start);
        let mut end = start + 1;
        if ranges.is_empty() && region.is_none() {
            end = words.len()
        }
        while end < words.len() && classify(end) == (inside, existing) {
            end += 1
        }
        // Preserve the recognizer's original line spacing. Only split a row
        // when a native label and new image text share a detected line.
        let whole = start == 0 && end == words.len();
        let part = &words[start..end];
        let text = if whole {
            line.text.clone()
        } else {
            let mut text = String::new();
            for w in part {
                let rest = &line.text[offset..];
                if let Some(i) = rest.find(&w.text)
                    && rest[..i].trim().is_empty()
                {
                    text.push_str(&rest[..i]);
                    offset += i + w.text.len();
                }
                text.push_str(&w.text);
            }
            text
        };
        if inside && !text.trim().is_empty() {
            out.push(Row {
                text: if continuation {
                    text
                } else {
                    text.trim_start().to_owned()
                },
                existing,
                continuation,
                angle: line.angle,
                bbox: if whole { line.bbox } else { bounding(part) },
                confidence: if !whole && region.is_some() {
                    part.iter().map(|w| w.confidence).sum::<f32>() / part.len() as f32
                } else {
                    line.confidence
                },
            });
        }
        continuation = inside;
        start = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::Word;

    fn test_rows(areas: &[Rect], angle: i32) -> Vec<Row> {
        selected_rows(areas, angle, None)
    }
    fn selected_rows(areas: &[Rect], angle: i32, region: Option<Rect>) -> Vec<Row> {
        let mut rows = vec![];
        review_line(&mut rows, &sample_line(angle), areas, region);
        rows
    }
    fn sample_line(angle: i32) -> Line {
        let vertical = angle % 180 != 0;
        let words: Vec<Word> = ["注", "意", "注", "意"]
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                let x = if i < 2 {
                    i as f32 * 10.
                } else {
                    i as f32 * 10. + 15.
                };
                let [l, t, r, b] = axes([x, 35., x + 10., 45.], vertical);
                Word {
                    text: s.into(),
                    confidence: 0.9,
                    quad: [[l, t], [r, t], [r, b], [l, b]],
                }
            })
            .collect();
        Line {
            text: "注意 注意".into(),
            bbox: bounding(&words),
            words,
            angle,
            block: 0,
            confidence: 0.9,
        }
    }

    fn sample_page() -> PageResult {
        PageResult {
            model: crate::ocr::Model::Standard,
            width: 100.,
            height: 100.,
            engine: "test".into(),
            ms: 1.,
            lines: vec![sample_line(0)],
            angle: 0,
        }
    }
    #[test]
    fn search_keeps_only_new_locations_and_avoids_unneeded_coverage() {
        let page = sample_page();
        let hits = page
            .matches(4, "注 意", || Ok(vec![[0., 35., 20., 45.]]))
            .unwrap();
        assert_eq!(hits.as_array().unwrap().len(), 1);
        assert_eq!(hits[0]["page"], 4);
        assert_eq!(hits[0]["boxes"], json!([[35., 35., 55., 45.]]));
        assert_eq!(hits[0]["display"], "注意 注意");
        for input in ["未検出", "　  "] {
            assert_eq!(
                page.matches(4, input, || panic!("no match should open the text layer"))
                    .unwrap(),
                json!([])
            );
        }
        assert_eq!(
            page.matches(4, "注意", || Ok(vec![[0., 35., 55., 45.]]))
                .unwrap(),
            json!([])
        );
    }
    #[test]
    fn search_preserves_source_case_and_marks_across_lines() {
        let mut page = sample_page();
        let mut next = sample_line(90);
        for (word, s) in next.words.iter_mut().zip(["B", "A", "L", "１"]) {
            word.text = s.into();
        }
        next.text = "BAL１".into();
        page.lines.push(next);
        let hits = page.matches(3, "意　ｂaＬ 1", || Ok(vec![])).unwrap();
        assert_eq!(hits.as_array().unwrap().len(), 1);
        assert_eq!(hits[0]["display"], "注意 注意 BAL１");
        assert_eq!(
            hits[0]["boxes"],
            json!([[45., 35., 55., 45.], [35., 0., 45., 55.]])
        );
    }
    #[test]
    fn protected_review_contains_only_display_data() {
        let page = sample_page();
        let area = [35., 35., 55., 45.];
        let result = page.screen_rows(Some(area)).unwrap();
        assert_eq!(result["displayOnly"], true);
        assert_eq!(result["lines"].as_array().unwrap().len(), 1);
        let row = &result["lines"][0];
        assert_eq!(row["bbox"], json!(area));
        assert_eq!(row["angle"], 0);
        assert_eq!(row["confidence"], json!(0.9_f32));
        assert!(row["preview"].as_str().unwrap().starts_with("iVBOR"));
        assert_eq!(row.as_object().unwrap().len(), 4);
        assert!(!result.to_string().contains("注意"));
        let empty = page.screen_rows(Some([0., 0., 9., 9.])).unwrap();
        assert_eq!(empty["lines"], json!([]));
    }

    #[test]
    fn selected_region_returns_only_words_inside_with_page_coordinates() {
        for angle in [0, 90, 180, 270] {
            let area = axes([35., 35., 55., 45.], angle % 180 != 0);
            let rows = selected_rows(&[], angle, Some(area));
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].text, "注意");
            assert_eq!(rows[0].bbox, area);
            assert_eq!(rows[0].confidence, 0.9);
            assert!(!rows[0].continuation && !rows[0].existing);
            assert!(selected_rows(&[area], angle, Some(area))[0].existing);
            assert!(selected_rows(&[], angle, Some([0., 0., 10., 10.])).is_empty());
        }
    }

    #[test]
    fn native_digits_recognized_as_one_word() {
        let areas = [[220.7, 158.9, 223.9, 166.9], [227., 158.9, 233.9, 166.9]];
        let word = [218.4, 158.46, 236.1, 167.42];
        let occupied = spans(word, false, &areas);
        assert!(present(word, &occupied));
        assert!(!present([245., 158., 263., 167.], &occupied));
    }

    #[test]
    fn same_words_only_block_the_matching_position() {
        let rows = test_rows(
            &[
                [1., 35., 9., 43.],
                [11., 36., 19., 44.],
                [35., 44., 55., 54.],
            ],
            0,
        );
        assert_eq!(rows.len(), 2);
        assert!(rows[0].existing && !rows[1].existing && rows[1].continuation);
        assert_eq!(rows[1].bbox, [35., 35., 55., 45.]);
        assert_eq!(format!("{}{}", rows[0].text, rows[1].text), "注意 注意");
    }

    #[test]
    fn vertical_and_rotated_lines_match_in_page_space() {
        for angle in [90, 270] {
            let rows = test_rows(&[[35., 35., 45., 55.]], angle);
            assert_eq!(rows.len(), 2);
            assert!(!rows[0].existing && rows[1].existing);
            assert_eq!(rows[0].angle, angle);
        }
    }

    #[test]
    fn unchanged_line_when_all_new_or_already_mapped() {
        for angle in [0, 180] {
            for (areas, existing) in [
                (vec![], false),
                (vec![[0., 35., 55., 45.]], true),
                (vec![[0., 0., 55., 20.], [0., 0., f32::NAN, 140.]], false),
            ] {
                let rows = test_rows(&areas, angle);
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].text, "注意 注意");
                assert_eq!(rows[0].existing, existing);
            }
        }
    }
}
