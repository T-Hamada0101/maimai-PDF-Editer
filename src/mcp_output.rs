//! Destination paths and single-use OCR/export tickets stay on the host.
//! Clients cannot send worker tickets, approver flags, or print-to-file paths.
use super::*;
use crate::{export, layout::Plan, printer};
use anyhow::bail;

impl Action<'_> {
    fn make_plan(&mut self, automatic: bool) -> Result<Value> {
        let session = self.doc.standalone()?;
        let drafts = session.ocr.drafts(automatic, &session.meta);
        self.pages.extend(
            drafts
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|d| d["page"].as_u64().map(|n| n as usize)),
        );
        self.send("ocrPlan", json!({"drafts":drafts}))
    }
    pub(super) fn preview_ocr(&mut self, automatic: bool) -> Result<Value> {
        let mut plan = self.make_plan(automatic)?;
        let ticket = plan
            .as_object_mut()
            .unwrap()
            .remove("ticket")
            .context("確認番号がありません。")?;
        self.send("cancelOcrSave", json!({"ticket":ticket}))?;
        plan["requires_apply"] = json!(self.doc.standalone()?.ocr.has_visible());
        Ok(plan)
    }
    pub(super) fn save(&mut self, overwrite: bool, a: &Value) -> Result<Value> {
        let session = self.doc.standalone()?;
        let include = a["include_ocr"] != false;
        if include && session.ocr.has_visible() {
            return Err(problem(
                "visible_ocr",
                "可視文字の訂正があります。先に pdf_ocr_apply を実行するか、include_ocr=false で下書きを除外してください。",
            ));
        }
        let (name, guard, target) = if overwrite {
            let Backend::Local { source, stamp, .. } = &self.doc.backend else {
                unreachable!()
            };
            let (scoped, target) = self.policy.original(source, stamp.as_ref())?;
            (source.clone(), scoped, target)
        } else {
            let name = a["path"].as_str().unwrap();
            let scoped = self.policy.output(name, "pdf")?;
            let target = scoped.new_output();
            (name.to_owned(), scoped, target)
        };
        self.progress.tick(0, 2);
        let mut plan = if include && self.policy.text {
            self.make_plan(true)?
        } else {
            Value::Null
        };
        let ticket = plan.as_object_mut().and_then(|o| o.remove("ticket"));
        self.progress.tick(1, 2);
        let unresolved: Vec<Value> = ["skipped", "uncertain"]
            .into_iter()
            .filter_map(|key| plan[key].as_array())
            .flatten()
            .cloned()
            .collect();
        let outcome = self.request(
            "save",
            json!({"ocrTicket":ticket,"ocrUnresolved":unresolved}),
            None,
            Some(target),
        );
        let saved = match outcome {
            Ok(value) => value,
            Err(error) => {
                if let Some(ticket) = ticket {
                    let _ = self.send("cancelOcrSave", json!({"ticket":ticket}));
                }
                return Err(error);
            }
        };
        let next_stamp = self
            .policy
            .input(&name, &["pdf"])
            .and_then(|path| path.stamp())
            .ok();
        let verified = next_stamp.is_some();
        if let Backend::Local { source, stamp, .. } = &mut self.doc.backend {
            *source = name.clone();
            *stamp = next_stamp;
        }
        drop(guard);
        if include && !plan.is_null() {
            self.doc.reviewed_save = plan["skipped"].as_array().is_some_and(Vec::is_empty)
                && plan["uncertain"].as_array().is_some_and(Vec::is_empty);
        }
        self.progress.tick(2, 2);
        let mut data = self.doc.info(self.policy);
        data["output"] = saved["output"].clone();
        data["path"] = json!(name);
        data["overwrite_identity_verified"] = json!(verified);
        if !plan.is_null() {
            data["ocr"] = plan;
        }
        Ok(data)
    }
    pub(super) fn extract(&mut self, a: &Value) -> Result<Value> {
        let pages = self.pages(a)?;
        let scoped = self.policy.output(a["path"].as_str().unwrap(), "pdf")?;
        self.progress.tick(0, pages.len());
        let data = self.request(
            "pages",
            json!({"action":"extract","pages":pages}),
            None,
            Some(scoped.new_output()),
        )?;
        self.pages.extend(&pages);
        self.progress.tick(pages.len(), pages.len());
        Ok(json!({"path":a["path"],"pages":pages,"output":data}))
    }
    pub(super) fn export(&mut self, a: &Value) -> Result<Value> {
        let mut pages = self.pages(a)?;
        pages.sort_unstable();
        let format = a["format"].as_str().unwrap();
        let fixed = format == "pptx" || a.get("layout").is_some();
        let bitmap = matches!(format, "png" | "jpg");
        ensure!(
            !bitmap || a["ocr"] != true && a.get("images").is_none(),
            "画像形式には追加画像やOCRを指定できません。"
        );
        ensure!(
            a["ocr"] == true || a.get("model").is_none(),
            "モデルを使うには ocr=true が必要です。"
        );
        let mut q = json!({"format":format,"pages":pages,"dpi":a["dpi"].as_u64().unwrap_or(150)});
        for key in ["images", "layout"] {
            if a.get(key).is_some() {
                q[key] = a[key].clone();
            }
        }
        if let Some(omit) = a["omit_figures"].as_array() {
            ensure!(
                a["images"] == "figures",
                "除外は images=figures の場合に指定できます。"
            );
            let mut all = json!({});
            for item in omit {
                let page = item["page"].as_u64().unwrap() as usize;
                let key = page.to_string();
                ensure!(
                    pages.binary_search(&page).is_ok() && all.get(&key).is_none(),
                    "除外ページが不正または重複しています。"
                );
                let mut indices: Vec<usize> = serde_json::from_value(item["indices"].clone())?;
                indices.sort_unstable();
                all[key] = json!(indices);
            }
            q["omitFigures"] = all;
        }
        let ext = export::extension("export", &q)?;
        let scoped = self.policy.output(a["path"].as_str().unwrap(), ext)?;
        let total = if a["ocr"] == true { pages.len() + 2 } else { 2 };
        self.progress.tick(0, total);
        let mut recognized = json!({});
        if a["ocr"] == true {
            let mut budget = 32 * 1024 * 1024usize;
            for (index, &page) in pages.iter().enumerate() {
                self.progress.check()?;
                let options = Self::ocr_options(page, a);
                let draft = self.doc.standalone()?.ocr.list(Some(page));
                let result = match draft["pages"].as_array().and_then(|v| v.first()) {
                    Some(row) => {
                        // Keep the reviewed region, corrections and deliberately empty rows.
                        row.clone()
                    }
                    _ => self.send("ocr", options)?,
                };
                ensure!(
                    result["coverageError"].is_null() && result["displayOnly"] != true,
                    "{page}ページの既存文字を照合できません。"
                );
                let extra = export_text(&result, &self.doc.meta()["sizes"][page - 1], fixed)?;
                budget = budget
                    .checked_sub(serde_json::to_vec(&extra)?.len())
                    .context("OCR結果が大きすぎます。範囲を分けてください。")?;
                recognized[page.to_string()] = extra;
                self.progress.tick(index + 1, total);
            }
        }
        let ticket = self.request("prepareExport", q, None, Some(scoped.new_output()))?;
        self.progress.tick(total - 1, total);
        let result = self.send("export", json!({"ticket":ticket,"recognized":recognized}));
        if result.is_err() {
            let _ = self.send("cancelExport", json!({"ticket":ticket}));
        }
        let mut report = result?;
        report["path"] = a["path"].clone();
        self.pages.extend(pages);
        self.progress.tick(total, total);
        Ok(report)
    }
    fn print_plan(&self, a: &Value) -> Result<Plan> {
        let mut options = json!({"mode":"single"});
        if let Some(spec) = a["options"].as_object() {
            options.as_object_mut().unwrap().extend(spec.clone());
        }
        let plan = self.doc.standalone()?.plan(&options)?;
        validate_print_range(&plan.opts.range)?;
        Ok(plan)
    }
    pub(super) fn print_preview(&mut self, a: &Value) -> Result<ToolResult> {
        let plan = self.print_plan(a)?;
        let face = a["face"].as_u64().unwrap_or(1) as usize;
        let edge = a["edge"].as_u64().unwrap_or(1200) as u32;
        let Backend::Local { session, .. } = &mut self.doc.backend else {
            unreachable!()
        };
        let image = session.print_face(&plan, face, edge)?;
        ToolResult::png(
            json!({"summary":plan.summary(),"options":plan.opts,"paper_mm":plan.paper,
            "sheets":plan.sheets,"face":face,"face_count":plan.faces.len(),"pages":plan.faces[face-1],"faces":plan.faces}),
            image,
        )
    }
    pub(super) fn print(&mut self, a: &Value) -> Result<Value> {
        let plan = self.print_plan(a)?;
        let queue = a["printer"].as_str().unwrap();
        if queue.chars().any(char::is_control)
            || queue == printer::PDF_QUEUE
            || !printer::printers(true)?.names.iter().any(|n| n == queue)
        {
            return Err(problem(
                "invalid_printer",
                "pdf_printers の一覧から実機を選択してください。",
            ));
        }
        let Backend::Local { source, .. } = &self.doc.backend else {
            unreachable!()
        };
        let summary = plan.summary();
        self.progress.check()?;
        scope::confirm(&format!(
            "次の文書を実際に印刷しますか？\n\n文書　{source}\nプリンター　{queue}\n{summary}\n余白　{} mm\n\n未保存の編集は印刷に反映されます。",
            plan.opts.margin
        ))?;
        self.send(
            "print",
            json!({"queue":queue,"physicalOnly":true,"options":plan.opts}),
        )?;
        self.pages
            .extend(plan.faces.iter().flatten().copied().filter(|&n| n != 0));
        Ok(json!({"submitted":true,"summary":summary}))
    }
}

