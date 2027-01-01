//! PDFium edit API. All handles and any pages derived from them are local to
//! the single PDF worker. Native objects own their memory until insertion.
use super::*;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, ffi::CString, fmt::Write as _, mem::ManuallyDrop};
use subsetter::GlyphRemapper;

#[path = "figures.rs"]
mod figures;
#[path = "pdf_safety.rs"]
mod pdf_safety;
#[path = "placed_text.rs"]
mod placed_text;
pub(crate) use placed_text::PlacedGlyph;

type H = Handle;
type BoxPt = [f32; 4];
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Matrix {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}
#[repr(C)]
struct Writer {
    version: i32,
    put: unsafe extern "C" fn(*mut Writer, *const u8, u32) -> i32,
    bytes: Vec<u8>,
}
unsafe extern "C" fn put(w: *mut Writer, p: *const u8, count: u32) -> i32 {
    if count == 0 {
        return 1;
    }
    if w.is_null() || p.is_null() {
        return 0;
    }
    // PDFium calls synchronously with this Writer as its FPDF_FILEWRITE prefix.
    let data = unsafe { &mut (*w).bytes };
    if data.len() + count as usize > MAX_BYTES as usize || data.try_reserve(count as usize).is_err()
    {
        return 0;
    }
    data.extend_from_slice(unsafe { std::slice::from_raw_parts(p, count as usize) });
    1
}
unsafe extern "C" {
    fn FPDF_SaveAsCopy(doc: H, writer: *mut c_void, flags: u32) -> i32;
    fn FPDF_CreateNewDocument() -> H;
    fn FPDFPage_New(doc: H, n: i32, w: f64, h: f64) -> H;
    fn FPDFPage_Delete(doc: H, n: i32);
    fn FPDF_ImportPagesByIndex(dst: H, src: H, indices: *const i32, n: u32, at: i32) -> i32;
    fn FPDF_MovePages(doc: H, indices: *const i32, n: u32, at: i32) -> i32;
    fn FPDFPage_GetRotation(page: H) -> i32;
    fn FPDFPage_SetRotation(page: H, quarters: i32);
    fn FPDFPage_SetCropBox(page: H, left: f32, bottom: f32, right: f32, top: f32);
    fn FPDF_DeviceToPage(
        page: H,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        r: i32,
        u: i32,
        v: i32,
        a: *mut f64,
        b: *mut f64,
    ) -> i32;
    fn FPDFText_LoadPage(page: H) -> H;
    fn FPDFText_ClosePage(t: H);
    fn FPDFText_CountChars(t: H) -> i32;
    fn FPDFText_GetUnicode(t: H, i: i32) -> u32;
    fn FPDFText_GetTextObject(text: H, index: i32) -> H;
    fn FPDFText_GetCharBox(
        t: H,
        i: i32,
        l: *mut f64,
        r: *mut f64,
        b: *mut f64,
        top: *mut f64,
    ) -> i32;
    fn FPDFPage_CountObjects(page: H) -> i32;
    fn FPDFPage_GetObject(page: H, i: i32) -> H;
    fn FPDFPageObj_GetType(object: H) -> i32;
    fn FPDFPageObj_GetIsActive(object: H, active: *mut i32) -> i32;
    fn FPDFPageObj_GetBounds(object: H, l: *mut f32, b: *mut f32, r: *mut f32, t: *mut f32) -> i32;
    fn FPDFPageObj_GetMatrix(object: H, m: *mut Matrix) -> i32;
    fn FPDFPageObj_SetMatrix(object: H, m: *const Matrix) -> i32;
    fn FPDFPageObj_SetFillColor(object: H, r: u32, g: u32, b: u32, a: u32) -> i32;
    fn FPDFPageObj_GetFillColor(
        object: H,
        r: *mut u32,
        g: *mut u32,
        b: *mut u32,
        a: *mut u32,
    ) -> i32;
    fn FPDFPageObj_GetStrokeColor(
        object: H,
        r: *mut u32,
        g: *mut u32,
        b: *mut u32,
        a: *mut u32,
    ) -> i32;
    fn FPDFPageObj_CreateNewRect(x: f32, y: f32, w: f32, h: f32) -> H;
    fn FPDFPath_SetDrawMode(o: H, fill: i32, stroke: i32) -> i32;
    fn FPDFPage_RemoveObject(page: H, object: H) -> i32;
    fn FPDFPage_InsertObject(page: H, object: H) -> i32;
    fn FPDFPage_InsertObjectAtIndex(page: H, object: H, index: usize) -> i32;
    fn FPDFPageObj_Destroy(object: H);
    fn FPDFPage_GenerateContent(page: H) -> i32;
    fn FPDFPage_CreateAnnot(page: H, subtype: i32) -> H;
    fn FPDFPage_CloseAnnot(annot: H);
    fn FPDFAnnot_SetRect(annot: H, rect: *const [f32; 4]) -> i32;
    fn FPDFAnnot_SetFlags(annot: H, flags: i32) -> i32;
    fn FPDFAnnot_AppendObject(annot: H, obj: H) -> i32;
    fn FPDFTextObj_GetText(obj: H, t: H, out: *mut u16, bytes: u32) -> u32;
    fn FPDFTextObj_GetTextRenderMode(obj: H) -> i32;
    fn FPDFTextObj_GetFont(obj: H) -> H;
    fn FPDFFont_GetBaseFontName(font: H, buffer: *mut c_char, length: usize) -> usize;
    fn FPDFText_LoadCidType2Font(
        doc: H,
        data: *const u8,
        len: u32,
        unicode: *const c_char,
        cid: *const u8,
        cid_len: u32,
    ) -> H;
    fn FPDFFont_Close(font: H);
    fn FPDFPageObj_CreateTextObj(doc: H, font: H, size: f32) -> H;
    fn FPDFText_SetCharcodes(object: H, codes: *const u32, len: usize) -> i32;
    fn FPDFTextObj_SetTextRenderMode(obj: H, mode: i32) -> i32;
    fn FPDFPageObj_NewImageObj(doc: H) -> H;
    fn FPDFImageObj_SetBitmap(pages: *const H, n: i32, obj: H, bmp: H) -> i32;
}
struct NewDoc(H);
impl Drop for NewDoc {
    fn drop(&mut self) {
        unsafe { FPDF_CloseDocument(self.0) }
    }
}
struct TextPage(H);
struct Annotation(H);
impl Drop for Annotation {
    fn drop(&mut self) {
        unsafe { FPDFPage_CloseAnnot(self.0) }
    }
}
impl Drop for TextPage {
    fn drop(&mut self) {
        unsafe { FPDFText_ClosePage(self.0) }
    }
}
struct Owned(H);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { FPDFPageObj_Destroy(self.0) }
    }
}
fn valid(h: H) -> Result<H> {
    ensure!(!h.is_null(), "PDF内のオブジェクトを取得できません。");
    Ok(h)
}
fn ok(ret: i32) -> Result<()> {
    ensure!(
        ret != 0,
        "PDFの編集に失敗しました。元の文書は変更されていません。"
    );
    Ok(())
}
impl Owned {
    fn insert(self, page: H) -> Result<()> {
        // FPDFPage_InsertObject consumes the object also on failure.
        let obj = ManuallyDrop::new(self);
        unsafe { ok(FPDFPage_InsertObject(page, obj.0)) }
    }
}
fn save(doc: H) -> Result<Vec<u8>> {
    let mut w = Writer {
        version: 1,
        put,
        bytes: Vec::new(),
    };
    unsafe {
        ok(FPDF_SaveAsCopy(doc, (&mut w as *mut Writer).cast(), 2))?;
    }
    ensure!(w.bytes.starts_with(b"%PDF-"), "保存結果を確認できません。");
    Ok(w.bytes)
}

