//! Manual OCR reads the rendered page, including images and vector outlines.
//! Locate searchable parts in page coordinates. Use overlapping glyphs to
//! identify boundaries inside a word, never text elsewhere on the page.
use super::{Document, Line, PageResult, Recognizer, bounding, orientation};
use crate::ocr_session::LayerDraft as Draft;
use crate::pdf::{Overlay, SearchArea, TextPaint};
#[path = "ocr_coverage.rs"]
mod coverage;
use anyhow::{Context, Result, ensure};
use coverage::{Coverage, Kind};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use unicode_normalization::UnicodeNormalization;

type Rect = [f32; 4];

#[derive(Default)]
pub struct Layer {
    pub lines: Vec<Overlay>,
    pub turns: BTreeMap<usize, i32>,
    pub complete: BTreeSet<usize>,
    pub skipped: Vec<usize>,
    pub uncertain: Vec<usize>,
    pub added: BTreeSet<usize>,
}

impl Recognizer {
    // Reconstruct from the exact cached model/orientation and the current PDF.
    // Sessions supply only scope and corrections, never coordinates for new text.
    pub fn layer(
        &self,
        doc: &Document,
        rev: usize,
        drafts: Value,
        explicit: bool,
    ) -> Result<Layer> {
        ensure!(
            !doc.protected && doc.extract,
            "保護された文書には追加できません。"
        );
        let drafts: Vec<Draft> = serde_json::from_value(drafts)?;
        let mut seen = BTreeSet::new();
        let mut layer = Layer::default();
        for mut draft in drafts {
            let n = draft.page;
            let [w, h] = doc.points(n)?;
            ensure!(seen.insert(n), "OCR 対象ページが重複しています。");
            if let Some([x, y, r, b]) = draft.region {
                ensure!(
                    x >= 0. && y >= 0. && x < r && y < b && r <= w + 0.02 && b <= h + 0.02,
                    "認識範囲が不正です。"
                );
            }
            let turn = orientation(draft.orient, draft.manual)?;
            let result = self
                .cached_page(rev, n, draft.model, turn)
                .context("認識結果が変わりました。もう一度認識してください。")?;
            let Ok(areas) = doc.searchable_areas(n) else {
                ensure!(
                    draft.edits.is_empty(),
                    "{n} ページの既存文字を確認できません。"
                );
                layer.skipped.push(n);
                continue;
            };
            let mut whole = draft.region.is_none();
            for (index, row) in result
                .review_inner(&areas, draft.region)
                .into_iter()
                .enumerate()
            {
                if row.unchecked {
                    if layer.uncertain.last() != Some(&n) {
                        layer.uncertain.push(n);
                    }
                    whole = false;
                    continue;
                }
                if row.existing {
                    continue;
                }
                let edit = draft.edits.remove(&index);
                let [x, y, r, b] = row.bbox;
                let bbox = [
                    x.clamp(0., w),
                    y.clamp(0., h),
                    r.clamp(0., w),
                    b.clamp(0., h),
                ];
                if bbox[2] - bbox[0] <= 0.21 || bbox[3] - bbox[1] <= 0.21 {
                    whole = false;
                    continue;
                }
                // An intentionally blank correction resolves this row. An
                // empty recognition result alone cannot complete the page.
                let text = edit.as_ref().map_or(&row.text, |e| &e.text).trim();
                if text.is_empty() {
                    whole &= edit.is_some();
                    continue;
                }
                let visible = explicit && edit.as_ref().is_some_and(|e| e.visible);
                ensure!(
                    layer.lines.len() < 100_000,
                    "追加対象が10万行を超えます。ページを分けて反映してください。"
                );
                layer.lines.push(Overlay {
                    page: n,
                    bbox,
                    text: text.to_owned(),
                    angle: row.angle,
                    visible,
                    cover: visible,
                    color: None,
                    replace: None,
                    insert_at: if visible { None } else { row.insert_at },
                });
                layer.added.insert(n);
            }
            ensure!(
                draft.edits.is_empty(),
                "訂正した行を確認できません。再度認識してください。"
            );
            if whole {
                layer.complete.insert(n);
            }
            // Only the explicit Apply button may rotate pages or paint corrections.
            if explicit && layer.added.contains(&n) {
                let angle = turn.map_or_else(|| (360 - result.angle) % 360, |a| a as i32);
                if angle != 0 {
                    layer.turns.insert(n, angle);
                }
            }
        }
        Ok(layer)
    }
}

