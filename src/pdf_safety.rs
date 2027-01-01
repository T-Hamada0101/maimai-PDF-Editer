//! Read-only PDFium inspection. No action is executed and no attachment is opened.
use super::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;

unsafe extern "C" {
    fn FPDFLink_Enumerate(page: H, pos: *mut i32, link: *mut H) -> i32;
    fn FPDFLink_GetAnnotRect(link: H, rect: *mut [f32; 4]) -> i32;
    fn FPDFLink_CountQuadPoints(link: H) -> i32;
    fn FPDFLink_GetQuadPoints(link: H, index: i32, quad: *mut [f32; 8]) -> i32;
    fn FPDFLink_GetAnnot(page: H, link: H) -> H;
    fn FPDFAnnot_GetFlags(annot: H) -> i32;
    fn FPDFAnnot_HasKey(annot: H, key: *const c_char) -> i32;
    fn FPDFLink_GetAction(link: H) -> H;
    fn FPDFLink_GetDest(doc: H, link: H) -> H;
    fn FPDFAction_GetDest(doc: H, action: H) -> H;
    fn FPDFAction_GetType(action: H) -> u32;
    fn FPDFAction_GetURIPath(doc: H, action: H, buf: *mut c_void, len: u32) -> u32;
    fn FPDFDest_GetDestPageIndex(doc: H, dest: H) -> i32;
    fn FPDFDoc_GetAttachmentCount(doc: H) -> i32;
    fn FPDFDoc_GetJavaScriptActionCount(doc: H) -> i32;
    fn FPDF_GetFormType(doc: H) -> i32;
    fn FPDFPage_GetAnnotCount(page: H) -> i32;
    fn FPDFPage_GetAnnot(page: H, index: i32) -> H;
    fn FPDFAnnot_GetSubtype(annotation: H) -> i32;
}
const MAX_LINKS: usize = 256;
const MAX_CHARS: i32 = 100_000;
struct Entry {
    boxes: Vec<BoxPt>,
    label: String,
    uri: String,
    dest: Option<usize>,
    blocked: bool,
    ambiguous: bool,
}

fn intersects(a: BoxPt, b: BoxPt) -> bool {
    a[0].max(b[0]) < a[2].min(b[2]) && a[1].max(b[1]) < a[3].min(b[3])
}

fn label_text(p: H, screen: Matrix, links: &mut [Entry], all: bool) -> Result<String> {
    let mut body = String::new();
    let mut paints = std::collections::HashMap::new();
    // Character objects are borrowed only until the text page drops.
    unsafe {
        let text = TextPage(valid(FPDFText_LoadPage(p))?);
        let count = FPDFText_CountChars(text.0);
        let regions: usize = links.iter().map(|l| l.boxes.len()).sum();
        ensure!(
            (0..=MAX_CHARS).contains(&count) && regions * count as usize <= 4_000_000,
            "文字とリンクの照合上限"
        );
        let mut previous = vec![None; links.len()];
        for index in 0..count {
            let Some(ch) = char::from_u32(FPDFText_GetUnicode(text.0, index)) else {
                continue;
            };
            if ch.is_whitespace() {
                if all {
                    body.push(' ')
                }
                continue;
            }
            let (mut l, mut r, mut b, mut t) = (0., 0., 0., 0.);
            if FPDFText_GetCharBox(text.0, index, &mut l, &mut r, &mut b, &mut t) == 0 {
                continue;
            }
            let rect = screen.rect([l as f32, b as f32, r as f32, t as f32]);
            let x = (rect[0] + rect[2]) / 2.;
            let y = (rect[1] + rect[3]) / 2.;
            let obj = FPDFText_GetTextObject(text.0, index);
            let visible = matches!(
                *paints.entry(obj).or_insert_with(|| text_paint(obj)),
                TextPaint::Visible
            );
            if all && visible {
                body.push(ch)
            }
            for (i, entry) in links.iter_mut().enumerate() {
                if !entry
                    .boxes
                    .iter()
                    .any(|&[a, b, c, d]| x >= a && x <= c && y >= b && y <= d)
                {
                    continue;
                }
                if !visible || entry.label.len() >= 2048 {
                    entry.ambiguous = true;
                    continue;
                }
                if let Some((last, prev)) = previous[i]
                    && (index != last + 1 || intersects_center(rect, prev))
                {
                    entry.ambiguous = true;
                }
                previous[i] = Some((index, rect));
                entry.label.push(ch);
            }
        }
    }
    Ok(body)
}
fn intersects_center(a: BoxPt, b: BoxPt) -> bool {
    let x = (a[0] + a[2]) / 2.;
    let y = (a[1] + a[3]) / 2.;
    x > b[0] && x < b[2] && y > b[1] && y < b[3]
}

