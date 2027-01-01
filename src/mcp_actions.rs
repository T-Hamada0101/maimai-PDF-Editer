//! Maps public, schema-checked tools onto the shared document command API.
use super::*;
use crate::edit_api::{self, Command};
use std::time::Duration;

impl Action<'_> {
    fn authorize(&self, name: &str, a: &Value) -> Result<()> {
        let permissions = self.doc.permissions(self.policy);
        let text = matches!(
            name,
            "pdf_text" | "pdf_search" | "pdf_text_edit" | "pdf_text_replace_all"
        ) || name.starts_with("pdf_ocr")
            || name == "pdf_objects" && a["kind"] == "text"
            || name == "pdf_page_edit" && a["action"] == "number"
            || name == "pdf_export" && !matches!(a["format"].as_str(), Some("png" | "jpg"));
        let images = matches!(
            name,
            "pdf_render" | "pdf_area_image" | "pdf_image_edit" | "pdf_print_preview"
        ) || name == "pdf_objects" && a["kind"] != "text"
            || name == "pdf_page_edit" && a["action"] == "append_image"
            || name == "pdf_export"
                && (matches!(a["format"].as_str(), Some("png" | "jpg" | "pptx"))
                    || a.get("images").is_some()
                    || a.get("layout").is_some());
        let mutating = matches!(
            name,
            "pdf_text_edit"
                | "pdf_image_edit"
                | "pdf_page_edit"
                | "pdf_undo"
                | "pdf_redo"
                | "pdf_compress"
                | "pdf_ocr_correct"
                | "pdf_ocr_clear"
                | "pdf_ocr_exclude"
                | "pdf_ocr_apply"
        ) || name == "pdf_ocr" && a["mode"] != "inspect"
            || name == "pdf_text_replace_all" && a["preview"] == false;
        if text {
            require(
                permissions["text"] == true,
                "文字の取得には --allow-text と対象文書の許可が必要です。",
            )?;
        }
        if images {
            require(
                permissions["images"] == true,
                "画像の取得には --allow-images と対象文書の許可が必要です。",
            )?;
        }
        if mutating {
            require(
                permissions["edit"] == true,
                "この文書の編集は許可されていません。",
            )?;
        }
        if matches!(
            name,
            "pdf_save_as"
                | "pdf_overwrite"
                | "pdf_export"
                | "pdf_extract"
                | "pdf_compress"
                | "pdf_print"
                | "pdf_print_preview"
                | "pdf_printers"
                | "pdf_ocr_plan"
        ) || name == "pdf_ocr" && a["mode"] == "automatic"
        {
            self.doc.standalone()?;
        }
        if matches!(name, "pdf_print" | "pdf_printers") {
            require(
                permissions["print"] == true,
                "実機印刷は起動時の --allow-print と利用者の確認が必要です。",
            )?;
        }
        if let Some(n) = a["page"].as_u64()
            && n > self.doc.count() as u64
        {
            return Err(problem("invalid_page", "ページ番号が範囲外です。"));
        }
        Ok(())
    }

    pub(super) fn run(&mut self, name: &str, a: &Value) -> Result<ToolResult> {
        self.authorize(name, a)?;
        let page = &a["page"];
        let data = match name {
            "pdf_render" => {
                let edge = a["edge"].as_u64().unwrap_or(1200);
                let image = self.send(
                    "render",
                    json!({"page":page,"edge":edge,"color":a["color"]!=false}),
                )?;
                return ToolResult::png(json!({"page":page,"edge":edge}), image);
            }
            "pdf_text" => {
                let mut info = self.send(
                    "content",
                    json!({"page":page,"detail":a["coordinates"]==true}),
                )?;
                let mut out = json!({"page":page,"text":info["text"].take()});
                if a["coordinates"] == true {
                    out["boxes"] = info["boxes"].take();
                    out["objects"] = text_objects(info["objects"].take());
                }
                out
            }
            "pdf_ocr" => self.recognize(a)?,
            "pdf_ocr_angle" => self.send("angle", json!({"page":page}))?,
            "pdf_ocr_list" => self.send("ocrList", a.clone())?,
            "pdf_ocr_correct" => self.send("ocrCorrect", a.clone())?,
            "pdf_ocr_clear" => {
                let out = self.send("ocrClear", a.clone())?;
                self.pages.extend(
                    out["cleared"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|p| p.as_u64().map(|n| n as usize)),
                );
                out
            }
            "pdf_ocr_exclude" => self.send("ocrExclude", a.clone())?,
            "pdf_ocr_plan" => self.preview_ocr(a["include_automatic"] != false)?,
            "pdf_ocr_apply" => {
                if let Ok(s) = self.doc.standalone() {
                    self.pages.extend(s.ocr.pending_pages());
                }
                let reply = self.send("ocrApply", json!({}))?;
                self.pages.extend(
                    reply["ocrPages"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|p| p.as_u64().map(|n| n as usize)),
                );
                self.doc.info(self.policy)
            }
            "pdf_save_as" | "pdf_overwrite" => self.save(name == "pdf_overwrite", a)?,
            "pdf_extract" => self.extract(a)?,
            "pdf_export" => self.export(a)?,
            "pdf_printers" => serde_json::to_value(crate::printer::printers(true)?)?,
            "pdf_print_preview" => return self.print_preview(a),
            "pdf_print" => self.print(a)?,
            "pdf_history" => json!({"entries":self.doc.history,"capacity":MAX_HISTORY}),
            "pdf_undo" | "pdf_redo" | "pdf_compress" => {
                self.send(&name[4..], json!({}))?;
                self.doc.info(self.policy)
            }
            _ => return self.edit(name, a),
        };
        Ok(ToolResult::data(data))
    }
    fn edit(&mut self, name: &str, args: &Value) -> Result<ToolResult> {
        let command = edit_api::prepare(name, args, self.doc.meta())?;
        let out = match command {
            Command::Worker { op, body, input } => {
                let mapped = match op {
                    "areaCopy" => "areaPng",
                    "imageCopy" => "imagePng",
                    _ => op,
                };
                let exts: &[&str] = if op == "pages" && body["action"] == "insert" {
                    &["pdf"]
                } else {
                    &["png", "jpg", "jpeg"]
                };
                let input = if let Some(path) = input {
                    self.doc.standalone()?;
                    Some(self.policy.input(&path, exts)?)
                } else {
                    None
                };
                let mut reply =
                    self.request(mapped, body, input.as_ref().map(|i| i.path.clone()), None)?;
                match name {
                    "pdf_area_image" => {
                        return ToolResult::png(json!({"page":args["page"]}), reply);
                    }
                    "pdf_objects" => {
                        let objects = match op {
                            "content" => text_objects(reply["objects"].take()),
                            "figureBoxes" => reply["boxes"].take(),
                            _ => reply,
                        };
                        json!({"page":args["page"],"kind":args["kind"],"objects":objects})
                    }
                    _ => {
                        if let Some(page) = args["page"].as_u64() {
                            self.pages.insert(page as usize);
                        }
                        let mut summary = self.doc.info(self.policy);
                        summary["action"] = args["action"].clone();
                        summary
                    }
                }
            }
            Command::Search {
                pages,
                term,
                include_ocr,
                limit,
            } => {
                let mut hits = Vec::new();
                let mut searched = 0usize;
                self.progress.tick(0, pages.len());
                for &page in &pages {
                    let data = self.send("content", json!({"page":page,"detail":false}))?;
                    hits.extend(edit_api::search_hits(
                        data["text"].as_str().unwrap_or_default(),
                        page,
                        &term,
                        limit - hits.len(),
                    ));
                    if include_ocr && hits.len() < limit {
                        let rows = self.send("ocrFind", json!({"page":page,"term":term}))?;
                        if let Value::Array(rows) = rows {
                            hits.extend(rows.into_iter().take(limit - hits.len()));
                        }
                    }
                    searched += 1;
                    self.progress.tick(searched, pages.len());
                    if hits.len() >= limit {
                        break;
                    }
                }
                json!({"hits":hits,"count":hits.len(),"limit_reached":hits.len()==limit,"pages_searched":searched})
            }
            Command::Replace {
                pages,
                from,
                to,
                preview,
            } => {
                let mut lines = Vec::new();
                let mut count = 0u64;
                let mut budget = if self.doc.gui() { 6 } else { 60 } * 1024 * 1024usize;
                let mut affected = Vec::new();
                self.progress.tick(0, pages.len());
                for (i, &page) in pages.iter().enumerate() {
                    let result = self.send(
                        "content",
                        json!({"page":page,"replaceFrom":from,"replaceTo":to}),
                    )?;
                    let n = result["count"]
                        .as_u64()
                        .context("置換対象の数を取得できません。")?;
                    count += n;
                    if n > 0 {
                        affected.push(json!({"page":page,"count":n}));
                        if !preview {
                            let changes = result["lines"]
                                .as_array()
                                .context("置換対象が変更されました。")?;
                            budget = budget
                                .checked_sub(serde_json::to_vec(changes)?.len())
                                .context("置換対象が多すぎます。範囲を絞ってください。")?;
                            ensure!(
                                lines.len() + changes.len() <= 100_000,
                                "置換対象が多すぎます。範囲を絞ってください。"
                            );
                            lines.extend(changes.iter().cloned());
                        }
                    }
                    self.progress.tick(i + 1, pages.len());
                }
                if !preview && count > 0 {
                    self.send("overlay", json!({"lines":lines}))?;
                }
                json!({"preview":preview,"count":count,"affected":affected})
            }
        };
        Ok(ToolResult::data(out))
    }

    pub(super) fn ocr_options(page: usize, args: &Value) -> Value {
        let mut options = json!({"page":page,"model":args["model"].as_str().unwrap_or("standard"),
            "orient":args.get("angle").is_none() && args["orient"]!=false,"review":true});
        if args.get("angle").is_some() {
            options["manual"] = args["angle"].clone();
        }
        if args.get("region").is_some() {
            options["region"] = args["region"].clone();
        }
        options
    }
    fn recognize(&mut self, args: &Value) -> Result<Value> {
        let pages = self.pages(args)?;
        let mode = args["mode"].as_str().unwrap_or("manual");
        let automatic = mode == "automatic";
        if args.get("region").is_some() && (pages.len() != 1 || automatic) {
            return Err(problem(
                "invalid_arguments",
                "範囲認識は1ページの manual または inspect で実行してください。",
            ));
        }
        let details = args["details"] != false;
        let saved: BTreeSet<_> = self.doc.meta()["ocrSaved"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect();
        let mut output = Vec::new();
        let mut budget = MAX_TEXT;
        let mut omitted = Vec::new();
        self.progress.tick(0, pages.len());
        for (i, &page) in pages.iter().enumerate() {
            self.progress.check()?;
            let opts = Self::ocr_options(page, args);
            let status = if !automatic {
                "ready"
            } else if saved.contains(&(page as u64)) {
                "saved"
            } else if self.doc.standalone()?.ocr.is_excluded(page) {
                "excluded"
            } else {
                self.prime(opts.clone(), i + 1 == pages.len())?
            };
            if status != "ready" {
                output.push(json!({"page":page,"status":status}));
            } else {
                let op = if mode == "manual" {
                    "ocrRecognize"
                } else {
                    "ocr"
                };
                let mut row = self.send(op, opts)?;
                ensure!(row["displayOnly"] != true, "画面確認専用の情報です。");
                let unchecked = !row["coverageError"].is_null();
                let lines = row["lines"]
                    .as_array_mut()
                    .context("OCRの結果が不正です。")?;
                for (index, line) in lines.iter_mut().enumerate() {
                    ensure!(line["preview"].is_null(), "画面確認専用の情報です。");
                    line["index"] = json!(index);
                    if unchecked {
                        line["unchecked"] = json!(true);
                    }
                }
                let count = lines.len();
                let eligible = lines
                    .iter()
                    .filter(|l| {
                        l["existing"] != true
                            && l["unchecked"] != true
                            && l["text"].as_str().is_some_and(|s| !s.trim().is_empty())
                    })
                    .count();
                let bytes = if details {
                    serde_json::to_vec(&row["lines"])?.len()
                } else {
                    0
                };
                if !details || bytes > budget {
                    if details {
                        omitted.push(page);
                    }
                    row.as_object_mut().unwrap().remove("lines");
                } else {
                    budget -= bytes;
                }
                row["status"] = json!("ready");
                row["line_count"] = json!(count);
                row["eligible"] = json!(eligible);
                output.push(row);
            }
            self.progress.tick(i + 1, pages.len());
        }
        Ok(json!({"mode":mode,"pages":output,"details_omitted":omitted}))
    }
    fn prime(&mut self, mut options: Value, last: bool) -> Result<&'static str> {
        options["last"] = json!(last);
        loop {
            let status = self.send("ocrPrime", options.clone())?;
            match status["status"].as_str() {
                Some("ready") => return Ok("ready"),
                Some("saved") => return Ok("saved"),
                Some("limit") => return Ok("limit"),
                Some("idle") => options["poll"] = json!(false),
                Some("pending") => options["poll"] = json!(true),
                _ => return Err(problem("ocr_failed", "認識状態を確認できません。")),
            }
            std::thread::sleep(Duration::from_millis(35));
        }
    }
}

fn text_objects(mut value: Value) -> Value {
    if let Some(objects) = value.as_array_mut() {
        objects.retain(|o| o["kind"] == "text");
    }
    value
}