impl Matrix {
    fn from_page(page: H, w: f32, h: f32) -> Result<Self> {
        fn convert(page: H, x: i32, y: i32) -> Result<[f32; 2]> {
            let (mut u, mut v) = (0., 0.);
            unsafe {
                ok(FPDF_DeviceToPage(
                    page, 0, 0, 10000, 10000, 0, x, y, &mut u, &mut v,
                ))?;
            }
            ensure!(
                u.is_finite() && v.is_finite(),
                "ページの変換行列が不正です。"
            );
            Ok([u as f32, v as f32])
        }
        let [e, f] = convert(page, 0, 0)?;
        let [x1, y1] = convert(page, 10000, 0)?;
        let [x2, y2] = convert(page, 0, 10000)?;
        let m = Self {
            a: (x1 - e) / w,
            b: (y1 - f) / w,
            c: (x2 - e) / h,
            d: (y2 - f) / h,
            e,
            f,
        };
        ensure!(
            (m.a * m.d - m.b * m.c).abs() > 1e-6,
            "ページの座標が不正です。"
        );
        Ok(m)
    }
    fn inv(self) -> Self {
        let det = self.a * self.d - self.b * self.c;
        let (a, b, c, d) = (self.d / det, -self.b / det, -self.c / det, self.a / det);
        Self {
            a,
            b,
            c,
            d,
            e: -a * self.e - c * self.f,
            f: -b * self.e - d * self.f,
        }
    }
    fn point(self, x: f32, y: f32) -> [f32; 2] {
        [
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        ]
    }
    fn rect(self, [l, t, r, b]: BoxPt) -> BoxPt {
        let [x, y] = self.point(l, t);
        let [u, v] = self.point(r, b);
        [x.min(u), y.min(v), x.max(u), y.max(v)]
    }
    fn then(self, m: Self) -> Self {
        let [e, f] = m.point(self.e, self.f);
        Self {
            a: m.a * self.a + m.c * self.b,
            b: m.b * self.a + m.d * self.b,
            c: m.a * self.c + m.c * self.d,
            d: m.b * self.c + m.d * self.d,
            e,
            f,
        }
    }
}
fn bounds(o: H) -> Result<BoxPt> {
    let (mut l, mut b, mut r, mut t) = (0., 0., 0., 0.);
    unsafe {
        ok(FPDFPageObj_GetBounds(o, &mut l, &mut b, &mut r, &mut t))?;
    }
    ensure!(
        [l, b, r, t].iter().all(|f| f.is_finite()),
        "オブジェクトの座標が不正です。"
    );
    Ok([l, b, r, t])
}

#[derive(Serialize)]
pub struct Element {
    pub(crate) id: i32,
    pub(crate) kind: &'static str,
    pub(crate) bbox: BoxPt,
    pub(crate) text: String,
    pub(crate) hidden: bool,
}
#[derive(Serialize)]
pub struct Content {
    pub text: String,
    pub(crate) boxes: Vec<Option<BoxPt>>,
    pub(crate) objects: Vec<Element>,
    #[serde(skip)]
    coverage: Vec<SearchArea>,
}