#[derive(Serialize)]
struct Row {
    text: String,
    bbox: Rect,
    angle: i32,
    confidence: f32,
    existing: bool,
    #[serde(rename = "pdfPaint", skip_serializing_if = "Option::is_none")]
    pdf_paint: Option<TextPaint>,
    unchecked: bool,
    #[serde(skip)]
    insert_at: Option<usize>,
    continuation: bool,
}

impl PageResult {
    // Only the matched snippets and their page-space rectangles go to the
    // WebView. The search never creates a draft, runs OCR or writes to PDF.
    pub(super) fn find(&self, doc: &Document, page: usize, term: &str) -> anyhow::Result<Value> {
        self.matches(page, term, || doc.searchable_areas(page))
    }
    // Reconstruct exactly the same row indices as the layer writer.
    // A replacement has no word-level geometry, so highlight its row.
    pub(super) fn find_reviewed(
        &self,
        doc: &Document,
        page: usize,
        term: &str,
        draft: Draft,
    ) -> Result<Value> {
        ensure!(draft.page == page, "OCR 下書きの対象ページが一致しません。");
        let areas = doc.review_areas(page)?;
        self.review_matches(&areas, term, draft)
    }

    fn review_matches(&self, areas: &[SearchArea], term: &str, mut draft: Draft) -> Result<Value> {
        let key = normalized(term);
        if key.is_empty() {
            return Ok(json!([]));
        }
        let mut text = String::new();
        let mut original = String::new();
        let mut offsets = Vec::new();
        for (index, row) in self
            .review_inner(areas, draft.region)
            .into_iter()
            .enumerate()
        {
            if row.unchecked {
                continue;
            }
            let value = if row.existing {
                row.text
            } else {
                draft
                    .edits
                    .remove(&index)
                    .map_or(row.text, |edit| edit.text)
            };
            let normalized = normalized(&value);
            if normalized.is_empty() {
                continue;
            }
            let start = text.len();
            text.push_str(&normalized);
            if !original.is_empty() && !row.continuation {
                original.push(' ');
            }
            let left = original.len();
            original.push_str(&value);
            offsets.push((start, left, original.len(), row.bbox, row.existing));
        }
        ensure!(
            draft.edits.is_empty(),
            "訂正した行を確認できません。再度認識してください。"
        );
        let mut hits = Vec::new();
        for (start, _) in text.match_indices(&key) {
            let first = offsets.partition_point(|p| p.0 <= start) - 1;
            let end = offsets.partition_point(|p| p.0 < start + key.len());
            let rows = &offsets[first..end];
            if rows.iter().all(|p| p.4) {
                continue;
            }
            let boxes: Vec<_> = rows.iter().map(|p| p.3).collect();
            let display = snippet(&original, offsets[first].1, offsets[end - 1].2);
            hits.push(json!({"page":draft.page,"ocr":true,"boxes":boxes,"display":display}));
            if hits.len() == 1000 {
                break;
            }
        }
        Ok(Value::Array(hits))
    }

    fn matches(
        &self,
        page: usize,
        term: &str,
        coverage: impl FnOnce() -> anyhow::Result<Vec<SearchArea>>,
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
        let mut ranges = Coverage::default();
        for (start, _) in text.match_indices(&key) {
            let end = start + key.len();
            let (first_pos, first, from, left, _) =
                offsets[offsets.partition_point(|p| p.0 <= start) - 1];
            let (last_pos, last, to, _, right) =
                offsets[offsets.partition_point(|p| p.0 < end) - 1];
            let mut boxes = Vec::new();
            let mut extra = false;
            let mut held = false;
            for (i, line) in self.lines.iter().enumerate().take(last + 1).skip(first) {
                let a = if i == first { from } else { 0 };
                let b = if i == last { to + 1 } else { line.words.len() };
                if b <= a {
                    continue;
                }
                let part = &line.words[a..b];
                if previous != Some(i) {
                    ranges = Coverage::new(line, &areas);
                    previous = Some(i);
                }
                for (k, w) in part.iter().enumerate() {
                    let min = if i == first && a + k == from {
                        start - first_pos
                    } else {
                        0
                    };
                    let max = if i == last && a + k == to {
                        end - last_pos
                    } else {
                        usize::MAX
                    };
                    let mut pos = 0;
                    for p in ranges.parts(w) {
                        let start = pos;
                        pos += normalized(p.text).len();
                        if pos > start && start < max && pos > min {
                            extra |= p.kind == Kind::New;
                            held |= p.kind == Kind::Uncertain;
                        }
                    }
                }
                boxes.push(bounding(part));
            }
            if held || !extra {
                continue;
            }
            let display = snippet(&original, left, right);
            hits.push(json!({"page":page,"ocr":true,"boxes":boxes,"display":display}));
            if hits.len() == 1000 {
                break;
            }
        }
        Ok(Value::Array(hits))
    }