fn validate_print_range(range: &str) -> Result<()> {
    if range.chars().any(char::is_control) || range.len() > 512 {
        bail!("確認画面に表示できる短い印刷範囲を指定してください。");
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn print_range_validation_enforces_confirmation_limits() {
    let long = format!("{}1", "1,".repeat(345));
    assert_eq!(long.len(), 691);
    assert!(validate_print_range(&long).is_err());
    assert!(validate_print_range(&"1".repeat(513)).is_err());
    assert!(validate_print_range(&"1".repeat(512)).is_ok());
    assert!(validate_print_range("1\n2").is_err());
    assert!(validate_print_range("1-3,5").is_ok());
    assert!(validate_print_range("").is_ok());
}

fn export_text(result: &Value, size: &Value, fixed: bool) -> Result<Value> {
    let lines = result["lines"]
        .as_array()
        .context("OCR結果がありません。")?;
    let w = size["w"].as_f64().context("ページ幅が不正です。")? * 72. / 25.4;
    let h = size["h"].as_f64().context("ページ高さが不正です。")? * 72. / 25.4;
    let mut positioned = Vec::new();
    let mut text = String::new();
    let mut last = None;
    for (index, line) in lines.iter().enumerate() {
        let Some(s) = line["text"].as_str().filter(|s| !s.trim().is_empty()) else {
            continue;
        };
        if line["existing"] == true || line["unchecked"] == true {
            continue;
        }
        if fixed {
            let mut bbox: [f64; 4] = serde_json::from_value(line["bbox"].clone())?;
            for (k, x) in bbox.iter_mut().enumerate() {
                *x = x.clamp(0., if k % 2 == 0 { w } else { h });
            }
            if bbox[2] - bbox[0] > 0.21 && bbox[3] - bbox[1] > 0.21 {
                positioned.push(json!({"text":s,"bbox":bbox}));
            }
        } else {
            if last.is_some() && (line["continuation"] != true || last != Some(index)) {
                text.push_str("\r\n");
            }
            text.push_str(s);
            last = Some(index + 1);
        }
    }
    Ok(if fixed {
        Value::Array(positioned)
    } else {
        Value::String(text)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn export_ocr_preserves_continuations_and_excludes_native_and_uncertain() {
        let rows = json!({"lines":[
            {"text":"見","bbox":[-1,1,2,4]},
            {"text":"本","bbox":[2,1,4,4],"continuation":true},
            {"text":"old","existing":true},{"text":"?","unchecked":true},
            {"text":"末尾","bbox":[0,4,7,8],"continuation":true}
        ]});
        let size = json!({"w":210,"h":297});
        assert_eq!(export_text(&rows, &size, false).unwrap(), "見本\r\n末尾");
        let fixed = export_text(&rows, &size, true).unwrap();
        assert_eq!(fixed.as_array().unwrap().len(), 3);
        assert_eq!(fixed[0]["bbox"][0], 0.0);
    }
}
