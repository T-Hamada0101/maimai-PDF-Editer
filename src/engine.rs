use crate::{
    ocr::{Model, Recognizer},
    pdf::{Document, ImageEdit, Overlay, PageEdit},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    rc::Rc,
    time::{Duration, Instant},
};

// Bound both the serial worker reply and the ordered parallel merge. A
// failed later page is retried as the first page of the next request.
pub(crate) fn text_window(
    page: usize,
    last: usize,
    mut read: impl FnMut(usize) -> Result<Value>,
) -> Result<Value> {
    ensure!((1..=last).contains(&page), "ページ番号が範囲外です。");
    let started = Instant::now();
    let mut bytes = 0;
    let mut rows = vec![];
    for n in (page..=last).take(256) {
        let value = match read(n) {
            Ok(text) => text,
            Err(error) if n == page => return Err(error),
            Err(_) => break,
        };
        bytes += value.as_str().map_or(0, str::len);
        rows.push(value);
        if bytes >= 1024 * 1024 || started.elapsed() >= Duration::from_millis(20) {
            break;
        }
    }
    Ok(Value::Array(rows))
}

type Snapshot = (usize, Rc<Vec<u8>>);
#[derive(Default)]
pub struct Engine {
    doc: Option<Document>,
    undo: VecDeque<Snapshot>,
    redo: VecDeque<Snapshot>,
    rev: usize,
    next: usize,
    saved: usize,
    ocr: Recognizer,
    print_edits: crate::print_edits::History,
}
fn push(stack: &mut VecDeque<Snapshot>, doc: Snapshot) {
    stack.push_back(doc);
    let mut total: usize = stack.iter().map(|s| s.1.len()).sum();
    while stack.len() > 1 && (stack.len() > 25 || total > 384 * 1024 * 1024) {
        total -= stack.pop_front().unwrap().1.len();
    }
}
impl Engine {
    fn doc(&self) -> Result<&Document> {
        self.doc.as_ref().context("PDFを開いてください。")
    }
    fn meta(&self) -> Result<Value> {
        let doc = self.doc()?;
        Ok(json!({
            "sizes":doc.sizes, "bytes":doc.snapshot().len(), "printDpi":doc.print_dpi,
            "protected":doc.protected, "extract":doc.extract, "printOnly":doc.print_only(),
            "rights":doc.rights, "temporary":self.print_edits.undo(),
            "undo": self.print_edits.undo() || !self.undo.is_empty(),
            "redo": self.print_edits.redo() || !self.redo.is_empty(),
            "rev":self.rev, "dirty":!doc.protected && self.rev!=self.saved
        }))
    }
    fn rewind(&mut self, back: bool) -> Result<()> {
        let current = (self.rev, self.doc()?.snapshot());
        let (from, to) = if back {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        let (rev, data) = from.back().context("履歴がありません。")?;
        let doc = Document::from_shared(data.clone())?;
        self.rev = *rev;
        self.doc = Some(doc);
        from.pop_back();
        push(to, current);
        Ok(())
    }
    fn commit(&mut self, bytes: Vec<u8>) -> Result<()> {
        let updated = Document::from_bytes(bytes)
            .context("変更したPDFを開けません。変更を取り消しました。")?;
        let previous = (self.rev, self.doc()?.snapshot());
        push(&mut self.undo, previous);
        self.redo.clear();
        self.next += 1;
        self.rev = self.next;
        self.doc = Some(updated);
        Ok(())
    }
    pub fn apply(&mut self, q: Value, bytes: Vec<u8>) -> Result<(Value, Vec<u8>)> {
        let op = q["op"].as_str().context("Missing command")?;
        if self.doc.as_ref().is_some_and(|d| d.protected)
            && matches!(
                op,
                "undo" | "redo" | "pages" | "image" | "overlay" | "printNote" | "discardPrint"
            )
        {
            ensure!(
                q["rev"].is_null() || q["rev"] == self.rev,
                "文書が変更されています。"
            );
            self.print_edits
                .apply(self.doc.as_mut().unwrap(), &q, bytes)?;
            self.next += 1;
            self.rev = self.next;
            if op == "discardPrint" {
                self.ocr = Recognizer::default();
            }
            return Ok((self.meta()?, vec![]));
        }
        match op {
            "load" => {
                let next = Document::from_bytes(bytes)?;
                self.print_edits = Default::default();
                self.ocr = Recognizer::default();
                self.undo.clear();
                self.redo.clear();
                self.next += 1;
                self.rev = self.next;
                self.saved = self.rev;
                self.doc = Some(next);
                return Ok((self.meta()?, vec![]));
            }
            "close" => {
                self.print_edits = Default::default();
                self.ocr = Recognizer::default();
                self.doc = None;
                self.undo.clear();
                self.redo.clear();
                return Ok((json!(true), vec![]));
            }
            "undo" | "redo" => {
                self.rewind(op == "undo")?;
                return Ok((self.meta()?, vec![]));
            }
            "saved" => {
                ensure!(!self.doc()?.protected, "保護された文書は保存できません。");
                self.saved = self.rev;
                return Ok((self.meta()?, vec![]));
            }
            _ => {}
        }
        let doc = self.doc.as_ref().context("PDFを開いてください。")?;
        let page = q["page"].as_u64().unwrap_or(1) as usize;
        if let Some(rev) = q["rev"].as_u64() {
            ensure!(
                rev == self.rev as u64,
                "文書が変更されています。更新してから操作してください。"
            );
        }
        match op {
            "render" => Ok((
                json!({}),
                doc.preview(
                    page,
                    q["edge"].as_u64().unwrap_or(1200).clamp(96, 3600) as u32,
                    q["color"] != false,
                )?,
            )),
            "imageCopy" => {
                let id = serde_json::from_value(q["objectId"].clone())?;
                let bmp = doc.copy_image(page, id)?;
                Ok((json!({"w":bmp.width,"h":bmp.height}), bmp.pixels))
            }
            "areaCopy" => {
                let rect = serde_json::from_value(q["bbox"].clone())?;
                let bmp = doc.copy_area(page, rect)?;
                Ok((json!({"w":bmp.width,"h":bmp.height}), bmp.pixels))
            }
            "printRaster" => {
                let dpi = doc
                    .print_dpi
                    .context("このPDFでは印刷が許可されていません。")?;
                let edge = (q["edge"]
                    .as_u64()
                    .unwrap_or(1200)
                    .min((f64::from(dpi) * 297. / 25.4).ceil() as u64))
                    as u32;
                let r = doc.raster(page, edge, q["color"] == true)?;
                Ok((json!({"w":r.width,"h":r.height}), r.pixels))
            }
            "export" => crate::export::build(doc, &q),
            "imageBoxes" => Ok((serde_json::to_value(doc.image_boxes(page)?)?, vec![])),
            "objectBoxes" if q["detail"] == false => {
                Ok((json!(doc.visible_object_count(page)?), vec![]))
            }
            "objectBoxes" => Ok((serde_json::to_value(doc.object_boxes(page)?)?, vec![])),
            "figureBoxes" => Ok((json!({"boxes":doc.figure_boxes(page)?}), vec![])),
            "angle" => Ok((json!({"angle":self.ocr.angle(doc,page,self.rev)?}), vec![])),
            "compress" => {
                let bytes = doc.rewrite()?;
                ensure!(
                    bytes.len() < doc.snapshot().len(),
                    "圧縮しても小さくならないため変更しませんでした。"
                );
                self.commit(bytes)?;
                Ok((self.meta()?, vec![]))
            }
            "searchRun" => {
                ensure!(
                    doc.extract && !doc.protected,
                    "この文書の本文は一括取得できません。"
                );
                let rows = text_window(page, doc.sizes.len(), |n| {
                    Ok(Value::String(doc.content(n, false)?.text))
                })?;
                Ok((rows, vec![]))
            }
            "content" => {
                let content = if q["selection"] == true {
                    doc.selection(page)?
                } else {
                    doc.content(page, q["detail"] != false)?
                };
                Ok((serde_json::to_value(content)?, vec![]))
            }
            "editBounds" => Ok((serde_json::to_value(doc.edit_bounds(page)?)?, vec![])),
            "save" => Ok((json!({}), doc.output()?)),
            "ocrPrime" | "ocrStatus" | "ocrFind" => {
                Ok((self.ocr.cache_command(doc, self.rev, &q)?, vec![]))
            }
            "ocr" => {
                let region: Option<[f32; 4]> = serde_json::from_value(q["region"].clone())?;
                if let Some([l, t, r, b]) = region {
                    let [w, h] = doc.points(page)?;
                    ensure!(
                        q["review"] == true
                            && l >= 0.
                            && t >= 0.
                            && l < r
                            && t < b
                            && r <= w + 0.02
                            && b <= h + 0.02,
                        "認識範囲が不正です。"
                    );
                }
                let model = Model::parse(q["model"].as_str().unwrap_or("standard"))?;
                let orient = q["orient"] != false;
                let manual = serde_json::from_value(q["manual"].clone())?;
                let (mut response, cached) = if doc.protected {
                    ensure!(
                        q["review"] == true,
                        "保護された文書のOCRは画面での確認のみ可能です。"
                    );
                    (
                        self.ocr
                            .screen_review(doc, page, model, orient, manual, region)?,
                        false,
                    )
                } else {
                    let (result, cached) =
                        self.ocr.page(doc, page, model, orient, manual, self.rev)?;
                    let body = if q["review"] == true {
                        result.review(doc, page, region)
                    } else {
                        serde_json::to_value(result.as_ref())?
                    };
                    (body, cached)
                };
                response["page"] = json!(page);
                response["cached"] = json!(cached);
                if !doc.protected {
                    response["cacheBytes"] = json!(self.ocr.cache_bytes());
                }
                Ok((response, vec![]))
            }
            "pages" | "image" | "overlay" => {
                ensure!(!doc.protected, "このPDFは保護されているため表示専用です。");
                // Never modify the active handles. Only publish a revision after
                // saving and reopening a completely separate in-memory copy.
                let draft = Document::from_shared(doc.snapshot())?;
                let result = match op {
                    "pages" => {
                        let cmd: PageEdit = serde_json::from_value(q)?;
                        let result = draft.pages(&cmd, bytes)?;
                        if cmd.action == "extract" {
                            let check = Document::from_bytes(result)?;
                            ensure!(
                                check.sizes.len() == cmd.pages.len(),
                                "抽出結果のページ数が一致しません。"
                            );
                            return Ok((json!({}), check.output()?));
                        }
                        result
                    }
                    "image" => draft.image(serde_json::from_value::<ImageEdit>(q)?, bytes)?,
                    _ => {
                        let rows: Vec<Overlay> = serde_json::from_value(q["lines"].clone())?;
                        let turns: BTreeMap<usize, i32> = if q["turns"].is_null() {
                            BTreeMap::new()
                        } else {
                            serde_json::from_value(q["turns"].clone())?
                        };
                        draft.overlay(&rows, &turns)?
                    }
                };
                drop(draft);
                self.commit(result)?;
                Ok((self.meta()?, vec![]))
            }
            _ => bail!("未対応の操作です。"),
        }
    }
}