    fn review_inner(&self, areas: &[SearchArea], region: Option<Rect>) -> Vec<Row> {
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
        let regions = doc.review_areas(page);
        let warning = regions.as_ref().err().map(|e| e.to_string());
        let areas = regions.unwrap_or_default();
        json!({
            "ms": self.ms, "model": self.model,
            "angle": self.angle, "lines": self.review_inner(&areas, region),
            "coverageError": warning
        })
    }
}

fn snippet(original: &str, left: usize, right: usize) -> &str {
    let before = original[..left]
        .char_indices()
        .rev()
        .nth(10)
        .map_or(0, |p| p.0);
    let after = original[right..]
        .char_indices()
        .nth(15)
        .map_or(original.len(), |p| right + p.0);
    &original[before..after]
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

fn review_line(out: &mut Vec<Row>, line: &Line, areas: &[SearchArea], region: Option<Rect>) {
    if let Some([l, t, r, b]) = region {
        let [x, y, u, v] = line.bbox;
        if r <= x || l >= u || t >= v || b <= y {
            return;
        }
    }
    let ranges = Coverage::new(line, areas);
    if ranges.empty() && region.is_none() {
        if !line.text.trim().is_empty() && !line.words.is_empty() {
            out.push(Row {
                text: line.text.trim_start().to_owned(),
                bbox: line.bbox,
                angle: line.angle,
                confidence: line.confidence,
                existing: false,
                pdf_paint: None,
                unchecked: false,
                insert_at: None,
                continuation: false,
            });
        }
        return;
    }
    // Select by the original word centre so that splitting a word cannot
    // enlarge a user-selected region. Group adjacent pieces by disposition.
    let mut parts = Vec::new();
    for w in &line.words {
        let inside = region.is_none_or(|[l, t, r, b]| {
            let [x, y, u, v] = bounding(std::slice::from_ref(w));
            (l..r).contains(&((x + u) * 0.5)) && (t..b).contains(&((y + v) * 0.5))
        });
        for part in ranges.parts(w) {
            parts.push((part, inside, w.confidence));
        }
    }
    let mut start = 0;
    let mut offset = 0;
    let mut continuation = false;
    while start < parts.len() {
        let (first, inside, _) = &parts[start];
        let mut end = start + 1;
        while end < parts.len() && parts[end].1 == *inside && parts[end].0.kind == first.kind {
            end += 1;
        }
        let whole = start == 0 && end == parts.len();
        let mut text = String::new();
        let mut bbox = first.bbox;
        let mut confidence = 0.;
        for (part, _, score) in &parts[start..end] {
            let rest = &line.text[offset..];
            if let Some(i) = rest.find(part.text)
                && rest[..i].trim().is_empty()
            {
                text.push_str(&rest[..i]);
                offset += i + part.text.len();
            }
            text.push_str(part.text);
            let [x, y, r, b] = part.bbox;
            bbox = [
                bbox[0].min(x),
                bbox[1].min(y),
                bbox[2].max(r),
                bbox[3].max(b),
            ];
            confidence += score;
        }
        if whole {
            text.clone_from(&line.text);
            bbox = line.bbox
        }
        if *inside && !text.trim().is_empty() {
            out.push(Row {
                text: if continuation {
                    text
                } else {
                    text.trim_start().to_owned()
                },
                existing: first.kind == Kind::Existing,
                pdf_paint: if first.kind == Kind::Existing {
                    ranges.text_paint(bbox)
                } else {
                    None
                },
                unchecked: first.kind == Kind::Uncertain,
                insert_at: parts[start..end].iter().find_map(|(p, _, _)| p.insert_at),
                continuation,
                angle: line.angle,
                bbox,
                confidence: if !whole && region.is_some() {
                    confidence / (end - start) as f32
                } else {
                    line.confidence
                },
            });
        }
        continuation = *inside;
        start = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::Word;

    fn areas_for(rects: &[Rect]) -> Vec<SearchArea> {
        rects
            .iter()
            .map(|&bbox| SearchArea {
                bbox,
                glyph: None,
                paint: None,
            })
            .collect()
    }

    fn test_rows(areas: &[Rect], angle: i32) -> Vec<Row> {
        selected_rows(areas, angle, None)
    }
    fn selected_rows(areas: &[Rect], angle: i32, region: Option<Rect>) -> Vec<Row> {
        let mut rows = vec![];
        review_line(&mut rows, &sample_line(angle), &areas_for(areas), region);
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
            .matches(4, "注 意", || Ok(areas_for(&[[0., 35., 20., 45.]])))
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
            page.matches(4, "注意", || Ok(areas_for(&[[0., 35., 55., 45.]])))
                .unwrap(),
            json!([])
        );
    }
    #[test]
    fn search_confines_hits_to_the_reviewed_region_and_corrected_text() -> Result<()> {
        let page = sample_page();
        let mut draft: Draft = serde_json::from_value(json!({
            "page":3,"model":"standard","orient":true,"region":[35,35,55,45]
        }))?;
        let hits = page.review_matches(&[], "注意", draft.clone())?;
        assert_eq!(hits.as_array().unwrap().len(), 1);
        assert_eq!(hits[0]["boxes"], json!([[35., 35., 55., 45.]]));
        assert_eq!(hits[0]["display"], "注意");
        draft.edits = serde_json::from_value(json!({"0":{"text":"対象 A１"}}))?;
        assert_eq!(page.review_matches(&[], "注意", draft.clone())?, json!([]));
        let corrected = page.review_matches(&[], "対象ａ1", draft.clone())?;
        assert_eq!(corrected[0]["display"], "対象 A１");
        draft.edits.get_mut(&0).unwrap().text.clear();
        assert_eq!(page.review_matches(&[], "注意", draft)?, json!([]));
        Ok(())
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
        let areas = [
            SearchArea {
                bbox: [220.7, 158.9, 223.9, 166.9],
                glyph: Some(('1', None)),
                paint: Some(TextPaint::Visible),
            },
            SearchArea {
                bbox: [227., 158.9, 233.9, 166.9],
                glyph: Some(('0', None)),
                paint: Some(TextPaint::Visible),
            },
        ];
        // The mixed model reads this printed 10 as 1O. Both positions
        // already contain searchable glyphs in the original manual.
        for text in ["10", "1O"] {
            let mut line = number(text, 0);
            let [l, t, r, b] = [218.4, 158.46, 236.1, 167.42];
            line.bbox = [l, t, r, b];
            line.words[0].quad = [[l, t], [r, t], [r, b], [l, b]];
            let mut rows = vec![];
            review_line(&mut rows, &line, &areas, None);
            assert!(rows[0].existing);
            assert_eq!(rows[0].pdf_paint, Some(TextPaint::Visible));
        }
    }

    fn number(text: &str, angle: i32) -> Line {
        let [l, t, r, b] = axes([0., 35., 100., 45.], angle % 180 != 0);
        let word = Word {
            text: text.to_owned(),
            quad: [[l, t], [r, t], [r, b], [l, b]],
            confidence: 0.95,
        };
        Line {
            text: text.to_owned(),
            bbox: [l, t, r, b],
            words: vec![word],
            angle,
            block: 0,
            confidence: 0.95,
        }
    }

    fn digits(angle: i32, text: &str, native: &[usize]) -> Vec<SearchArea> {
        text.chars()
            .enumerate()
            .filter(|(i, _)| native.contains(i))
            .map(|(i, ch)| {
                let x = if angle >= 180 { 9 - i } else { i } as f32 * 10.;
                SearchArea {
                    bbox: axes([x + 1., 36., x + 9., 44.], angle % 180 != 0),
                    glyph: Some((ch, Some(2))),
                    paint: Some(TextPaint::Visible),
                }
            })
            .collect()
    }
    #[test]
    fn paint_never_changes_split_boundaries_or_saving() {
        let text = "1234567890";
        for angle in [0, 90, 180, 270] {
            let line = number(text, angle);
            let mut areas = digits(angle, text, &[0, 1, 2, 7, 8, 9]);
            for a in &mut areas[3..] {
                a.paint = Some(TextPaint::Invisible);
            }
            let mut rows = vec![];
            review_line(&mut rows, &line, &areas, None);
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[0].pdf_paint, Some(TextPaint::Visible));
            assert_eq!(rows[1].pdf_paint, None);
            assert_eq!(rows[1].text, "4567");
            assert_eq!(rows[2].pdf_paint, Some(TextPaint::Invisible));
            for a in &mut areas {
                a.paint = None;
            }
            let mut save = vec![];
            review_line(&mut save, &line, &areas, None);
            assert_eq!(save.len(), rows.len());
            for (mut row, original) in rows.into_iter().zip(save) {
                assert_eq!(row.insert_at, original.insert_at);
                row.pdf_paint = None;
                assert_eq!(json!(row), json!(original));
            }
        }
    }

    #[test]
    fn mixed_or_unresolved_paint_still_prevents_duplicates() {
        let line = number("12", 0);
        for paint in [TextPaint::Invisible, TextPaint::Unknown] {
            let areas = [TextPaint::Visible, paint].map(|paint| SearchArea {
                bbox: line.bbox,
                glyph: None,
                paint: Some(paint),
            });
            let mut rows = vec![];
            review_line(&mut rows, &line, &areas, None);
            assert_eq!(rows.len(), 1);
            assert!(rows[0].existing && !rows[0].unchecked);
            assert!(json!(rows[0]).get("pdfPaint").is_none());
        }
    }

    #[test]
    fn missing_substrings_use_only_unoccupied_space_in_all_orientations() {
        let text = "1234567890";
        for angle in [0, 90, 180, 270] {
            for (covered, expected) in [
                (vec![0, 1, 2], vec!["4567890"]),
                (vec![0, 1, 2, 3, 4, 5], vec!["7890"]),
                (vec![3, 4, 5], vec!["123", "7890"]),
                (vec![7, 8, 9], vec!["1234567"]),
                (vec![0, 1, 2, 7, 8, 9], vec!["4567"]),
                ((0..10).collect(), vec![]),
                (vec![], vec![text]),
            ] {
                let areas = digits(angle, text, &covered);
                let mut rows = vec![];
                review_line(&mut rows, &number(text, angle), &areas, None);
                assert_eq!(
                    rows.iter().map(|r| r.text.as_str()).collect::<String>(),
                    text
                );
                assert!(rows.iter().all(|r| !r.unchecked));
                let new: Vec<_> = rows.iter().filter(|r| !r.existing).collect();
                assert_eq!(
                    new.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
                    expected,
                    "angle {angle}"
                );
                for row in new {
                    let [x, _, r, _] = axes(row.bbox, angle % 180 != 0);
                    assert!(areas.iter().all(|a| {
                        let [l, _, u, _] = axes(a.bbox, angle % 180 != 0);
                        r <= l || x >= u
                    }));
                }
            }
        }
    }
    #[test]
    fn search_excludes_matches_spanning_held_and_new_words() {
        let page = sample_page();
        let line = &page.lines[0];
        // Partially cover only the first word so that it is held while the
        // adjacent word, and the second occurrence, remain new.
        let areas = (1..10)
            .flat_map(|w| (1..=10).map(move |h| areas_for(&[[0., 35., w as f32, 35. + h as f32]])))
            .find(|areas| {
                let ranges = Coverage::new(line, areas);
                line.words.iter().enumerate().all(|(i, w)| {
                    let kind = if i == 0 { Kind::Uncertain } else { Kind::New };
                    ranges.parts(w).iter().all(|p| p.kind == kind)
                })
            })
            .expect("fixture must hold only the first word");
        let hits = page.matches(1, "注意", || Ok(areas)).unwrap();
        assert_eq!(hits.as_array().unwrap().len(), 1);
        assert_eq!(hits[0]["boxes"][0][0], json!(35.));
    }
    #[test]
    fn mixed_word_search_filters_prefix_only_and_keeps_suffix_and_cross_boundary_matches() {
        let mut page = sample_page();
        page.lines = vec![number("5026680713", 0)];
        for (term, n) in [
            ("502668", 0),
            ("０７１３", 1),
            ("6807", 1),
            ("5026680713", 1),
        ] {
            let hits = page
                .matches(1, term, || {
                    Ok(digits(0, "５０２６６８0713", &[0, 1, 2, 3, 4, 5]))
                })
                .unwrap();
            assert_eq!(hits.as_array().unwrap().len(), n, "{term}");
        }
    }
    #[test]
    fn fitted_line_may_shift_glyphs_across_an_ocr_word_boundary() {
        let mut line = number("A12", 0);
        line.words = [("A", 0., 55.), ("12", 55., 100.)]
            .into_iter()
            .map(|(text, l, r)| Word {
                text: text.into(),
                quad: [[l, 35.], [r, 35.], [r, 45.], [l, 45.]],
                confidence: 0.95,
            })
            .collect();
        let mut areas = areas_for(&[line.bbox]);
        for (ch, l, r) in [('A', 0., 40.), ('1', 40., 60.), ('2', 60., 100.)] {
            areas.push(SearchArea {
                bbox: [l, 35., r, 45.],
                glyph: Some((ch, Some(0))),
                paint: Some(TextPaint::Invisible),
            });
        }
        let mut rows = vec![];
        review_line(&mut rows, &line, &areas, None);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].existing);
        areas.remove(2);
        rows.clear();
        review_line(&mut rows, &line, &areas, None);
        assert!(rows.iter().any(|row| row.unchecked));
    }

    #[test]
    fn narrow_gap_in_an_existing_word_is_not_a_complete_word() {
        for angle in [0, 90, 180, 270] {
            let vertical = angle % 180 != 0;
            let line = number("ABICD", angle);
            // The missing I is only three points wide (less than 32% of the
            // line height). Both native fragments touch the outer edges.
            let mut areas: Vec<_> = [
                ('A', 0., 24.),
                ('B', 24., 48.),
                ('C', 51., 75.),
                ('D', 75., 100.),
            ]
            .into_iter()
            .map(|(ch, l, r)| {
                let (l, r) = if angle >= 180 {
                    (100. - r, 100. - l)
                } else {
                    (l, r)
                };
                SearchArea {
                    bbox: axes([l, 36., r, 44.], vertical),
                    glyph: Some((ch, None)),
                    paint: Some(TextPaint::Visible),
                }
            })
            .collect();
            let mut rows = vec![];
            review_line(&mut rows, &line, &areas, None);
            assert_eq!(rows.len(), 1);
            assert!(
                rows[0].unchecked && !rows[0].existing,
                "missed I at {angle}"
            );
            // OCR can also return the missing letter as an individual word.
            let [l, t, r, b] = axes([48., 35., 51., 45.], vertical);
            let letter = Word {
                text: "I".to_owned(),
                quad: [[l, t], [r, t], [r, b], [l, b]],
                confidence: 0.95,
            };
            let ranges = Coverage::new(&line, &areas);
            assert_eq!(ranges.parts(&letter)[0].kind, Kind::Uncertain);
            // One object bounding the word must not conceal a missing
            // character. Nor should a duplicate at B satisfy the count.
            areas.extend(areas_for(&[line.bbox]));
            let ranges = Coverage::new(&line, &areas);
            assert_eq!(ranges.parts(&letter)[0].kind, Kind::Uncertain);
            assert_eq!(ranges.parts(&line.words[0])[0].kind, Kind::Uncertain);
            areas.push(SearchArea {
                bbox: areas[1].bbox,
                glyph: areas[1].glyph,
                paint: areas[1].paint,
            });
            let ranges = Coverage::new(&line, &areas);
            assert_eq!(ranges.parts(&line.words[0])[0].kind, Kind::Uncertain);
        }
    }

    #[test]
    fn uncertain_overlap_is_not_silently_appended_or_marked_as_existing() {
        let mut rows = vec![];
        let areas = digits(0, "ABC4567890", &[0, 1, 2]);
        review_line(&mut rows, &number("1234567890", 0), &areas, None);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].unchecked && !rows[0].existing);
        let mut rows = vec![];
        review_line(
            &mut rows,
            &number("1111111111", 0),
            &digits(0, "1111111111", &[4, 5, 6]),
            None,
        );
        assert_eq!(
            rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            ["1111", "111", "111"]
        );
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