impl Document {
    pub(crate) fn inspect_structure(&self) -> Vec<String> {
        let mut out = vec![];
        let doc = self.handle.as_ptr();
        // These functions only query the live document; they do not load a form environment.
        unsafe {
            for (what, n) in [
                ("埋め込みファイル", FPDFDoc_GetAttachmentCount(doc)),
                ("文書JavaScript", FPDFDoc_GetJavaScriptActionCount(doc)),
            ] {
                if n < 0 {
                    out.push(format!("{what} は未確認"))
                }
                if n > 0 {
                    out.push(format!("{what}　{n} 件"))
                }
            }
            match FPDF_GetFormType(doc) {
                1 => out.push("入力フォームあり".into()),
                2 | 3 => out.push("XFA フォームあり".into()),
                _ => {}
            }
        }
        // Names in the physical file can belong to superseded revisions or data.
        // They are clues only. Compressed dictionaries may not be visible here.
        let data = &self._bytes;
        let mut clues = BTreeSet::new();
        let len = data.len().min(64 * 1024 * 1024);
        if len < data.len() {
            out.push("記述の補助検査は先頭64 MiBまで。残りは未確認".into())
        }
        for token in data[..len].split(|c| *c == b'/').skip(1) {
            let hint = match crate::safety::pdf_name(token) {
                b"JS" | b"JavaScript" => "JavaScript",
                b"AA" | b"OpenAction" => "追加・開始動作（ページ指定を含む）",
                b"Launch" | b"GoToR" | b"GoToE" => "外部ファイル・プログラム参照",
                b"EmbeddedFile" | b"Filespec" => "添付・ファイル参照",
                b"SubmitForm" | b"ImportData" => "フォーム送信・データ取り込み",
                b"XFA" => "XFA",
                b"RichMedia" | b"Movie" | b"Sound" => "マルチメディア",
                _ => continue,
            };
            clues.insert(hint);
        }
        out.extend(
            clues
                .into_iter()
                .map(|c| format!("{c} の記述あり（有効性は未確認）")),
        );
        out
    }

