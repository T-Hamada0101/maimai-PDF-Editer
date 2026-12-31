//! Work along the reading axis. The recognizer groups consecutive Latin
//! characters and digits in one word. A native prefix, infix or suffix can
//! therefore occupy just part of a single word box.
use super::{Line, Rect, SearchArea, TextPaint, axes, bounding, normalized};
use crate::ocr::Word;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    New,
    Existing,
    Uncertain,
}

pub(super) struct Part<'a> {
    pub text: &'a str,
    pub bbox: Rect,
    pub kind: Kind,
    pub insert_at: Option<usize>,
}

#[derive(Default)]
pub(super) struct Coverage {
    vertical: bool,
    reversed: bool,
    spans: Vec<(f32, f32)>,
    fitted: Vec<(f32, f32)>,
    matched_line: bool,
    paint: Vec<(f32, f32, TextPaint)>,
    glyphs: Vec<(f32, char, Option<usize>)>,
}

impl Coverage {
    pub fn new(line: &Line, areas: &[SearchArea]) -> Self {
        let mut result = Self {
            vertical: line.angle.rem_euclid(180) == 90,
            reversed: line.angle.rem_euclid(360) >= 180,
            ..Default::default()
        };
        result.collect(line, areas);
        result
    }

    fn project(&self, bbox: Rect) -> Rect {
        let [x, y, r, b] = axes(bbox, self.vertical);
        if self.reversed {
            [-r, y, -x, b]
        } else {
            [x, y, r, b]
        }
    }

    fn unproject(&self, [x, y, r, b]: Rect) -> Rect {
        axes(
            if self.reversed {
                [-r, y, -x, b]
            } else {
                [x, y, r, b]
            },
            self.vertical,
        )
    }