// A glyph identifies a substring of a mixed OCR word. Invisible object
// bounds additionally cover inter-glyph gaps, without counting text twice.
pub(crate) struct SearchArea {
    pub bbox: BoxPt,
    pub glyph: Option<(char, Option<usize>)>,
    // Only the OCR review pane requests paint data. It must never determine
    // which text is searchable or which spans are eligible for insertion.
    pub paint: Option<TextPaint>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TextPaint {
    Visible,
    Invisible,
    Unknown,
}

// Describes PDF drawing instructions, not the author or origin of a text
// layer. An invisible text object can come from any OCR tool or PDF producer.
fn text_paint(obj: H) -> TextPaint {
    if obj.is_null() {
        return TextPaint::Unknown;
    }
    // The object is borrowed from the current text page.
    unsafe {
        let mode = FPDFTextObj_GetTextRenderMode(obj);
        if mode == 3 {
            return TextPaint::Invisible;
        }
        let mut active = 0;
        if !matches!(mode, 0..=2 | 4..=6)
            || FPDFPageObj_GetIsActive(obj, &mut active) == 0
            || active == 0
        {
            return TextPaint::Unknown;
        }
        let mut unknown = false;
        for stroke in [false, true] {
            let color = match (stroke, mode) {
                (false, 0 | 2 | 4 | 6) => FPDFPageObj_GetFillColor,
                (true, 1 | 2 | 5 | 6) => FPDFPageObj_GetStrokeColor,
                _ => continue,
            };
            let (mut r, mut g, mut b, mut a) = (0, 0, 0, 0);
            if color(obj, &mut r, &mut g, &mut b, &mut a) == 0 {
                unknown = true;
            } else if a > 0 {
                return TextPaint::Visible;
            }
        }
        if unknown {
            TextPaint::Unknown
        } else {
            TextPaint::Invisible
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ContentMode {
    Text,
    Selection,
    Editor,
    OcrCoverage,
    OcrReview,
}

impl Document {
    pub(super) fn nth(&self, n: usize) -> Result<Page> {
        self.points(n)?;
        if let Some((number, page)) = self.last_display.take()
            && n == number
        {
            return Ok(page);
        }
        Ok(Page(
            NonNull::new(unsafe { FPDF_LoadPage(self.handle.as_ptr(), n as i32 - 1) })
                .context("ページを読み込めません。")?,
        ))
    }
    // Recognition is always performed on the whole rendered page. Only the
    // later decision to add searchable text uses these page-space positions.
    pub fn searchable_areas(&self, n: usize) -> Result<Vec<SearchArea>> {
        Ok(self.read_content(n, ContentMode::OcrCoverage)?.coverage)
    }
    pub fn review_areas(&self, n: usize) -> Result<Vec<SearchArea>> {
        Ok(self.read_content(n, ContentMode::OcrReview)?.coverage)
    }
    pub fn content(&self, n: usize, detail: bool) -> Result<Content> {
        self.read_content(
            n,
            if detail {
                ContentMode::Editor
            } else {
                ContentMode::Text
            },
        )
    }
    // Search highlights and selectable text need character positions only.
    // Request the text objects separately when entering the editor.
    pub fn selection(&self, n: usize) -> Result<Content> {
        self.read_content(n, ContentMode::Selection)
    }
    // A content editor without copy permission gets selectable geometry
    // only. No source text, hidden OCR layer or character data is returned.
    pub fn edit_bounds(&self, n: usize) -> Result<Content> {
        ensure!(
            self.print_only() && self.rights.content,
            "本文の編集は許可されていません。"
        );
        let [w, h] = self.points(n)?;
        let page = self.nth(n)?;
        let p = page.0.as_ptr();
        let screen = Matrix::from_page(p, w, h)?.inv();
        let mut objects = Vec::new();
        unsafe {
            let count = FPDFPage_CountObjects(p);
            ensure!(
                (0..=100_000).contains(&count),
                "オブジェクト数が上限を超えています。"
            );
            for id in 0..count {
                let obj = valid(FPDFPage_GetObject(p, id))?;
                if FPDFPageObj_GetType(obj) == 1
                    && FPDFTextObj_GetTextRenderMode(obj) != 3
                    && let Ok(bb) = bounds(obj)
                {
                    objects.push(Element {
                        id,
                        kind: "text",
                        bbox: screen.rect(bb),
                        text: String::new(),
                        hidden: false,
                    });
                }
            }
        }
        Ok(Content {
            text: String::new(),
            boxes: Vec::new(),
            objects,
            coverage: Vec::new(),
        })
    }
    fn read_content(&self, n: usize, mode: ContentMode) -> Result<Content> {
        ensure!(self.extract, "この文書のコピーは許可されていません。");
        let [w, h] = self.points(n)?;
        let pg = self.nth(n)?;
        let p = pg.0.as_ptr();
        let to_screen = Matrix::from_page(p, w, h)?.inv();
        let mut out = Content {
            text: String::new(),
            boxes: Vec::new(),
            objects: Vec::new(),
            coverage: Vec::new(),
        };
        // The text and individual object handles borrow this page.
        unsafe {
            let text = TextPage(valid(FPDFText_LoadPage(p))?);
            let count = FPDFText_CountChars(text.0);
            ensure!(
                (0..=500_000).contains(&count),
                "文字数が多すぎるため処理できません。"
            );
            let review = mode == ContentMode::OcrReview;
            let for_ocr = review || mode == ContentMode::OcrCoverage;
            let mut owners = std::collections::HashMap::new();
            let mut paints = std::collections::HashMap::new();
            if mode == ContentMode::Editor || (for_ocr && count > 0) {
                let count = FPDFPage_CountObjects(p);
                ensure!(
                    (0..=100_000).contains(&count),
                    "オブジェクト数が上限を超えています。"
                );
                let mut budget = 2_000_000;
                for id in 0..count {
                    let obj = valid(FPDFPage_GetObject(p, id))?;
                    // Images have their own traversal, independent of the text layer.
                    if FPDFPageObj_GetType(obj) != 1 {
                        continue;
                    }
                    let hidden = FPDFTextObj_GetTextRenderMode(obj) == 3;
                    if for_ocr {
                        owners.insert(obj, id as usize);
                        if !hidden {
                            continue;
                        }
                    }
                    let Ok(bb) = bounds(obj) else { continue };
                    let source = {
                        let size = FPDFTextObj_GetText(obj, text.0, null_mut(), 0);
                        if !(4..=budget).contains(&size) {
                            continue;
                        }
                        budget -= size;
                        let mut buf = vec![0; (size as usize).div_ceil(2)];
                        if FPDFTextObj_GetText(obj, text.0, buf.as_mut_ptr(), size) != size {
                            continue;
                        }
                        String::from_utf16_lossy(&buf)
                            .trim_end_matches('\0')
                            .to_owned()
                    };
                    if for_ocr {
                        if !source.trim().is_empty() {
                            // A fitted invisible object also covers spaces between its glyphs.
                            out.coverage.push(SearchArea {
                                bbox: to_screen.rect(bb),
                                glyph: None,
                                paint: review.then_some(TextPaint::Invisible),
                            });
                        }
                        continue;
                    }
                    out.objects.push(Element {
                        id,
                        kind: "text",
                        bbox: to_screen.rect(bb),
                        text: source,
                        hidden,
                    });
                }
            }
            if for_ocr {
                out.coverage.reserve(count as usize);
            } else {
                out.text.reserve(count as usize);
                if mode != ContentMode::Text {
                    out.boxes.reserve(count as usize)
                }
            }
            for index in 0..count {
                let Some(ch) = char::from_u32(FPDFText_GetUnicode(text.0, index)) else {
                    continue;
                };
                if ch == '\0' || ch == '\r' {
                    continue;
                }
                if !for_ocr {
                    out.text.push(ch)
                }
                if mode != ContentMode::Text {
                    let (mut l, mut r, mut b, mut t) = (0., 0., 0., 0.);
                    let pos = if FPDFText_GetCharBox(text.0, index, &mut l, &mut r, &mut b, &mut t)
                        != 0
                    {
                        Some(to_screen.rect([l as f32, b as f32, r as f32, t as f32]))
                    } else {
                        None
                    };
                    if for_ocr {
                        if !ch.is_whitespace()
                            && !ch.is_control()
                            && ch != char::REPLACEMENT_CHARACTER
                            && let Some(bbox) = pos
                        {
                            let obj = FPDFText_GetTextObject(text.0, index);
                            let object = owners.get(&obj).copied();
                            // Also handles glyphs in nested forms, which have
                            // no top-level object ID for editing.
                            let paint = review
                                .then(|| *paints.entry(obj).or_insert_with(|| text_paint(obj)));
                            out.coverage.push(SearchArea {
                                bbox,
                                glyph: Some((ch, object)),
                                paint,
                            });
                        }
                    } else {
                        out.boxes.extend(std::iter::repeat_n(pos, ch.len_utf16()));
                    }
                }
            }
        }
        Ok(out)
    }
}

// The document gets only the glyphs actually used in this operation. Each
// Unicode scalar gets a distinct CID, including characters sharing a glyph.
struct Font {
    font: H,
    codes: BTreeMap<char, u32>,
}
impl Drop for Font {
    fn drop(&mut self) {
        unsafe { FPDFFont_Close(self.font) }
    }
}
impl Font {
    fn for_lines(doc: H, lines: &[Overlay]) -> Result<Self> {
        let fonts = std::path::PathBuf::from(
            std::env::var_os("WINDIR").context("Windows フォルダーが見つかりません。")?,
        )
        .join("Fonts");
        let mut last = String::new();
        for file in [
            "meiryo.ttc",
            "YuGothM.ttc",
            "msgothic.ttc",
            "BIZ-UDGothicR.ttc",
            "arial.ttf",
        ] {
            let Ok(data) = std::fs::read(fonts.join(file)) else {
                continue;
            };
            match Self::new(doc, &data, lines) {
                Ok(font) => return Ok(font),
                Err(e) => last = e.to_string(),
            }
        }
        bail!("日本語の埋め込み用フォントを利用できません。{last}")
    }
    fn new(doc: H, data: &[u8], lines: &[Overlay]) -> Result<Self> {
        use ttf_parser::{Face, Permissions};
        let face =
            Face::parse(data, 0).map_err(|_| anyhow::anyhow!("フォントを読み込めません。"))?;
        ensure!(
            matches!(
                face.permissions(),
                Some(Permissions::Installable | Permissions::Editable)
            ) && face.is_subsetting_allowed()
                && face.is_outline_embedding_allowed(),
            "フォントの使用条件を確認してください。"
        );
        let mut chars = BTreeMap::<char, bool>::new();
        for line in lines {
            for ch in line.text.chars() {
                ensure!(!ch.is_control(), "1行ごとに文字を入力してください。");
                *chars.entry(ch).or_default() |= line.visible;
            }
        }
        ensure!(
            !chars.is_empty() && chars.len() <= 32000,
            "文字を確認してください。"
        );
        let mut remap = GlyphRemapper::new();
        let mut codes = BTreeMap::new();
        let mut map = vec![0, 0];
        let mut entries = Vec::new();
        for (ch, visible) in chars {
            let mut glyph = face.glyph_index(ch);
            if !visible && glyph.is_none() {
                glyph = face.glyph_index('□').or_else(|| face.glyph_index('?'));
            }
            let glyph = glyph.with_context(|| format!("「{ch}」を表示できません。"))?;
            let gid = remap.remap(glyph.0);
            let cid = (codes.len() + 1) as u32;
            codes.insert(ch, cid);
            map.extend_from_slice(&gid.to_be_bytes());
            let unicode = ch
                .encode_utf16(&mut [0; 2])
                .iter()
                .map(|u| format!("{u:04X}"))
                .collect::<String>();
            entries.push(format!("<{cid:04X}> <{unicode}>\n"));
        }
        let mut file = subsetter::subset(data, 0, &remap)
            .map_err(|e| anyhow::anyhow!("フォントを準備できません。{e:?}"))?;
        let mut cmap = String::from(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /PDF-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
        );
        for chunk in entries.chunks(100) {
            writeln!(cmap, "{} beginbfchar", chunk.len())?;
            for entry in chunk {
                cmap.push_str(entry);
            }
            cmap.push_str("endbfchar\n");
        }
        cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
        let ps_name = face
            .names()
            .into_iter()
            .find(|n| n.name_id == ttf_parser::name_id::POST_SCRIPT_NAME)
            .and_then(|n| n.to_string())
            .unwrap_or_else(|| "PDFSubset".into());
        crate::font::label(&mut file, &cmap, &ps_name)?;
        let name = CString::new(cmap)?;
        let font = unsafe {
            valid(FPDFText_LoadCidType2Font(
                doc,
                file.as_ptr(),
                file.len() as u32,
                name.as_ptr(),
                map.as_ptr(),
                map.len() as u32,
            ))?
        };
        Ok(Self { font, codes })
    }
    fn put(&self, doc: H, p: H, transform: Matrix, line: &Overlay) -> Result<()> {
        if line.cover && line.visible {
            let [l, bot, right, top] = transform.rect(line.bbox);
            unsafe {
                let bg = Owned(valid(FPDFPageObj_CreateNewRect(
                    l,
                    bot,
                    right - l,
                    top - bot,
                ))?);
                ok(FPDFPageObj_SetFillColor(bg.0, 255, 255, 255, 255))?;
                ok(FPDFPath_SetDrawMode(bg.0, 2, 0))?;
                bg.insert(p)?;
            }
        }
        self.text_object(doc, transform, line)?.insert(p)
    }
    fn text_object(&self, doc: H, transform: Matrix, line: &Overlay) -> Result<Owned> {
        let [x, y, r, b] = line.bbox;
        let codes: Vec<u32> = line.text.chars().map(|ch| self.codes[&ch]).collect();
        ensure!(codes.len() <= 12000, "1行が長すぎます。");
        unsafe {
            let obj = Owned(valid(FPDFPageObj_CreateTextObj(doc, self.font, 12.0))?);
            ok(FPDFText_SetCharcodes(obj.0, codes.as_ptr(), codes.len()))?;
            if !line.visible {
                // PDF text rendering mode 3 already paints neither fill nor
                // stroke. Do not override the default graphics state with
                // another zero-opacity state that can be pruned on re-edit.
                ok(FPDFTextObj_SetTextRenderMode(obj.0, 3))?;
            } else {
                let [r, g, b] = line.color.unwrap_or([22, 27, 34]);
                ok(FPDFPageObj_SetFillColor(
                    obj.0,
                    r.into(),
                    g.into(),
                    b.into(),
                    255,
                ))?;
            }
            let [l, bot, right, top] = bounds(obj.0)?;
            let angle = line.angle.rem_euclid(360);
            let (w, h) = if angle % 180 == 0 {
                (r - x, b - y)
            } else {
                (b - y, r - x)
            };
            let (sx, sy) = (w / (right - l).max(0.01), h / (top - bot).max(0.01));
            let fit = Matrix {
                a: sx,
                d: -sy,
                e: -l * sx,
                f: top * sy,
                ..Default::default()
            };
            let turn = match angle {
                0 => Matrix {
                    a: 1.,
                    d: 1.,
                    e: x,
                    f: y,
                    ..Default::default()
                },
                90 => Matrix {
                    c: -1.,
                    b: 1.,
                    e: r,
                    f: y,
                    ..Default::default()
                },
                180 => Matrix {
                    a: -1.,
                    d: -1.,
                    e: r,
                    f: b,
                    ..Default::default()
                },
                270 => Matrix {
                    c: 1.,
                    b: -1.,
                    e: x,
                    f: b,
                    ..Default::default()
                },
                _ => bail!("文字の向きが不正です。"),
            };
            ok(FPDFPageObj_SetMatrix(
                obj.0,
                &fit.then(turn).then(transform),
            ))?;
            Ok(obj)
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Overlay {
    pub page: usize,
    pub bbox: BoxPt,
    pub text: String,
    #[serde(default)]
    pub angle: i32,
    #[serde(default)]
    pub visible: bool,
    #[serde(default)]
    pub cover: bool,
    #[serde(default)]
    pub color: Option<[u8; 3]>,
    #[serde(default)]
    pub replace: Option<i32>,
    // Only the worker can choose an existing neighbour for a split word.
    #[serde(skip)]
    pub insert_at: Option<usize>,
}
pub(crate) fn validate_box(size: [f32; 2], [x, y, r, b]: BoxPt) -> Result<()> {
    ensure!(
        x >= -1.
            && y >= -1.
            && r <= size[0] + 1.
            && b <= size[1] + 1.
            && r - x >= 0.2
            && b - y >= 0.2,
        "範囲がページ内に収まっていません。"
    );
    Ok(())
}

impl Overlay {
    // A CropBox clips the original object. Replacing it in place must keep
    // the entire source frame, including the part outside the visible page.
    pub(crate) fn validate_frame([l, t, r, b]: BoxPt, rows: usize) -> Result<()> {
        let width = r - l;
        let height = (b - t) / rows as f32;
        ensure!(
            (1..=100_000).contains(&rows)
                && width.is_finite()
                && height.is_finite()
                && width >= 0.2
                && height >= 0.2,
            "文字の行数か範囲を確認してください。"
        );
        Ok(())
    }

    pub(crate) fn row_box([l, t, r, b]: BoxPt, row: usize, rows: usize) -> BoxPt {
        let height = (b - t) / rows as f32;
        let edge = |i| if i == rows { b } else { t + i as f32 * height };
        [l, edge(row), r, edge(row + 1)]
    }
}

fn validate_text_boxes(p: H, size: [f32; 2], screen: Matrix, lines: &[&Overlay]) -> Result<()> {
    for group in lines.chunk_by(|a, b| a.replace.is_some() && a.replace == b.replace) {
        if group[0].replace.is_some() && group.iter().all(|l| l.text.trim().is_empty()) {
            // remove() checks the page-local ID and object type. No placement.
            continue;
        }
        if let Err(error) = group.iter().try_for_each(|l| validate_box(size, l.bbox)) {
            let Some(id) = group[0].replace else {
                return Err(error);
            };
            // Re-read the worker's own copy before removing anything. A raw
            // batch must match this exact frame (or its equal-height rows).
            let source = screen.rect(bounds(get_object(p, id, 1)?)?);
            Overlay::validate_frame(source, group.len())?;
            for (i, line) in group.iter().enumerate() {
                if line.cover || line.bbox != Overlay::row_box(source, i, group.len()) {
                    return Err(error);
                }
            }
        }
    }
    Ok(())
}

fn get_object(p: H, id: i32, kind: i32) -> Result<H> {
    unsafe {
        ensure!(
            (0..FPDFPage_CountObjects(p)).contains(&id),
            "選択位置を確認してください。"
        );
        let o = valid(FPDFPage_GetObject(p, id))?;
        ensure!(FPDFPageObj_GetType(o) == kind, "選択内容が変わりました。");
        Ok(o)
    }
}
fn remove(p: H, id: i32, kind: i32) -> Result<()> {
    let obj = get_object(p, id, kind)?;
    unsafe {
        ok(FPDFPage_RemoveObject(p, obj))?;
        FPDFPageObj_Destroy(obj);
    }
    Ok(())
}

// 0.1.0 applied both Tr=3 and a separate zero-alpha graphics state. PDFium
// can prune the old stream's initial graphics state on the next edit.
// Re-emit only the editor's own invisible spans in the affected draft page.
fn normalize_legacy_text(page: H) -> Result<()> {
    unsafe {
        let count = FPDFPage_CountObjects(page);
        ensure!(
            (0..=100_000).contains(&count),
            "オブジェクト数が上限を超えています。"
        );
        for i in 0..count {
            let obj = FPDFPage_GetObject(page, i);
            if obj.is_null()
                || FPDFPageObj_GetType(obj) != 1
                || FPDFTextObj_GetTextRenderMode(obj) != 3
            {
                continue;
            }
            let (mut r, mut g, mut b, mut a) = (0, 0, 0, 255);
            if FPDFPageObj_GetFillColor(obj, &mut r, &mut g, &mut b, &mut a) == 0
                || (r, g, b, a) != (0, 0, 0, 0)
            {
                continue;
            }
            // The text object retains ownership of this font.
            let font = FPDFTextObj_GetFont(obj);
            if font.is_null() {
                continue;
            }
            let mut buf = [0u8; 64];
            let n = FPDFFont_GetBaseFontName(font, buf.as_mut_ptr().cast(), buf.len());
            if (1..=buf.len()).contains(&n) && crate::font::is_editor_subset(&buf[..n - 1]) {
                ok(FPDFPageObj_SetFillColor(obj, 0, 0, 0, 255))?;
            }
        }
    }
    Ok(())
}

impl Document {
    /// A printable stamp annotation has its own appearance. Never insert an
    /// annotation-only user's text into the page's content stream.
    pub fn print_notes(&mut self, lines: &[Overlay]) -> Result<()> {
        ensure!(
            self.print_only() && self.rights.annotate,
            "注釈の追加は許可されていません。"
        );
        let doc = self.handle.as_ptr();
        let font = Font::for_lines(doc, lines)?;
        let n = lines.first().context("注釈を入力してください。")?.page;
        let page = self.nth(n)?;
        let p = page.0.as_ptr();
        let size = self.points(n)?;
        let transform = Matrix::from_page(p, size[0], size[1])?;
        for line in lines.iter().filter(|line| !line.text.trim().is_empty()) {
            ensure!(
                line.visible && line.page == n && line.replace.is_none() && !line.cover,
                "注釈の指定が不正です。"
            );
            validate_box(size, line.bbox)?;
            let [l, b, r, t] = transform.rect(line.bbox);
            let obj = font.text_object(doc, transform, line)?;
            // SAFETY: FS_RECTF is four floats in left,top,right,bottom
            // order. On success PDFium transfers the object to the stamp.
            unsafe {
                let stamp = Annotation(valid(FPDFPage_CreateAnnot(p, 13))?);
                ok(FPDFAnnot_SetRect(stamp.0, &[l, t, r, b]))?;
                ok(FPDFAnnot_SetFlags(stamp.0, 4))?;
                ok(FPDFAnnot_AppendObject(stamp.0, obj.0))?;
                std::mem::forget(obj);
            }
        }
        Ok(())
    }

    pub fn print_text(&mut self, lines: &[Overlay]) -> Result<()> {
        ensure!(
            self.print_only() && self.rights.content,
            "本文の編集は許可されていません。"
        );
        self.apply_text(lines, &BTreeMap::new())
    }

    pub fn overlay(&self, lines: &[Overlay], turns: &BTreeMap<usize, i32>) -> Result<Vec<u8>> {
        ensure!(!self.protected, "保護された文書は表示専用です。");
        self.apply_text(lines, turns)?;
        save(self.handle.as_ptr())
    }

    fn apply_text(&self, lines: &[Overlay], turns: &BTreeMap<usize, i32>) -> Result<()> {
        ensure!(
            lines.len() <= 100_000 && (!lines.is_empty() || !turns.is_empty()),
            "反映する文字がありません。"
        );
        let doc = self.handle.as_ptr();
        let mut by_page = BTreeMap::<usize, Vec<&Overlay>>::new();
        for l in lines {
            self.points(l.page)?;
            by_page.entry(l.page).or_default().push(l);
        }
        let font = if lines.iter().any(|l| !l.text.trim().is_empty()) {
            Some(Font::for_lines(doc, lines)?)
        } else {
            None
        };
        for (&n, &angle) in turns {
            ensure!(angle % 90 == 0, "ページの向きが不正です。");
            by_page.entry(n).or_default();
        }
        for (page, group) in by_page {
            let pg = self.nth(page)?;
            let p = pg.0.as_ptr();
            let [w, h] = self.points(page)?;
            let matrix = Matrix::from_page(p, w, h)?;
            if !group.is_empty() {
                validate_text_boxes(p, [w, h], matrix.inv(), &group)?;
                normalize_legacy_text(p)?;
            }
            let mut ids: Vec<_> = group.iter().filter_map(|l| l.replace).collect();
            ids.sort_unstable();
            ids.dedup();
            for idx in ids.into_iter().rev() {
                remove(p, idx, 1)?;
            }
            // Insert missing substrings next to the original text object.
            // Work backwards so later insertions cannot change earlier indices.
            let mut adjacent: Vec<_> = group
                .iter()
                .filter_map(|l| l.insert_at.map(|i| (i, *l)))
                .collect();
            adjacent.sort_by_key(|&(id, _)| id);
            for (index, line) in adjacent.into_iter().rev() {
                let obj = font.as_ref().unwrap().text_object(doc, matrix, line)?;
                // Like InsertObject, InsertObjectAtIndex takes ownership.
                let obj = ManuallyDrop::new(obj);
                unsafe { ok(FPDFPage_InsertObjectAtIndex(p, obj.0, index))? };
            }
            for l in group.iter().filter(|l| l.insert_at.is_none()) {
                if !l.text.trim().is_empty() {
                    font.as_ref().unwrap().put(doc, p, matrix, l)?;
                }
            }
            if !group.is_empty() {
                unsafe {
                    ok(FPDFPage_GenerateContent(p))?;
                }
            }
            if let Some(&turn) = turns.get(&page) {
                unsafe {
                    FPDFPage_SetRotation(
                        p,
                        (FPDFPage_GetRotation(p) + turn.rem_euclid(360) / 90) % 4,
                    );
                }
            }
        }
        Ok(())
    }

    pub fn rewrite(&self) -> Result<Vec<u8>> {
        ensure!(!self.protected, "保護された文書は表示専用です。");
        save(self.handle.as_ptr())
    }
    pub fn output(&self) -> Result<Vec<u8>> {
        ensure!(!self.protected, "保護された文書は表示専用です。");
        Ok(self._bytes.to_vec())
    }
    pub fn pages(&self, cmd: &PageEdit, bytes: Vec<u8>) -> Result<(Vec<u8>, usize)> {
        ensure!(!self.protected, "保護された文書は表示専用です。");
        if let Some(extracted) = self.apply_pages(cmd, bytes)? {
            return Ok((extracted, cmd.pages.len()));
        }
        let count = unsafe { FPDF_GetPageCount(self.handle.as_ptr()) };
        ensure!((1..=MAX_PAGES).contains(&count), "ページ数が範囲外です。");
        Ok((save(self.handle.as_ptr())?, count as usize))
    }
    pub fn print_pages(&mut self, cmd: &PageEdit, bytes: &[u8]) -> Result<()> {
        ensure!(
            self.print_only()
                && self.rights.assemble
                && matches!(
                    cmd.action.as_str(),
                    "move" | "rotate" | "blank" | "insert" | "appendImage" | "delete"
                ),
            "このページ操作は許可されていません。"
        );
        self.apply_pages(cmd, bytes.to_vec())?;
        self.refresh_sizes()
    }
    fn apply_pages(&self, cmd: &PageEdit, bytes: Vec<u8>) -> Result<Option<Vec<u8>>> {
        let count = self.sizes.len();
        let mut used = std::collections::BTreeSet::new();
        for &n in &cmd.pages {
            ensure!(
                n >= 1 && n <= count && used.insert(n),
                "ページ番号または重複を確認してください。"
            );
        }
        let ns: Vec<_> = cmd.pages.iter().map(|n| (*n - 1) as i32).collect();
        ensure!(!ns.is_empty(), "対象ページを選択してください。");
        let doc = self.handle.as_ptr();
        match cmd.action.as_str() {
            "extract" => {
                ensure!(!self.protected, "保護された文書の抽出はできません。");
                let blank = NewDoc(valid(unsafe { FPDF_CreateNewDocument() })?);
                unsafe {
                    ok(FPDF_ImportPagesByIndex(
                        blank.0,
                        doc,
                        ns.as_ptr(),
                        ns.len() as u32,
                        0,
                    ))?;
                }
                return save(blank.0).map(Some);
            }
            "move" => {
                ensure!(
                    (1..=count - ns.len() + 1).contains(&cmd.at),
                    "移動先を確認してください。"
                );
                unsafe {
                    ok(FPDF_MovePages(
                        doc,
                        ns.as_ptr(),
                        ns.len() as u32,
                        cmd.at as i32 - 1,
                    ))?;
                }
            }
            "delete" => {
                ensure!(ns.len() < count, "全ページを削除することはできません。");
                for n in used.iter().rev() {
                    unsafe { FPDFPage_Delete(doc, *n as i32 - 1) };
                }
            }
            "blank" | "insert" | "appendImage" => {
                ensure!(cmd.at <= count, "挿入位置を確認してください。");
                if cmd.action == "insert" {
                    let source = Document::from_bytes(bytes)?;
                    ensure!(
                        !source.protected && count + source.sizes.len() <= MAX_PAGES as usize,
                        "挿入できないPDFです。"
                    );
                    let add: Vec<i32> = (0..source.sizes.len() as i32).collect();
                    unsafe {
                        ok(FPDF_ImportPagesByIndex(
                            doc,
                            source.handle.as_ptr(),
                            add.as_ptr(),
                            add.len() as u32,
                            cmd.at as i32,
                        ))?;
                    }
                } else {
                    let [w, h] = self.points(cmd.pages[0])?;
                    let new = Page(
                        NonNull::new(unsafe {
                            FPDFPage_New(doc, cmd.at as i32, w as f64, h as f64)
                        })
                        .context("白紙を追加できません。")?,
                    );
                    if cmd.action == "appendImage" {
                        let img = decode(&bytes)?;
                        let scale = (w / img.width() as f32).min(h / img.height() as f32);
                        let (iw, ih) = (img.width() as f32 * scale, img.height() as f32 * scale);
                        let (x, y) = ((w - iw) * 0.5, (h - ih) * 0.5);
                        image_into(
                            doc,
                            new.0.as_ptr(),
                            Matrix {
                                a: iw,
                                d: ih,
                                e: x,
                                f: y,
                                ..Default::default()
                            },
                            img,
                        )?;
                    }
                }
            }
            "rotate" => {
                ensure!(
                    [90, 180, -90, 270].contains(&cmd.angle),
                    "回転する角度を確認してください。"
                );
                for &n in &cmd.pages {
                    let pg = self.nth(n)?;
                    let p = pg.0.as_ptr();
                    unsafe {
                        FPDFPage_SetRotation(
                            p,
                            (FPDFPage_GetRotation(p) + cmd.angle.rem_euclid(360) / 90) % 4,
                        );
                    }
                }
            }
            "crop" => {
                for &n in &cmd.pages {
                    let [w, h] = self.points(n)?;
                    let [l, t, r, b] = cmd.margins;
                    ensure!(
                        l.min(t).min(r).min(b) >= 0. && w - l - r > 2. && h - t - b > 2.,
                        "余白が大きすぎます。"
                    );
                    let pg = self.nth(n)?;
                    crop(pg.0.as_ptr(), w, h, [l, t, w - r, h - b])?;
                }
            }
            "split" => {
                ensure!(
                    count + ns.len() <= MAX_PAGES as usize,
                    "ページ数の上限を超えます。"
                );
                let original = Document::from_bytes(self._bytes.to_vec())?;
                for &n in used.iter().rev() {
                    let [w, h] = self.points(n)?;
                    let ratio = cmd.fraction.unwrap_or(0.5);
                    ensure!(
                        (0.05..=0.95).contains(&ratio),
                        "分割位置は 5～95% で指定してください。"
                    );
                    let parts = if cmd.vertical {
                        [[0., 0., w * ratio, h], [w * ratio, 0., w, h]]
                    } else {
                        [[0., 0., w, h * ratio], [0., h * ratio, w, h]]
                    };
                    unsafe {
                        ok(FPDF_ImportPagesByIndex(
                            doc,
                            original.handle.as_ptr(),
                            &(n as i32 - 1),
                            1,
                            n as i32,
                        ))?;
                    }
                    for i in 0..2 {
                        let pg = Page(
                            NonNull::new(unsafe { FPDF_LoadPage(doc, (n - 1 + i) as i32) })
                                .context("分割できません。")?,
                        );
                        crop(
                            pg.0.as_ptr(),
                            w,
                            h,
                            parts[if cmd.reverse { 1 - i } else { i }],
                        )?;
                    }
                }
            }
            _ => bail!("ページ操作を確認してください。"),
        }
        Ok(None)
    }
}
fn crop(p: H, w: f32, h: f32, rect: BoxPt) -> Result<()> {
    let [l, b, r, t] = Matrix::from_page(p, w, h)?.rect(rect);
    unsafe {
        FPDFPage_SetCropBox(p, l, b, r, t);
    }
    Ok(())
}
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct PageEdit {
    pub action: String,
    pub pages: Vec<usize>,
    pub at: usize,
    pub angle: i32,
    pub margins: [f32; 4],
    pub vertical: bool,
    pub reverse: bool,
    pub fraction: Option<f32>,
}

unsafe extern "C" {
    fn FPDFImageObj_GetImagePixelSize(o: H, w: *mut u32, h: *mut u32) -> i32;
    fn FPDFPageObj_SetIsActive(o: H, active: i32) -> i32;
    fn FPDFPageObj_TransformClipPath(o: H, a: f64, b: f64, c: f64, d: f64, e: f64, f: f64);
    fn FPDFBitmap_Create(w: i32, h: i32, alpha: i32) -> H;
    fn FPDFBitmap_GetBuffer(bitmap: H) -> *mut u8;
    fn FPDFBitmap_GetStride(bitmap: H) -> i32;
}
fn decode(data: &[u8]) -> Result<image::RgbaImage> {
    ensure!(data.len() <= 64 * 1024 * 1024, "画像は64MBまでです。");
    let mut img = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(12000);
    limits.max_image_height = Some(12000);
    limits.max_alloc = Some(192 * 1024 * 1024);
    img.limits(limits);
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()?
        .into_dimensions()?;
    ensure!(
        w > 0 && h > 0 && u64::from(w) * u64::from(h) <= 36_000_000,
        "画像サイズを確認してください。"
    );
    Ok(img.decode()?.into_rgba8())
}
fn image_into(doc: H, p: H, matrix: Matrix, mut image: image::RgbaImage) -> Result<()> {
    let (w, h) = (image.width() as i32, image.height() as i32);
    for px in image.pixels_mut() {
        px.0.swap(0, 2);
    }
    unsafe {
        let bitmap =
            Bitmap(NonNull::new(FPDFBitmap_Create(w, h, 1)).context("画像を準備できません。")?);
        let hnd = bitmap.0.as_ptr();
        let dst = FPDFBitmap_GetBuffer(hnd);
        ensure!(
            !dst.is_null() && FPDFBitmap_GetStride(hnd) == w * 4,
            "画像の形式が不正です。"
        );
        std::ptr::copy_nonoverlapping(image.as_ptr(), dst, image.len());
        let obj = Owned(valid(FPDFPageObj_NewImageObj(doc))?);
        ok(FPDFImageObj_SetBitmap(&p, 1, obj.0, hnd))?;
        ok(FPDFPageObj_SetMatrix(obj.0, &matrix))?;
        obj.insert(p)?;
        ok(FPDFPage_GenerateContent(p))?;
    }
    Ok(())
}
#[derive(Deserialize)]
pub struct ImageEdit {
    pub page: usize,
    pub action: String,
    pub bbox: BoxPt,
    #[serde(default, rename = "visibleOnly")]
    pub visible_only: bool,
    #[serde(alias = "objectId")]
    pub id: Option<i32>,
}
impl Document {
    pub fn image(&self, cmd: ImageEdit, bytes: Vec<u8>) -> Result<Vec<u8>> {
        ensure!(!self.protected, "保護された文書は表示専用です。");
        self.apply_image(&cmd, &bytes)?;
        save(self.handle.as_ptr())
    }
    pub fn print_image(&mut self, cmd: &ImageEdit, bytes: &[u8]) -> Result<()> {
        ensure!(
            self.print_only() && self.rights.content,
            "画像の編集は許可されていません。"
        );
        self.apply_image(cmd, bytes)
    }
    fn apply_image(&self, cmd: &ImageEdit, bytes: &[u8]) -> Result<()> {
        let size = self.points(cmd.page)?;
        let pg = self.nth(cmd.page)?;
        let p = pg.0.as_ptr();
        let doc = self.handle.as_ptr();
        let t = Matrix::from_page(p, size[0], size[1])?;
        let [x, y, r, b] = cmd.bbox;
        if cmd.action != "delete" {
            validate_box(size, cmd.bbox)?;
        }
        let matrix = Matrix {
            a: r - x,
            d: y - b,
            e: x,
            f: b,
            ..Default::default()
        }
        .then(t);
        let selected = || -> Result<_> {
            let id = cmd.id.context("画像を選択してください。")?;
            let image = figures::find_image(p, size, id)?;
            let (index, kind) = image.edit_target()?;
            let source = if cmd.visible_only {
                image.visible.context("画像が表示範囲外です。")?
            } else {
                image.bbox
            };
            Ok((index, kind, source))
        };
        normalize_legacy_text(p)?;
        match cmd.action.as_str() {
            "add" | "replace" => {
                let img = decode(bytes)?;
                if cmd.action == "replace" {
                    let (index, kind, _) = selected()?;
                    remove(p, index, kind)?;
                }
                image_into(doc, p, matrix, img)?;
            }
            "move" | "delete" => {
                let (index, kind, [l, top, old_r, bot]) = selected()?;
                if cmd.action == "delete" {
                    remove(p, index, kind)?;
                } else {
                    let obj = get_object(p, index, kind)?;
                    let mut current = Matrix::default();
                    unsafe {
                        ok(FPDFPageObj_GetMatrix(obj, &mut current))?;
                    }
                    let (a, d) = (
                        (r - x) / (old_r - l).max(0.01),
                        (b - y) / (bot - top).max(0.01),
                    );
                    let adjust = Matrix {
                        a,
                        d,
                        e: x - a * l,
                        f: y - d * top,
                        ..Default::default()
                    };
                    // The object's own clipping geometry is in parent space.
                    // Transform it along with the contents, once, at the root.
                    let delta = t.inv().then(adjust).then(t);
                    unsafe {
                        ok(FPDFPageObj_SetMatrix(obj, &current.then(delta)))?;
                        FPDFPageObj_TransformClipPath(
                            obj,
                            delta.a.into(),
                            delta.b.into(),
                            delta.c.into(),
                            delta.d.into(),
                            delta.e.into(),
                            delta.f.into(),
                        );
                    }
                }
                unsafe {
                    ok(FPDFPage_GenerateContent(p))?;
                }
            }
            _ => bail!("画像操作を確認してください。"),
        }
        drop(pg);
        Ok(())
    }
}

impl Document {
    /// Copy the rendered selection, so a diagram includes its paths, type,
    /// embedded images and masks. Render only the selected pixels at 300 dpi.
    pub fn copy_area(&self, page: usize, rect: BoxPt) -> Result<Raster> {
        ensure!(
            self.extract && !self.protected,
            "この PDF の範囲はコピーできません。"
        );
        let size = self.points(page)?;
        let [l, t, r, b] = rect;
        ensure!(
            l >= 0. && t >= 0. && l < r && t < b && r <= size[0] && b <= size[1],
            "コピー範囲がページ内に収まっていません。"
        );
        let pg = self.nth(page)?;
        render_selection(
            pg.0.as_ptr(),
            size,
            rect,
            300. / 72.,
            PRINTING | ANNOTATIONS,
        )
    }

    /// On a throwaway snapshot deactivate all other objects. Clip to both the
    /// image bounds and the visible page, preserving rotation and page crops.
    pub fn copy_image(&self, page: usize, id: i32) -> Result<Raster> {
        ensure!(
            self.extract && !self.protected,
            "この PDF の画像はコピーできません。"
        );
        let [w, h] = self.points(page)?;
        let draft = Document::from_shared(self.snapshot())?;
        let pg = draft.nth(page)?;
        let p = pg.0.as_ptr();
        let image = figures::find_image(p, [w, h], id)?;
        let [x, y, r, b] = image.bbox;
        let rect = image.visible.context("画像が表示範囲外です。")?;
        let o = image.isolate(p)?;
        let (mut iw, mut ih) = (0, 0);
        unsafe {
            ok(FPDFImageObj_GetImagePixelSize(o, &mut iw, &mut ih))?;
        }
        let scale = (iw.max(ih) as f32 / (r - x).max(b - y)).min(48.);
        render_selection(p, [w, h], rect, scale, PRINTING)
    }
}

fn render_selection(
    p: H,
    [w, h]: [f32; 2],
    [left, top, right, bottom]: BoxPt,
    scale: f32,
    flags: i32,
) -> Result<Raster> {
    let scale = scale.min(5200. / (right - left).max(bottom - top));
    ensure!(
        scale > 0. && w.max(h) * scale < i32::MAX as f32,
        "画像の寸法が不正です。"
    );
    let width = ((right - left) * scale).round().clamp(1., 5200.) as i32;
    let height = ((bottom - top) * scale).round().clamp(1., 5200.) as i32;
    let mut pixels = vec![255u8; (width * height * 4) as usize];
    // The surface borrows pixels only while the page is alive.
    unsafe {
        let bmp = Bitmap(
            NonNull::new(FPDFBitmap_CreateEx(
                width,
                height,
                BGRA,
                pixels.as_mut_ptr().cast(),
                width * 4,
            ))
            .context("コピー画像を準備できません。")?,
        );
        FPDF_RenderPageBitmap(
            bmp.0.as_ptr(),
            p,
            -(left * scale).round() as i32,
            -(top * scale).round() as i32,
            (w * scale).round().max(1.) as i32,
            (h * scale).round().max(1.) as i32,
            0,
            flags,
        );
        Ok(Raster {
            width,
            height,
            pixels,
        })
    }
}

#[cfg(test)]
pub(crate) fn test_pdf() -> Result<Vec<u8>> {
    // Deterministic fixture, never opens an external file in the test runner.
    let _lib = Library::acquire();
    unsafe {
        let d = NewDoc(valid(FPDF_CreateNewDocument())?);
        let p = Page(NonNull::new(FPDFPage_New(d.0, 0, 612., 792.)).context("fixture page")?);
        let shape = Owned(valid(FPDFPageObj_CreateNewRect(30., 70., 210., 310.))?);
        ok(FPDFPageObj_SetFillColor(shape.0, 35, 80, 160, 255))?;
        ok(FPDFPath_SetDrawMode(shape.0, 2, 0))?;
        shape.insert(p.0.as_ptr())?;
        ok(FPDFPage_GenerateContent(p.0.as_ptr()))?;
        drop(p);
        save(d.0)
    }
}
