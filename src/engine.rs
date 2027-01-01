use crate::{
    ocr::{Layer, Model, Recognizer},
    pdf::{Document, ImageEdit, Overlay, PageEdit},
};
#[path = "ocr_progress.rs"]
mod progress;
use anyhow::{Context, Result, bail, ensure};
use progress::Completed;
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
// Keep the proposed layer separate from the active document until the host
// has successfully written the file. A cancelled picker never edits a PDF.
enum PendingSave {
    Plan(u64, Layer),
    Ready(u64, Document, Completed),
}
#[derive(Default)]
pub struct Engine {
    doc: Option<Document>,
    undo: VecDeque<Snapshot>,
    redo: VecDeque<Snapshot>,
    rev: usize,
    next: usize,
    saved: usize,
    completed: Completed,
    pending_save: Option<PendingSave>,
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
            "rev":self.rev, "dirty":!doc.protected && self.rev!=self.saved,
            "ocrSaved":self.completed,
            "ocrHistory":self.undo.iter().chain(&self.redo).map(|s|s.0).collect::<Vec<_>>()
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
        self.pending_save = None;
        self.completed = progress::read(data).pages(doc.sizes.len());
        self.rev = *rev;
        self.doc = Some(doc);
        from.pop_back();
        push(to, current);
        Ok(())
    }
    fn publish(
        &mut self,
        updated: Document,
        completed: Completed,
        map: &[Option<usize>],
    ) -> Result<()> {
        let previous = (self.rev, self.doc()?.snapshot());
        self.pending_save = None;
        self.completed = completed;
        push(&mut self.undo, previous);
        self.redo.clear();
        self.next += 1;
        self.ocr.retain_revisions(self.undo.iter().map(|s| s.0));
        self.ocr.carry_pages(self.rev, self.next, map);
        self.rev = self.next;
        self.doc = Some(updated);
        Ok(())
    }

    fn commit(&mut self, bytes: Vec<u8>, map: &[Option<usize>], extra: Completed) -> Result<()> {
        let mut completed = progress::remap(&self.completed, map);
        completed.extend(extra);
        let bytes = progress::stamp(bytes, map.len(), &completed)?;
        let updated = Document::from_bytes(bytes)
            .context("変更したPDFを開けません。変更を取り消しました。")?;
        ensure!(
            updated.sizes.len() == map.len(),
            "変更後のページ数が一致しません。"
        );
        self.publish(updated, completed, map)
    }

    fn save_layer(&mut self, ticket: u64) -> Result<(Value, Vec<u8>)> {
        let Some(PendingSave::Plan(id, layer)) = self.pending_save.take() else {
            bail!("OCR の保存内容をもう一度確認してください。")
        };
        let doc = self.doc()?;
        ensure!(ticket == id && !doc.protected, "保存内容が変わりました。");
        if layer.lines.is_empty() && layer.complete.is_subset(&self.completed) {
            return Ok((json!({}), doc.output()?));
        }
        let mut complete = self.completed.clone();
        complete.extend(layer.complete);
        let bytes = if layer.lines.is_empty() {
            doc.output()?
        } else {
            let draft = Document::from_shared(doc.snapshot())?;
            draft.overlay(&layer.lines, &BTreeMap::new())?
        };
        let bytes = progress::stamp(bytes, doc.sizes.len(), &complete)?;
        let proposed = Document::from_bytes(bytes)?;
        ensure!(
            !proposed.protected && proposed.sizes.len() == doc.sizes.len(),
            "保存結果を確認できません。"
        );
        let output = proposed.output()?;
        self.pending_save = Some(PendingSave::Ready(id, proposed, complete));
        Ok((json!({"ocrTicket":id}), output))
    }
    pub fn apply(&mut self, mut q: Value, bytes: Vec<u8>) -> Result<(Value, Vec<u8>)> {
        // Check before history, temporary edits and save completion too.
        if q["op"] != "load" && !q["rev"].is_null() {
            ensure!(
                q["rev"] == self.rev,
                "文書が変更されています。更新してから操作してください。"
            );
        }
        if matches!(q["op"].as_str(), Some("overlay" | "printNote")) && !q["textEdit"].is_null() {
            ensure!(
                q["lines"].is_null() && q["ocrDrafts"].is_null() && q["turns"].is_null(),
                "文字の編集と他の操作を同時に指定できません。"
            );
            let lines =
                crate::edit_api::text_lines(self.doc()?, &q["textEdit"], q["op"] == "printNote")?;
            q["lines"] = serde_json::to_value(lines)?;
        }
        let op = q["op"].as_str().context("Missing command")?;
        if self.doc.as_ref().is_some_and(|d| d.protected)
            && matches!(
                op,
                "undo" | "redo" | "pages" | "image" | "overlay" | "printNote" | "discardPrint"
            )
        {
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
                self.pending_save = None;
                self.completed = if next.protected {
                    Completed::new()
                } else {
                    progress::read(&next.snapshot()).pages(next.sizes.len())
                };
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
                self.pending_save = None;
                self.completed.clear();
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
                if let Some(ticket) = q["ocrTicket"].as_u64() {
                    let Some(PendingSave::Ready(id, updated, complete)) = self.pending_save.take()
                    else {
                        bail!("保存対象が変わりました。")
                    };
                    ensure!(ticket == id, "保存内容が変わりました。");
                    let map: Vec<_> = (1..=updated.sizes.len()).map(Some).collect();
                    self.publish(updated, complete, &map)?;
                }
                self.pending_save = None;
                self.saved = self.rev;
                return Ok((self.meta()?, vec![]));
            }
            _ => {}
        }
        let doc = self.doc.as_ref().context("PDFを開いてください。")?;
        let page = q["page"].as_u64().unwrap_or(1) as usize;
        match op {
            "safetyPage" => Ok((doc.inspect_links(page, q["all"] == true)?, vec![])),
            "safetyStructure" => Ok((json!(doc.inspect_structure()), vec![])),
            "safetySnapshot" => Ok((Value::Null, doc.snapshot().as_ref().clone())),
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
                let map: Vec<_> = (1..=doc.sizes.len()).map(Some).collect();
                self.commit(bytes, &map, Completed::new())?;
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
            "content" if q.get("replaceFrom").is_some() || q.get("replaceTo").is_some() => {
                ensure!(
                    !doc.protected || (doc.print_only() && doc.rights.content),
                    "この文書では文字を置換できません。"
                );
                let from = q["replaceFrom"]
                    .as_str()
                    .context("検索語を指定してください。")?;
                let to = q["replaceTo"]
                    .as_str()
                    .context("置換する文字を指定してください。")?;
                let content = doc.content(page, true)?;
                let plan = crate::edit_api::replacement_plan(
                    page,
                    &content.objects,
                    doc.print_only(),
                    from,
                    to,
                )?;
                Ok((plan, vec![]))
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
            "ocrPlan" => {
                let ticket = q["ticket"].as_u64().context("確認番号がありません。")?;
                let mut layer = self.ocr.layer(doc, self.rev, q["drafts"].clone(), false)?;
                // A metadata-only save uses the original file. Some repaired
                // PDFs have no usable trailer. Keep Save As available verbatim.
                let no_hint = layer.lines.is_empty()
                    && !layer.complete.is_subset(&self.completed)
                    && !progress::can_stamp(&doc.snapshot());
                if no_hint {
                    layer.complete.clear();
                }
                let summary = json!({"ticket":ticket,"lines":layer.lines.len(),
                    "pages":layer.added.len(),"complete":layer.complete.difference(&self.completed).count(),
                    "skipped":layer.skipped,"uncertain":layer.uncertain,"noHint":no_hint});
                self.pending_save = Some(PendingSave::Plan(ticket, layer));
                Ok((summary, vec![]))
            }
            "cancelOcrSave" => {
                if matches!(&self.pending_save, Some(PendingSave::Plan(id, _) | PendingSave::Ready(id, ..)) if q["ticket"] == *id)
                {
                    self.pending_save = None;
                }
                Ok((json!(true), vec![]))
            }
            "save" if !q["ocrTicket"].is_null() => {
                self.save_layer(q["ocrTicket"].as_u64().context("確認番号が不正です。")?)
            }
            "save" => Ok((json!({}), doc.output()?)),
            "ocrPrime" if self.completed.contains(&page) => Ok((
                json!({"status":"saved","bytes":self.ocr.cache_bytes()}),
                vec![],
            )),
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
                let count = doc.sizes.len();
                let mut map: Vec<_> = (1..=count).map(Some).collect();
                let mut extra = Completed::new();
                let result = match op {
                    "pages" => {
                        let cmd: PageEdit = serde_json::from_value(q)?;
                        let inserted = (cmd.action == "insert").then(|| progress::read(&bytes));
                        let (result, new_count) = draft.pages(&cmd, bytes)?;
                        map = progress::page_map(count, &cmd, new_count)?;
                        if let Some(pages) = inserted {
                            extra.extend(
                                pages
                                    .pages(new_count - count)
                                    .into_iter()
                                    .map(|p| cmd.at + p),
                            );
                        }
                        if cmd.action == "extract" {
                            let result = progress::stamp(
                                result,
                                new_count,
                                &progress::remap(&self.completed, &map),
                            )?;
                            let check = Document::from_bytes(result)?;
                            ensure!(
                                check.sizes.len() == cmd.pages.len(),
                                "抽出結果のページ数が一致しません。"
                            );
                            return Ok((json!({}), check.output()?));
                        }
                        result
                    }
                    "image" => {
                        let cmd: ImageEdit = serde_json::from_value(q)?;
                        let n = cmd.page;
                        let result = draft.image(cmd, bytes)?;
                        map[n - 1] = None;
                        result
                    }
                    "overlay" if !q["ocrDrafts"].is_null() => {
                        let layer = self
                            .ocr
                            .layer(doc, self.rev, q["ocrDrafts"].clone(), true)?;
                        for n in layer.added {
                            map[n - 1] = None;
                        }
                        extra = layer.complete;
                        draft.overlay(&layer.lines, &layer.turns)?
                    }
                    _ => {
                        let rows: Vec<Overlay> = serde_json::from_value(q["lines"].clone())?;
                        let turns: BTreeMap<usize, i32> = if q["turns"].is_null() {
                            BTreeMap::new()
                        } else {
                            serde_json::from_value(q["turns"].clone())?
                        };
                        let output = draft.overlay(&rows, &turns)?;
                        for n in rows.iter().map(|r| r.page).chain(turns.keys().copied()) {
                            map[n - 1] = None;
                        }
                        output
                    }
                };
                drop(draft);
                self.commit(result, &map, extra)?;
                let mut info = self.meta()?;
                // A manual selection may first be made *after* this edit,
                // and must still follow its page backwards through Undo.
                info["ocrOrigins"] = json!(map);
                Ok((info, vec![]))
            }
            _ => bail!("未対応の操作です。"),
        }
    }
}