    pub(crate) fn inspect_links(&self, n: usize, all: bool) -> Result<Value> {
        let [w, h] = self.points(n)?;
        let pg = self.nth(n)?;
        let p = pg.0.as_ptr();
        let doc = self.handle.as_ptr();
        let mut entries = vec![];
        let mut notes = BTreeSet::new();
        let mut regions = 0;
        let screen = Matrix::from_page(p, w, h)?.inv();
        // All handles are borrowed from this document and page except annotations
        // returned by GetAnnot, which are owned and closed by Annotation.
        unsafe {
            let count = FPDFPage_GetAnnotCount(p);
            ensure!((0..=4096).contains(&count), "注釈数の上限または解析エラー");
            if all {
                for i in 0..count {
                    let annot = Annotation(valid(FPDFPage_GetAnnot(p, i))?);
                    if FPDFAnnot_HasKey(annot.0, c"AA".as_ptr()) != 0 {
                        notes.insert("注釈の追加動作あり");
                    }
                    match FPDFAnnot_GetSubtype(annot.0) {
                        17 => {
                            notes.insert("添付ファイル注釈あり");
                        }
                        18 | 19 | 20 | 25 | 26 => {
                            notes.insert("メディア・特殊注釈あり");
                        }
                        _ => {}
                    }
                }
            }
            let mut link = null_mut();
            let mut pos = 0;
            while FPDFLink_Enumerate(p, &mut pos, &mut link) != 0 {
                ensure!(
                    entries.len() < MAX_LINKS && !link.is_null(),
                    "ページ内リンク数の上限"
                );
                let mut entry = Entry {
                    boxes: vec![],
                    uri: String::new(),
                    label: String::new(),
                    dest: None,
                    blocked: false,
                    ambiguous: false,
                };
                let annot = Annotation(valid(FPDFLink_GetAnnot(p, link))?);
                entry.blocked = FPDFAnnot_GetFlags(annot.0) & (1 | 2 | 32) != 0
                    || FPDFAnnot_HasKey(annot.0, c"AA".as_ptr()) != 0;
                let mut rect = [0.; 4];
                ensure!(
                    FPDFLink_GetAnnotRect(link, &mut rect) != 0,
                    "リンク位置が不明です"
                );
                let bounds = screen.rect(rect);
                let quads = FPDFLink_CountQuadPoints(link);
                ensure!((0..=32).contains(&quads), "リンク領域の上限");
                if quads == 0 {
                    entry.boxes.push(bounds)
                }
                for i in 0..quads {
                    let mut quad = [0.; 8];
                    ensure!(
                        FPDFLink_GetQuadPoints(link, i, &mut quad) != 0,
                        "リンク座標が不正です"
                    );
                    let mut b = [w, h, 0., 0.];
                    for q in quad.as_chunks::<2>().0 {
                        let [x, y] = screen.point(q[0], q[1]);
                        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
                    }
                    entry.boxes.push([
                        b[0].max(bounds[0]),
                        b[1].max(bounds[1]),
                        b[2].min(bounds[2]),
                        b[3].min(bounds[3]),
                    ]);
                }
                entry.boxes.retain_mut(|b| {
                    if b.iter().any(|x| !x.is_finite()) {
                        return false;
                    }
                    *b = [b[0].max(0.), b[1].max(0.), b[2].min(w), b[3].min(h)];
                    b[0] < b[2] && b[1] < b[3]
                });
                regions += entry.boxes.len();
                ensure!(regions <= 512, "リンク領域の上限");
                if entry.boxes.is_empty() {
                    entry.blocked = true;
                }
                let action = FPDFLink_GetAction(link);
                let mut dest = FPDFLink_GetDest(doc, link);
                if !action.is_null() {
                    if FPDFAnnot_HasKey(annot.0, c"Dest".as_ptr()) != 0 {
                        entry.blocked = true
                    }
                    match FPDFAction_GetType(action) {
                        1 => dest = FPDFAction_GetDest(doc, action),
                        3 => {
                            let size = FPDFAction_GetURIPath(doc, action, null_mut(), 0);
                            if (2..=8193).contains(&size) {
                                let mut buf = vec![0u8; size as usize];
                                if FPDFAction_GetURIPath(doc, action, buf.as_mut_ptr().cast(), size)
                                    == size
                                    && buf.pop() == Some(0)
                                {
                                    entry.uri = String::from_utf8(buf).unwrap_or_default();
                                }
                            }
                        }
                        _ => entry.blocked = true,
                    }
                }
                if !dest.is_null() {
                    let idx = FPDFDest_GetDestPageIndex(doc, dest);
                    if idx >= 0 && (idx as usize) < self.sizes.len() && entry.uri.is_empty() {
                        entry.dest = Some(idx as usize + 1)
                    } else {
                        entry.blocked = true
                    }
                }
                entries.push(entry);
            }
        }
        let can_read = self.extract && !self.protected;
        if can_read && (all || entries.iter().any(|l| !l.uri.is_empty())) {
            let text = label_text(p, screen, &mut entries, all)?;
            if all {
                notes.extend(crate::safety::inspect_text(&text))
            }
        }
        let mut links = Vec::new();
        for (i, l) in entries.iter().enumerate() {
            let overlaps = entries.iter().enumerate().any(|(j, r)| {
                i != j
                    && l.boxes
                        .iter()
                        .any(|&a| r.boxes.iter().any(|&b| intersects(a, b)))
            });
            let label = if l.ambiguous { "" } else { &l.label };
            let mut item = if overlaps || l.blocked {
                json!({"level":3,"notes":["重複・非表示・追加動作・未対応のリンク"]})
            } else if let Some(page) = l.dest {
                json!({"level":0,"notes":[],"dest":page})
            } else if !can_read {
                json!({"level":3,"notes":["文書の権限により未確認"]})
            } else {
                crate::safety::assess(label, &l.uri)
            };
            if can_read {
                item["label"] = json!(label)
            }
            item["boxes"] = json!(l.boxes);
            links.push(item);
        }
        if !all && !self.protected {
            self.last_display.replace(Some((n, pg)));
        }
        Ok(json!({"links":links,"notes":notes}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(annotations: &str, text: &str) -> Result<Document> {
        let stream = format!("BT /F1 14 Tf 20 80 Td {text} ET\n");
        let entries = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 240 120] /Resources << /Font << /F1 4 0 R >> >> /Annots [{annotations}] /Contents 5 0 R >>"
            ),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
            format!("<< /Length {} >>\nstream\n{stream}endstream", stream.len()),
        ];
        let mut bytes = "%PDF-1.7\n".to_owned();
        let mut table = "xref\n0 6\n0000000000 65535 f \n".to_owned();
        for (i, entry) in entries.iter().enumerate() {
            table.push_str(&format!("{:010} 00000 n \n", bytes.len()));
            bytes.push_str(&format!("{} 0 obj\n{entry}\nendobj\n", i + 1));
        }
        bytes.push_str(&format!(
            "{table}trailer\n<< /Root 1 0 R /Size 6 >>\nstartxref\n{}\n%%EOF\n",
            bytes.len()
        ));
        Document::from_bytes(bytes.into_bytes())
    }
    const EXTERNAL: &str = "<< /Type /Annot /Subtype /Link /Rect [17 76 152 98] /A << /S /URI /URI (https://other.test/pay) >> >>";
    const INTERNAL: &str =
        "<< /Type /Annot /Subtype /Link /Rect [17 76 152 98] /Dest [3 0 R /Fit] >>";
    #[test]
    fn link_targets_and_geometry() -> Result<()> {
        let normal = sample(EXTERNAL, "(example.test) Tj")?;
        let inspected = normal.inspect_links(1, false)?;
        let link = &inspected["links"][0];
        assert_eq!(link["level"], 2);
        assert_eq!(link["label"], "example.test");
        assert_eq!(link["boxes"][0], json!([17., 22., 152., 44.]));
        let transparent = sample(EXTERNAL, "3 Tr (other.test) Tj")?;
        let r = transparent.inspect_links(1, false)?;
        assert_eq!(r["links"][0]["label"], "");
        assert_eq!(r["links"][0]["level"], 1);
        let internal = sample(INTERNAL, "(page) Tj")?;
        assert_eq!(internal.inspect_links(1, false)?["links"][0]["dest"], 1);
        let overlap = sample(&format!("{EXTERNAL} {INTERNAL}"), "(example.test) Tj")?;
        let result = overlap.inspect_links(1, false)?;
        assert_eq!(result["links"].as_array().unwrap().len(), 2);
        for item in result["links"].as_array().unwrap() {
            assert_eq!(item["level"], 3);
            assert!(item["url"].is_null() && item["dest"].is_null())
        }
        Ok(())
    }
    #[test]
    fn safety_page_latency() -> Result<()> {
        let blank = sample("", "(example.test) Tj")?;
        let linked = sample(EXTERNAL, "(example.test) Tj")?;
        for (doc, count) in [(&blank, 0), (&linked, 1)] {
            let mut times = Vec::new();
            for _ in 0..100 {
                let t = std::time::Instant::now();
                let result = doc.inspect_links(1, false)?;
                times.push(t.elapsed().as_micros());
                assert_eq!(result["links"].as_array().unwrap().len(), count);
            }
            times.sort();
            eprintln!(
                "100 runs us / {count} links median {} p95 {}",
                times[49], times[94]
            );
        }
        Ok(())
    }
}