    fn collect(&mut self, line: &Line, areas: &[SearchArea]) {
        let [x, y, r, b] = self.project(line.bbox);
        let h = b - y;
        let mut spans = Vec::new();
        for area in areas {
            let rect = area.bbox;
            let [l, t, u, v] = self.project(rect);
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
            if let Some(paint) = area.paint {
                self.paint.push((l, u, paint));
            }
            if let Some((ch, object)) = area.glyph {
                self.glyphs.push(((l + u) * 0.5, ch, object));
            } else {
                self.fitted.push((l, u));
            }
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

        self.spans = merged;
        self.glyphs.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        // A saved line is fitted to one box. Its font can move character
        // centres across the OCR word boundaries, e.g. before a long ellipsis.
        // Trust the line only if the original, unmerged box and all the
        // searchable characters in reading order match the recognition.
        if line.words.len() > 1
            && self
                .fitted
                .iter()
                .any(|&(l, u)| (l - x).abs() <= 0.1 && (u - r).abs() <= 0.1)
            && !self.glyphs.is_empty()
            && self.glyphs.windows(2).all(|p| p[0].0 < p[1].0)
        {
            let source: String = self.glyphs.iter().map(|&(_, ch, _)| ch).collect();
            self.matched_line = normalized(&source) == normalized(&line.text);
        }
    }

    pub fn empty(&self) -> bool {
        self.spans.is_empty()
    }

    // Classify only the existing segment of a split line. Disregard a
    // neighbouring glyph that barely touches it. Mixed or inconclusive
    // evidence must not turn the whole segment blue.
    pub fn text_paint(&self, bbox: Rect) -> Option<TextPaint> {
        let [x, _, r, _] = self.project(bbox);
        let mut hits = self.paint.iter().filter_map(|&(l, u, paint)| {
            (r.min(u) - x.max(l) >= (u - l).min(r - x) * 0.5).then_some(paint)
        });
        let first = hits.next()?;
        (first != TextPaint::Unknown && hits.all(|p| p == first)).then_some(first)
    }

    pub fn parts<'a>(&self, word: &'a Word) -> Vec<Part<'a>> {
        let bbox = bounding(std::slice::from_ref(word));
        let text = word.text.as_str();
        let whole = |kind| {
            vec![Part {
                text,
                bbox,
                kind,
                insert_at: None,
            }]
        };
        if self.matched_line {
            return whole(Kind::Existing);
        }
        let rect @ [x, y, r, b] = self.project(bbox);
        let first = self.spans.partition_point(|&(_, u)| u <= x);
        let spans = &self.spans[first..];
        if r <= x || b <= y || spans.first().is_none_or(|&(l, _)| l >= r) {
            return whole(Kind::New);
        }
        let count = text.chars().count();
        let glyphs = &self.glyphs[self.glyphs.partition_point(|&(c, ..)| c < x)
            ..self.glyphs.partition_point(|&(c, ..)| c < r)];
        if count < 2 {
            let centre = (x + r) * 0.5;
            return whole(if !present(rect, spans) {
                Kind::New
            } else if !glyphs.is_empty()
                || (self.glyphs.is_empty()
                    && self.fitted.iter().any(|&(l, u)| l <= centre && centre < u))
            {
                Kind::Existing
            } else {
                // The word may be entirely inside a gap we bridged.
                Kind::Uncertain
            });
        }
        let pitch = (r - x) / count as f32;
        let covers = |&(l, u): &(f32, f32)| l <= x + 0.45 * pitch && u >= r - 0.45 * pitch;
        if covers(&spans[0]) || (glyphs.len() >= count && present(rect, spans)) {
            // A merged interval is not proof that every letter is present.
            // One distinct PDF glyph per position is sufficient even when
            // OCR misreads e.g. a native '0' as 'O'. For proportional type
            // and ligatures we can also verify the actual text in order.
            if self.glyphs.is_empty() && self.fitted.iter().any(covers) {
                return whole(Kind::Existing);
            }
            if glyphs.is_empty() || glyphs.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
                return whole(Kind::Uncertain);
            }
            if glyphs.len() == count
                && glyphs
                    .iter()
                    .enumerate()
                    .all(|(i, &(c, ..))| ((c - x) / pitch).floor() as usize == i)
            {
                return whole(Kind::Existing);
            }
            let native: String = glyphs.iter().map(|&(_, ch, _)| ch).collect();
            return whole(if normalized(&native) == normalized(text) {
                Kind::Existing
            } else {
                Kind::Uncertain
            });
        }
        if glyphs.is_empty() {
            // Ignore grazing contact with a neighbouring word, but avoid
            // placing text across a partially overlapping object of unknown extent.
            return whole(
                if spans
                    .iter()
                    .take_while(|&&(l, _)| l < r)
                    .any(|&(l, u)| u.min(r) - l.max(x) > pitch * 0.35)
                {
                    Kind::Uncertain
                } else {
                    Kind::New
                },
            );
        }
        self.split(text, rect, pitch, spans, glyphs)
            .unwrap_or_else(|| whole(Kind::Uncertain))
    }

    fn split<'a>(
        &self,
        text: &'a str,
        [x, y, r, b]: Rect,
        pitch: f32,
        spans: &[(f32, f32)],
        mut glyphs: &[(f32, char, Option<usize>)],
    ) -> Option<Vec<Part<'a>>> {
        let chars: Vec<_> = normalized(text).chars().collect();
        let mut offsets: Vec<_> = text.char_indices().map(|(i, _)| i).collect();
        if offsets.len() != chars.len() {
            return None;
        }
        offsets.push(text.len());
        let mut result = Vec::new();
        let mut cursor = 0;
        let mut edge = x;
        let mut after = None;
        let piece = |start: usize, end: usize, l: f32, u: f32, kind, insert_at| {
            (u - l > 0.21).then(|| Part {
                text: &text[offsets[start]..offsets[end]],
                bbox: self.unproject([l, y, u, b]),
                kind,
                insert_at,
            })
        };
        for &(l, u) in spans.iter().take_while(|&&(l, _)| l < r) {
            let n = glyphs.partition_point(|&(c, ..)| c < u);
            let (run, rest) = glyphs.split_at(n);
            glyphs = rest;
            if run.is_empty() {
                if u.min(r) - l.max(x) > pitch * 0.35 {
                    return None;
                }
                if cursor == 0 {
                    edge = edge.max(u)
                }
                continue;
            }
            let source: String = run.iter().map(|&(_, ch, _)| ch).collect();
            let native: Vec<_> = normalized(&source).chars().collect();
            if native.is_empty() {
                return None;
            }
            // Compare only physically overlapping glyphs. Among repeated
            // substrings, accept a unique position near the measured centre.
            let centre = ((run[0].0 + run[n - 1].0) * 0.5 - x) / pitch;
            let expected = centre - native.len() as f32 * 0.5;
            let mut best = None;
            let mut distance = f32::INFINITY;
            let mut second = f32::INFINITY;
            let low = cursor.max((expected - 1.25).ceil() as usize);
            let high =
                ((expected + 1.25).floor() as usize).min(chars.len().checked_sub(native.len())?);
            for at in low..=high {
                if chars[at..at + native.len()] != native {
                    continue;
                }
                let d = (at as f32 - expected).abs();
                if d < distance {
                    second = distance;
                    distance = d;
                    best = Some(at)
                } else {
                    second = second.min(d)
                }
            }
            let at = best?;
            if second - distance < 0.15 {
                return None;
            }
            let left = l.max(x);
            let right = u.min(r);
            if cursor < at {
                result.push(piece(
                    cursor,
                    at,
                    edge,
                    left,
                    Kind::New,
                    after.or(run[0].2),
                )?);
            }
            cursor = at + native.len();
            result.push(piece(at, cursor, left, right, Kind::Existing, None)?);
            after = run[n - 1].2.map(|id| id + 1);
            edge = right;
        }
        if cursor < chars.len() {
            result.push(piece(cursor, chars.len(), edge, r, Kind::New, after)?);
        }
        Some(result)
    }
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
