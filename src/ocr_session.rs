//! Host-side OCR review, shared by the WebView and headless sessions.
//! The worker remains authoritative for recognition geometry, page coverage
//! and PDF permissions. Only recognition options and sparse edits go back.
use crate::ocr::{Model, orientation};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const MAX_LIST_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Correction {
    pub(crate) text: String,
    #[serde(default)]
    pub(crate) visible: bool,
}

impl Correction {
    fn new(text: &str, visible: bool) -> Result<Self> {
        let text = text.replace(['\r', '\n'], "");
        ensure!(
            !text.contains('\0') && text.encode_utf16().count() <= 2500,
            "OCR の訂正は改行を除く 2500 文字までです。"
        );
        Ok(Self { text, visible })
    }
}

// This is also the worker's input. No caller can supply boxes or rewrite
// the classification of an existing PDF row in an OCR layer.
#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct LayerDraft {
    pub(crate) page: usize,
    pub(crate) model: Model,
    pub(crate) orient: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) manual: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) region: Option<[f32; 4]>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) edits: BTreeMap<usize, Correction>,
}

impl LayerDraft {
    fn read(opts: &Value) -> Result<Self> {
        let draft = Self {
            page: page_number(&opts["page"])?,
            model: Model::parse(opts["model"].as_str().unwrap_or("standard"))?,
            orient: opts["manual"].is_null() && opts["orient"] != false,
            manual: serde_json::from_value(opts["manual"].clone())?,
            region: serde_json::from_value(opts["region"].clone())?,
            edits: BTreeMap::new(),
        };
        draft.validate()?;
        Ok(draft)
    }

    fn validate(&self) -> Result<()> {
        orientation(self.orient, self.manual)?;
        if let Some([x, y, r, b]) = self.region {
            ensure!(x >= 0. && y >= 0. && x < r && y < b, "認識範囲が不正です。");
        }
        Ok(())
    }

    fn same_scope(&self, other: &Self) -> bool {
        self.model == other.model
            && self.region == other.region
            && orientation(self.orient, self.manual).ok()
                == orientation(other.orient, other.manual).ok()
    }
}

fn page_number(value: &Value) -> Result<usize> {
    value
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n > 0)
        .context("OCR のページ番号が不正です。")
}

fn page_count(meta: &Value) -> usize {
    meta["sizes"].as_array().map_or(0, Vec::len)
}

fn editable(meta: &Value) -> Result<()> {
    ensure!(
        meta["protected"] == false && meta["extract"] == true,
        "保護された文書の OCR は画面でのみ確認できます。"
    );
    Ok(())
}

fn can_add(row: &Value) -> bool {
    row["text"].is_string()
        && row["preview"].is_null()
        && row["existing"] != true
        && row["unchecked"] != true
}

#[derive(Deserialize)]
struct Selection {
    draft: LayerDraft,
    // WebView owns the rendered rows. The id lets the host tell it which
    // rows to recover on Undo without sending all transcripts per edit.
    #[serde(default)]
    id: u64,
    #[serde(default)]
    pending: bool,
    // Headless review needs the original rows. The WebView supplies them
    // only when a bridge operation needs line data.
    #[serde(default)]
    result: Value,
}

impl Selection {
    fn row(&self, index: usize) -> Result<&Value> {
        self.result["lines"]
            .as_array()
            .and_then(|lines| lines.iter().find(|line| line["index"] == index))
            .context("認識した行が見つかりません。")
    }

    fn corrected(&self, row: &mut Value) {
        let index = row["index"].as_u64().unwrap_or(u64::MAX) as usize;
        let edit = self.draft.edits.get(&index);
        if let Some(edit) = edit {
            row["text"] = json!(edit.text);
        }
        row["visible"] = json!(edit.is_some_and(|edit| edit.visible));
        row["edited"] = json!(edit.is_some());
    }

    fn header(&self) -> Value {
        let mut result = json!({
            "page":self.draft.page,"model":self.draft.model,"orient":self.draft.orient,
            "manual":self.draft.manual,"region":self.draft.region
        });
        for key in ["angle", "ms", "cached", "cacheBytes", "coverageError"] {
            if let Some(value) = self.result.get(key) {
                result[key] = value.clone();
            }
        }
        result
    }

    fn lines(&self) -> impl Iterator<Item = Value> + '_ {
        self.result["lines"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|line| {
                let mut row = line.clone();
                self.corrected(&mut row);
                row
            })
    }

    fn rows(&self) -> Value {
        let mut result = self.header();
        result["lines"] = Value::Array(self.lines().collect());
        result
    }

    fn refresh_pending(&mut self) {
        if let Some(lines) = self.result["lines"].as_array() {
            self.pending = lines.iter().any(|row| {
                if !can_add(row) {
                    return false;
                }
                let Some(index) = row["index"].as_u64() else {
                    return false;
                };
                let text = self
                    .draft
                    .edits
                    .get(&(index as usize))
                    .map(|e| e.text.as_str())
                    .or_else(|| row["text"].as_str());
                text.is_some_and(|s| !s.trim().is_empty())
            });
        }
    }
}

// Presence always excludes the full-page automatic draft. None is a
// deliberate clear, including after an empty or partial recognition.
type Choices = BTreeMap<usize, Option<Selection>>;
type Automatic = BTreeMap<usize, LayerDraft>;

#[derive(Deserialize)]
struct Snapshot {
    manual: Vec<Selection>,
    excluded: BTreeSet<usize>,
    automatic: Option<Vec<LayerDraft>>,
}

struct Link {
    origins: Vec<Option<usize>>,
    split: BTreeSet<usize>,
    same_size: bool,
    detached: Choices,
}

#[derive(Default)]
pub(crate) struct OcrSession {
    choices: Choices,
    automatic: Automatic,
    history: BTreeMap<u64, Link>,
    automatic_history: BTreeMap<u64, Automatic>,
}

impl OcrSession {
    fn sync(&mut self, state: Value, meta: &Value) -> Result<()> {
        editable(meta)?;
        let state: Snapshot = serde_json::from_value(state)?;
        let count = page_count(meta);
        let mut choices = Choices::new();
        let mut ids = BTreeSet::new();
        for page in state.excluded {
            ensure!((1..=count).contains(&page), "除外ページが不正です。");
            choices.insert(page, None);
        }
        for mut selection in state.manual {
            let draft = &mut selection.draft;
            ensure!((1..=count).contains(&draft.page), "認識ページが不正です。");
            ensure!(
                selection.id != 0 && ids.insert(selection.id),
                "認識結果の識別番号が不正です。"
            );
            draft.validate()?;
            for edit in draft.edits.values_mut() {
                *edit = Correction::new(&edit.text, edit.visible)?;
            }
            let page = draft.page;
            ensure!(
                choices.insert(page, Some(selection)).flatten().is_none(),
                "認識ページが重複しています。"
            );
        }
        if let Some(candidates) = state.automatic {
            let mut automatic = Automatic::new();
            for draft in candidates {
                ensure!(
                    (1..=count).contains(&draft.page)
                        && draft.region.is_none()
                        && draft.edits.is_empty(),
                    "自動 OCR の対象が不正です。"
                );
                draft.validate()?;
                automatic.insert(draft.page, draft);
            }
            self.automatic = automatic;
        }
        self.choices = choices;
        Ok(())
    }

    fn check_scope(&self, draft: &LayerDraft) -> Result<()> {
        if let Some(Some(current)) = self.choices.get(&draft.page) {
            ensure!(
                current.draft.same_scope(draft),
                "このページには別の認識範囲または条件の下書きがあります。先にクリアしてください。"
            );
        }
        Ok(())
    }

    pub(crate) fn register(&mut self, opts: &Value, result: &Value) -> Result<Value> {
        let mut draft = LayerDraft::read(opts)?;
        self.check_scope(&draft)?;
        ensure!(
            opts["review"] == true && result["displayOnly"] != true && result["page"] == draft.page,
            "画面確認専用、または対象外の認識結果です。"
        );
        let mut result = result.clone();
        let unchecked = !result["coverageError"].is_null();
        let lines = result["lines"]
            .as_array_mut()
            .context("OCR の認識結果が不正です。")?;
        for (index, line) in lines.iter_mut().enumerate() {
            ensure!(
                line["preview"].is_null() && line["text"].is_string(),
                "画面確認専用の認識結果です。"
            );
            line["index"] = json!(index);
            if unchecked {
                line["unchecked"] = json!(true);
            }
        }
        // Repeating a recognition with the same scope must preserve edits.
        if let Some(Some(current)) = self.choices.get(&draft.page) {
            for &index in current.draft.edits.keys() {
                ensure!(
                    lines.get(index).is_some_and(can_add),
                    "訂正した行が変更されています。"
                );
            }
            draft.edits = current.draft.edits.clone();
        }
        let mut selection = Selection {
            draft,
            result,
            id: 0,
            pending: false,
        };
        selection.refresh_pending();
        let reply = selection.rows();
        self.choices.insert(selection.draft.page, Some(selection));
        Ok(reply)
    }

    pub(crate) fn automatic(&mut self, opts: &Value) -> Result<()> {
        let draft = LayerDraft::read(opts)?;
        ensure!(
            draft.region.is_none(),
            "範囲指定の結果は自動保存できません。"
        );
        self.automatic.insert(draft.page, draft);
        Ok(())
    }

    pub(crate) fn correct(
        &mut self,
        page: usize,
        index: usize,
        text: &str,
        visible: bool,
    ) -> Result<Value> {
        let selection = self
            .choices
            .get_mut(&page)
            .and_then(Option::as_mut)
            .context("このページには手動認識の下書きがありません。")?;
        let mut row = selection.row(index)?.clone();
        ensure!(
            can_add(&row),
            "既存の文字、または確認できない行は訂正できません。"
        );
        let edit = Correction::new(text, visible)?;
        if row["text"] == edit.text && !edit.visible {
            selection.draft.edits.remove(&index);
        } else {
            selection.draft.edits.insert(index, edit);
        }
        selection.refresh_pending();
        selection.corrected(&mut row);
        row["page"] = json!(page);
        Ok(row)
    }

    pub(crate) fn clear(&mut self, page: Option<usize>) -> Result<Value> {
        let pages: Vec<_> = self
            .choices
            .iter()
            .filter_map(|(&n, selection)| {
                (selection.is_some() && page.is_none_or(|p| p == n)).then_some(n)
            })
            .collect();
        for &n in &pages {
            self.choices.insert(n, None);
        }
        Ok(json!({"cleared":pages,"pending":self.pending()}))
    }

    pub(crate) fn exclude(&mut self, page: usize, excluded: bool) -> Result<Value> {
        ensure!(page > 0, "除外ページが不正です。");
        if excluded {
            self.choices.entry(page).or_insert(None);
        } else {
            ensure!(
                !self.has_manual(page),
                "認識範囲が指定されています。下書きを先にクリアしてください。"
            );
            self.choices.remove(&page);
        }
        Ok(json!({"page":page,"excluded":excluded,"manual":self.has_manual(page)}))
    }

    pub(crate) fn has_manual(&self, page: usize) -> bool {
        self.choices.get(&page).is_some_and(Option::is_some)
    }

    pub(crate) fn is_excluded(&self, page: usize) -> bool {
        self.choices.contains_key(&page)
    }

    pub(crate) fn pending(&self) -> bool {
        self.choices
            .values()
            .flatten()
            .any(|selection| selection.pending)
    }

    pub(crate) fn modified(&self) -> bool {
        self.choices
            .values()
            .flatten()
            .any(|s| !s.draft.edits.is_empty())
    }

    pub(crate) fn modified_pages(&self) -> BTreeSet<usize> {
        self.choices
            .values()
            .flatten()
            .filter_map(|s| (!s.draft.edits.is_empty()).then_some(s.draft.page))
            .collect()
    }

    pub(crate) fn has_visible(&self) -> bool {
        self.choices.values().flatten().any(|s| {
            s.draft
                .edits
                .values()
                .any(|e| e.visible && !e.text.trim().is_empty())
        })
    }

    fn overview(&self, page: Option<usize>) -> Value {
        let selected = |n: &&usize| page.is_none_or(|p| p == **n);
        json!({
            "pages":[], "excluded":self.choices.keys().filter(selected).collect::<Vec<_>>(),
            "automatic":self.automatic.keys().filter(selected).collect::<Vec<_>>(),
            "pending":self.pending(), "modified":self.modified(), "visible":self.has_visible()
        })
    }

    fn selected(&self, page: Option<usize>) -> impl Iterator<Item = &Selection> {
        self.choices
            .values()
            .flatten()
            .filter(move |s| page.is_none_or(|n| n == s.draft.page))
    }

    pub(crate) fn list(&self, page: Option<usize>) -> Value {
        let mut result = self.overview(page);
        result["pages"] = Value::Array(self.selected(page).map(Selection::rows).collect());
        result
    }

    // Account for each JSON row (including escaped characters) as it is
    // produced. Never duplicate a whole large document to check its size.
    fn client_list(&self, page: Option<usize>, mut remaining: usize) -> Result<Value> {
        let message = if page.is_some() {
            "このページの OCR 一覧が 8 MiB を超えます。認識範囲を絞ってください。"
        } else {
            "OCR 一覧が 8 MiB を超えます。page を指定して 1 ページずつ取得してください。"
        };
        let mut account = |value: &Value, comma: bool| -> Result<()> {
            remaining = remaining
                .checked_sub(serde_json::to_vec(value)?.len() + usize::from(comma))
                .context(message)?;
            Ok(())
        };
        let mut result = self.overview(page);
        account(&result, false)?;
        let mut pages = Vec::new();
        for item in self.selected(page) {
            let mut record = item.header();
            record["lines"] = json!([]);
            account(&record, !pages.is_empty())?;
            let mut lines = Vec::new();
            for row in item.lines() {
                account(&row, !lines.is_empty())?;
                lines.push(row);
            }
            record["lines"] = Value::Array(lines);
            pages.push(record);
        }
        result["pages"] = Value::Array(pages);
        Ok(result)
    }

    fn automatic_drafts(&self, meta: &Value) -> impl Iterator<Item = &LayerDraft> {
        let saved: BTreeSet<usize> = meta["ocrSaved"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_u64().map(|n| n as usize))
            .collect();
        self.automatic
            .values()
            .filter(move |draft| !saved.contains(&draft.page) && !self.is_excluded(draft.page))
    }

    pub(crate) fn has_automatic_draft(&self, meta: &Value) -> bool {
        editable(meta).is_ok() && self.automatic_drafts(meta).next().is_some()
    }

    pub(crate) fn automatic_draft_pages(&self, meta: &Value) -> BTreeSet<usize> {
        if editable(meta).is_err() {
            return BTreeSet::new();
        }
        self.automatic_drafts(meta)
            .map(|draft| draft.page)
            .collect()
    }

    pub(crate) fn pending_pages(&self) -> std::collections::BTreeSet<usize> {
        self.choices
            .values()
            .flatten()
            .filter(|selection| selection.pending)
            .map(|selection| selection.draft.page)
            .collect()
    }

    pub(crate) fn drafts(&self, with_automatic: bool, meta: &Value) -> Value {
        if editable(meta).is_err() {
            return json!([]);
        }
        let mut drafts = BTreeMap::new();
        if with_automatic {
            for draft in self.automatic_drafts(meta) {
                drafts.insert(draft.page, draft);
            }
        }
        for selection in self.choices.values().flatten() {
            drafts.insert(selection.draft.page, &selection.draft);
        }
        json!(drafts.into_values().collect::<Vec<_>>())
    }

    pub(crate) fn review(&mut self, body: &Value, meta: &Value) -> Result<Value> {
        editable(meta)?;
        let page = if body["page"].is_null() {
            None
        } else {
            Some(page_number(&body["page"])?)
        };
        ensure!(
            page.is_none_or(|n| n <= page_count(meta)),
            "認識ページが範囲外です。"
        );
        let target = || page.context("対象ページを指定してください。");
        match body["op"].as_str() {
            Some("ocrCorrect") => self.correct(
                target()?,
                body["index"]
                    .as_u64()
                    .context("訂正する行の番号が必要です。")? as usize,
                body["text"]
                    .as_str()
                    .context("訂正する文字列が必要です。")?,
                body["visible"] == true,
            ),
            Some("ocrClear") => self.clear(page),
            Some("ocrExclude") => self.exclude(
                target()?,
                body["excluded"]
                    .as_bool()
                    .context("除外の有無を指定してください。")?,
            ),
            Some("ocrList") => self.client_list(page, MAX_LIST_BYTES),
            _ => bail!("未対応の OCR 操作です。"),
        }
    }

    // Return false for pages which must not consult a stale worker cache.
    // A GUI search supplies only this page's live selection. This avoids
    // resending the corrections for an entire document on every page.
    pub(crate) fn prepare_find(&self, body: &mut Value, meta: &Value) -> Result<bool> {
        editable(meta)?;
        let page = page_number(&body["page"])?;
        ensure!(page <= page_count(meta), "検索ページが範囲外です。");
        let term = body["term"]
            .as_str()
            .context("検索語を指定してください。")?;
        ensure!(term.len() <= 1024, "検索語が長すぎます。");
        let Some(obj) = body.as_object_mut() else {
            bail!("検索条件が不正です。")
        };
        obj.remove("ocrDraft");
        let scope = obj.remove("ocrSearch");
        let saved = meta["ocrSaved"]
            .as_array()
            .is_some_and(|pages| pages.iter().any(|n| n == page));
        let (manual, automatic) = if let Some(scope) = scope {
            (
                serde_json::from_value::<Option<LayerDraft>>(scope["manual"].clone())?,
                serde_json::from_value::<Option<LayerDraft>>(scope["automatic"].clone())?,
            )
        } else {
            // A low-level review may inspect a cache entry without
            // publishing it as a new manual selection.
            if body["review"] == true
                && body["model"].is_string()
                && !self.choices.contains_key(&page)
            {
                return Ok(true);
            }
            (
                self.choices
                    .get(&page)
                    .and_then(|s| s.as_ref().map(|s| s.draft.clone())),
                self.automatic.get(&page).cloned(),
            )
        };
        // Clearing a manual review must not revive an export-only or
        // saved-page cache. A pre-existing automatic index stays usable.
        let draft = if let Some(draft) = manual {
            draft
        } else if saved {
            return Ok(false);
        } else if let Some(draft) = automatic {
            draft
        } else {
            return Ok(false);
        };
        ensure!(draft.page == page, "OCR 下書きの対象ページが一致しません。");
        draft.validate()?;
        body["model"] = json!(draft.model);
        body["orient"] = json!(draft.orient);
        body["manual"] = json!(draft.manual);
        if draft.region.is_some() || !draft.edits.is_empty() {
            body["ocrDraft"] = serde_json::to_value(draft)?;
        }
        Ok(true)
    }

    pub(crate) fn before(&mut self, op: &str, body: &mut Value, meta: &Value) -> Result<()> {
        // A WebView snapshot is tab-local UI state and must never be
        // forwarded to PDFium or persisted in the output.
        let state = body
            .as_object_mut()
            .and_then(|obj| obj.remove("ocrState"))
            .filter(|state| !state.is_null());
        if let Some(state) = state {
            self.sync(state, meta)?;
            if op == "ocrPlan" {
                body["drafts"] = self.drafts(body["withAutomatic"] != false, meta);
            } else if op == "overlay" && !body["ocrDrafts"].is_null() {
                body["ocrDrafts"] = self.drafts(false, meta);
            }
        }
        if op == "ocrRecognize" {
            editable(meta)?;
            self.check_scope(&LayerDraft::read(body)?)?;
        } else if op == "ocrApply" {
            editable(meta)?;
            ensure!(self.pending(), "反映する OCR の文字がありません。");
        }
        Ok(())
    }

    pub(crate) fn after(
        &mut self,
        op: &str,
        body: &Value,
        before_meta: &Value,
        after_meta: &Value,
        reply: &mut Value,
    ) -> Result<()> {
        if editable(after_meta).is_err() {
            return Ok(());
        }
        if op == "ocrStatus" {
            // A model or orientation switch changes the set of eligible
            // cached pages. Never merge two different status snapshots.
            let mut automatic = Automatic::new();
            for page in reply["automatic"].as_array().into_iter().flatten() {
                let n = page_number(page)?;
                let request = json!({
                    "page":n, "model":body["model"],"orient":body["orient"],
                    "manual":body["turns"][n.to_string()]
                });
                automatic.insert(n, LayerDraft::read(&request)?);
            }
            self.automatic = automatic;
        } else if op == "ocrPrime" && reply["status"] == "ready" {
            self.automatic(body)?;
        }
        if before_meta["rev"] == after_meta["rev"] || before_meta["rev"].is_null() {
            // A reviewed layer with nothing to add creates no revision. Retire
            // its blanked drafts, but keep the pages excluded from automatic OCR.
            if op == "save"
                && !body["ocrTicket"].is_null()
                && reply["output"].is_object()
                && let Some(unresolved) = body["ocrUnresolved"].as_array()
            {
                let mut retired = Vec::new();
                for (&page, choice) in &mut self.choices {
                    if choice
                        .as_ref()
                        .is_some_and(|s| !s.pending && !s.draft.edits.is_empty())
                        && !unresolved.iter().any(|n| *n == page)
                    {
                        *choice = None;
                        retired.push(page);
                    }
                }
                if !retired.is_empty() {
                    reply["ocrRetired"] = json!(retired);
                }
            }
            return Ok(());
        }
        let meta = if op == "save" && reply["meta"].is_object() {
            &mut reply["meta"]
        } else {
            reply
        };
        let origins = if meta["ocrOrigins"].is_array() {
            &meta["ocrOrigins"]
        } else {
            &after_meta["ocrOrigins"]
        };
        let old = before_meta["rev"]
            .as_u64()
            .context("変更前の文書番号がありません。")?;
        let new = after_meta["rev"]
            .as_u64()
            .context("変更後の文書番号がありません。")?;
        let back = op == "undo";
        let key = if back { old } else { new };
        let previous = std::mem::take(&mut self.automatic);
        if back || op == "redo" {
            self.automatic = self.automatic_history.remove(&new).unwrap_or_default();
        } else {
            let original_size = page_count(before_meta);
            let mut origins: Vec<Option<usize>> = match origins.as_array() {
                Some(map) => map.iter().map(|n| n.as_u64().map(|n| n as usize)).collect(),
                None => (1..=page_count(after_meta)).map(Some).collect(),
            };
            for (i, page) in origins.iter().enumerate() {
                if let Some(draft) = page.and_then(|n| previous.get(&n)) {
                    let mut draft = draft.clone();
                    draft.page = i + 1;
                    self.automatic.insert(i + 1, draft);
                }
            }
            // A successful layer consumes even a manual draft with no new
            // rows. Its clear survives until Undo restores the exact draft.
            let committing = op == "ocrApply"
                || op == "overlay" && !body["ocrDrafts"].is_null()
                || op == "save" && !body["ocrTicket"].is_null();
            if committing {
                for (&page, selection) in &self.choices {
                    if selection.is_some()
                        && let Some(origin) = origins.get_mut(page - 1)
                    {
                        *origin = None;
                    }
                }
            }
            let split = if op == "pages" && body["action"] == "split" {
                body["pages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|n| n.as_u64().map(|n| n as usize))
                    .collect()
            } else {
                BTreeSet::new()
            };
            self.history.insert(
                key,
                Link {
                    same_size: origins.len() == original_size,
                    origins,
                    split,
                    detached: Choices::new(),
                },
            );
        }
        self.automatic_history.insert(old, previous);
        let link = self
            .history
            .get_mut(&key)
            .context("OCR の履歴を復元できません。")?;
        link.move_choices(&mut self.choices, back);
        let mut retained: BTreeSet<_> = after_meta["ocrHistory"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect();
        retained.insert(new);
        self.history.retain(|rev, _| retained.contains(rev));
        self.automatic_history
            .retain(|rev, _| retained.contains(rev));
        let manual: Vec<_> = self
            .choices
            .values()
            .flatten()
            .filter(|item| item.id != 0)
            .map(|item| (item.draft.page, item.id))
            .collect();
        let detached: Vec<_> = self
            .history
            .values()
            .flat_map(|link| link.detached.values().flatten())
            .map(|item| item.id)
            .filter(|&id| id != 0)
            .collect();
        meta["ocrReview"] = json!({
            "manual":manual, "excluded":self.choices.keys().collect::<Vec<_>>(),
            "detached":detached
        });
        Ok(())
    }
}

impl Link {
    // Swap only detached pages. An unchanged page carries its *latest*
    // selection, including a clear made after a move, in both directions.
    fn move_choices(&mut self, choices: &mut Choices, back: bool) {
        let mut next = std::mem::take(&mut self.detached);
        if !back {
            for (offset, &source) in self.split.iter().enumerate() {
                if choices.contains_key(&source) {
                    let first = source + offset;
                    for page in [first, first + 1] {
                        // A later choice on an individual half takes
                        // precedence when the user redoes the split.
                        next.entry(page).or_insert(None);
                    }
                }
            }
        }
        for (i, &origin) in self.origins.iter().enumerate() {
            let page = i + 1;
            if let Some(old) = origin {
                let (from, to) = if back { (page, old) } else { (old, page) };
                if let Some(mut selection) = choices.remove(&from) {
                    if let Some(item) = selection.as_mut() {
                        item.draft.page = to;
                    }
                    next.insert(to, selection);
                }
            } else if self.same_size && choices.contains_key(&page) {
                // Page geometry changed. Keep the opt-out only, never
                // reuse the old coordinates on a rotated or cropped page.
                next.entry(page).or_insert(None);
            }
        }
        self.detached = std::mem::replace(choices, next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(rev: usize, pages: usize, history: &[usize]) -> Value {
        json!({
            "sizes":vec![json!({"w":210,"h":297});pages],"rev":rev,"ocrHistory":history,
            "protected":false,"extract":true,"ocrSaved":[]
        })
    }

    fn scope(page: usize) -> Value {
        json!({"page":page,"model":"standard","orient":true,"review":true,"region":[1,2,20,30]})
    }

    fn review(page: usize) -> Value {
        json!({"page":page,"model":"standard","lines":[
            {"text":"既存","existing":true,"pdfPaint":"visible"},
            {"text":"不明","unchecked":true},
            {"text":"新規","confidence":0.86,"bbox":[1,2,20,30]}
        ]})
    }

    #[test]
    fn unchanged_save_retires_only_reviewed_blank_drafts() -> Result<()> {
        let mut s = OcrSession::default();
        for page in 1..=3 {
            s.register(&scope(page), &review(page))?;
        }
        s.correct(1, 2, "", false)?;
        s.correct(2, 2, "", false)?;
        s.correct(3, 2, "訂正", false)?;
        let m = meta(1, 3, &[]);
        let save = json!({"ocrTicket":7,"ocrUnresolved":[2]});
        let saved = json!({"output":{"name":"a.pdf"}});

        // Neither a save without the layer nor a cancelled one consumes drafts.
        for (body, mut reply) in [(json!({}), saved.clone()), (save.clone(), Value::Null)] {
            let expected = reply.clone();
            s.after("save", &body, &m, &m, &mut reply)?;
            assert_eq!(reply, expected);
            assert_eq!(s.modified_pages(), BTreeSet::from([1, 2, 3]));
        }

        let mut reply = saved;
        s.after("save", &save, &m, &m, &mut reply)?;
        assert_eq!(reply["ocrRetired"], json!([1]));
        assert!(!s.has_manual(1) && s.is_excluded(1));
        assert_eq!(s.modified_pages(), BTreeSet::from([2, 3]));
        assert_eq!(s.pending_pages(), BTreeSet::from([3]));
        Ok(())
    }

    #[test]
    fn correct_only_addable_lines_and_keep_edits_on_repeat() -> Result<()> {
        let mut s = OcrSession::default();
        let page = scope(1);
        let lines = review(1);
        let first = s.register(&page, &lines)?;
        assert_eq!(first["lines"][2]["index"], 2);
        assert!(s.pending() && !s.modified() && !s.has_visible());
        assert!(s.correct(1, 0, "X", false).is_err());
        assert!(s.correct(1, 1, "X", false).is_err());
        assert!(s.correct(1, 3, "X", false).is_err());
        assert!(s.correct(1, 2, &"😀".repeat(1251), false).is_err());
        assert!(s.correct(1, 2, "\0", false).is_err());
        let row = s.correct(1, 2, "訂\r\n正", true)?;
        assert_eq!(row["text"], "訂正");
        assert!(s.pending() && s.modified() && s.has_visible());
        assert_eq!(s.register(&page, &lines)?["lines"][2], {
            let mut expected = row;
            expected.as_object_mut().unwrap().remove("page");
            expected
        });
        let mut other = page.clone();
        other["region"] = Value::Null;
        assert!(s.register(&other, &lines).is_err());
        assert_eq!(s.list(Some(1))["pages"][0]["lines"][2]["text"], "訂正");
        s.correct(1, 2, "", false)?;
        assert!(!s.pending() && s.modified());
        assert!(
            s.before("ocrApply", &mut json!({}), &meta(1, 1, &[]))
                .is_err()
        );
        s.correct(1, 2, "新規", false)?;
        assert!(s.pending() && !s.modified() && !s.has_visible());
        Ok(())
    }

    #[test]
    fn reject_screen_only_and_unchecked_rows() -> Result<()> {
        let mut s = OcrSession::default();
        let mut protected = meta(1, 1, &[]);
        protected["protected"] = json!(true);
        assert!(s.before("ocrRecognize", &mut scope(1), &protected).is_err());
        assert!(s.review(&json!({"op":"ocrList"}), &protected).is_err());
        let mut data = review(1);
        data["displayOnly"] = json!(true);
        assert!(s.register(&scope(1), &data).is_err());
        data["displayOnly"] = json!(false);
        data["lines"][0]["preview"] = json!("screen bitmap");
        assert!(s.register(&scope(1), &data).is_err());
        assert!(!s.has_manual(1));
        data = review(1);
        data["coverageError"] = json!("cannot inspect");
        s.register(&scope(1), &data)?;
        assert!(!s.pending() && s.correct(1, 2, "write", false).is_err());
        assert_eq!(s.drafts(true, &protected), json!([]));
        Ok(())
    }

    #[test]
    fn saved_manual_and_excluded_pages_beat_automatic_results() -> Result<()> {
        let mut s = OcrSession::default();
        let mut doc = meta(1, 5, &[]);
        doc["ocrSaved"] = json!([2, 3]);
        for page in 1..=5 {
            s.automatic(&json!({"page":page}))?;
        }
        assert!(s.automatic(&scope(1)).is_err());
        s.register(&scope(1), &review(1))?;
        s.register(&scope(2), &review(2))?;
        s.correct(2, 2, "訂正", false)?;
        s.exclude(4, true)?;
        let drafts = s.drafts(true, &doc);
        assert_eq!(drafts.as_array().unwrap().len(), 3);
        assert_eq!(drafts[0]["page"], 1);
        assert!(drafts[0]["region"].is_array());
        assert_eq!(drafts[1]["page"], 2);
        assert_eq!(drafts[1]["edits"]["2"]["text"], "訂正");
        assert_eq!(drafts[2]["page"], 5);
        assert_eq!(s.drafts(false, &doc).as_array().unwrap().len(), 2);
        assert!(s.exclude(1, false).is_err());
        s.clear(None)?;
        assert_eq!(
            s.drafts(true, &doc),
            json!([{"page":5,"model":"standard","orient":true}])
        );
        s.exclude(1, false)?;
        assert_eq!(s.drafts(true, &doc)[0]["page"], 1);
        Ok(())
    }

    #[test]
    fn split_multiple_pages_undo_redo_keeps_clear_and_individual_half() -> Result<()> {
        let mut s = OcrSession::default();
        let original = meta(1, 3, &[2]);
        let split = meta(2, 5, &[1]);
        let mut reply = json!({"ocrOrigins":[null,null,2,null,null]});
        s.exclude(1, true)?;
        s.register(&scope(3), &review(3))?;
        s.after(
            "pages",
            &json!({"action":"split","pages":[3,1]}),
            &original,
            &split,
            &mut reply,
        )?;
        assert_eq!(reply["ocrReview"]["excluded"], json!([1, 2, 4, 5]));
        assert!(!s.has_manual(4));
        s.register(&scope(5), &review(5))?;
        s.correct(5, 2, "半分", false)?;
        s.after("undo", &Value::Null, &split, &original, &mut reply)?;
        assert!(s.has_manual(3));
        assert_eq!(reply["ocrReview"]["excluded"], json!([1, 3]));
        s.after("redo", &Value::Null, &original, &split, &mut reply)?;
        assert_eq!(reply["ocrReview"]["excluded"], json!([1, 2, 4, 5]));
        assert_eq!(s.list(Some(5))["pages"][0]["lines"][2]["text"], "半分");
        Ok(())
    }

    #[test]
    fn latest_clear_follows_moves_and_changed_page_stays_excluded() -> Result<()> {
        let mut s = OcrSession::default();
        let doc = meta(1, 2, &[2]);
        let moved = meta(2, 2, &[1]);
        let mut reply = json!({"ocrOrigins":[2,1]});
        s.register(&scope(1), &review(1))?;
        s.after("pages", &json!({"action":"move"}), &doc, &moved, &mut reply)?;
        assert!(s.has_manual(2));
        s.clear(Some(2))?;
        s.after("undo", &Value::Null, &moved, &doc, &mut reply)?;
        assert_eq!(reply["ocrReview"]["excluded"], json!([1]));
        assert!(!s.has_manual(1));
        s.register(&scope(2), &review(2))?;
        let rotated = meta(3, 2, &[1]);
        reply = json!({"ocrOrigins":[1,null]});
        s.after(
            "pages",
            &json!({"action":"rotate"}),
            &doc,
            &rotated,
            &mut reply,
        )?;
        assert!(!s.has_manual(2) && !s.history.contains_key(&2));
        assert_eq!(reply["ocrReview"]["excluded"], json!([1, 2]));
        s.after(
            "undo",
            &Value::Null,
            &rotated,
            &meta(1, 2, &[3]),
            &mut reply,
        )?;
        assert!(s.has_manual(2));
        Ok(())
    }

    #[test]
    fn webview_snapshot_routes_drafts_by_id_without_sending_rows_to_worker() -> Result<()> {
        let mut s = OcrSession::default();
        let mut doc = meta(1, 3, &[2]);
        doc["ocrSaved"] = json!([2]);
        let draft = json!({"page":1,"model":"mixed-v1","orient":false,"manual":90,
            "region":[1,1,10,10],"edits":{"2":{"text":"訂正","visible":false}}});
        let state = json!({"excluded":[1],"manual":[{"id":7,"draft":draft,"pending":true}],
            "automatic":[{"page":1,"model":"standard","orient":true},
            {"page":2,"model":"standard","orient":true},{"page":3,"model":"standard","orient":true}]});
        let mut body = json!({"ocrState":state,"withAutomatic":true});
        s.before("ocrPlan", &mut body, &doc)?;
        assert!(body.get("ocrState").is_none());
        assert_eq!(body["drafts"].as_array().unwrap().len(), 2);
        assert_eq!(body["drafts"][0]["edits"]["2"]["text"], "訂正");
        assert!(body["drafts"][0].get("id").is_none());
        assert_eq!(body["drafts"][1]["page"], 3);
        let saved = meta(2, 3, &[1]);
        let mut reply = json!({"meta":saved});
        s.after("save", &json!({"ocrTicket":19}), &doc, &saved, &mut reply)?;
        assert_eq!(reply["meta"]["ocrReview"]["detached"], json!([7]));
        assert!(!s.has_manual(1));
        s.after("undo", &Value::Null, &saved, &doc, &mut reply)?;
        assert_eq!(reply["ocrReview"]["manual"], json!([[1, 7]]));
        assert_eq!(s.drafts(false, &doc)[0]["edits"]["2"]["text"], "訂正");
        Ok(())
    }

    #[test]
    fn bounded_listing_counts_escaped_json_and_does_not_modify_state() -> Result<()> {
        let mut session = OcrSession::default();
        for page in 1..=2 {
            session.register(&scope(page), &review(page))?;
            session.correct(page, 2, "訂正\"\\（日本語）", false)?;
        }
        let expected = session.list(None);
        let bytes = serde_json::to_vec(&expected)?.len();
        assert_eq!(session.client_list(None, bytes)?, expected);
        let err = session.client_list(None, bytes - 1).unwrap_err();
        assert!(err.to_string().contains("page"));
        assert_eq!(
            session.client_list(Some(2), bytes - 1)?,
            session.list(Some(2))
        );
        assert_eq!(session.list(None), expected);
        Ok(())
    }

    #[test]
    fn modified_and_automatic_pages_consider_clear_exclusion_and_saved_pages() -> Result<()> {
        let mut s = OcrSession::default();
        let mut doc = meta(1, 2, &[]);
        doc["ocrSaved"] = json!([2]);
        s.automatic(&json!({"page":1}))?;
        s.automatic(&json!({"page":2}))?;
        assert!(s.has_automatic_draft(&doc));
        s.exclude(1, true)?;
        assert!(!s.has_automatic_draft(&doc));
        for page in 1..=2 {
            s.register(&scope(page), &review(page))?;
            s.correct(page, 2, if page == 1 { "編集" } else { "" }, false)?;
        }
        assert_eq!(s.modified_pages(), BTreeSet::from([1, 2]));
        assert!(!s.has_automatic_draft(&doc));
        s.clear(Some(1))?;
        assert_eq!(s.modified_pages(), BTreeSet::from([2]));
        assert!(s.is_excluded(1) && !s.has_automatic_draft(&doc));
        s.exclude(1, false)?;
        assert!(s.has_automatic_draft(&doc));
        doc["protected"] = json!(true);
        assert!(!s.has_automatic_draft(&doc));
        Ok(())
    }

    #[test]
    fn search_uses_current_draft_then_only_real_automatic_candidates() -> Result<()> {
        let mut session = OcrSession::default();
        let mut doc = meta(1, 3, &[]);
        doc["ocrSaved"] = json!([2]);
        let query = |page| json!({"page":page,"term":"対象"});
        // A raw inspect or export cache is not a search index.
        assert!(!session.prepare_find(&mut query(1), &doc)?);
        session.automatic(&json!({"page":1,"model":"mixed-v1","manual":90,"orient":true}))?;
        for n in 1..=3 {
            session.register(&scope(n), &review(n))?;
            session.correct(n, 2, "対象", false)?;
            let mut search = query(n);
            assert!(session.prepare_find(&mut search, &doc)?);
            assert_eq!(search["model"], "standard");
            assert_eq!(search["ocrDraft"]["edits"]["2"]["text"], "対象");
            assert_eq!(search["ocrDraft"]["region"][2], 20.);
        }
        session.clear(None)?;
        let mut automatic = query(1);
        assert!(session.prepare_find(&mut automatic, &doc)?);
        assert_eq!(automatic["model"], "mixed-v1");
        assert_eq!(automatic["manual"], 90);
        assert_eq!(automatic["orient"], false);
        assert!(automatic.get("ocrDraft").is_none());
        assert!(!session.prepare_find(&mut query(2), &doc)?);
        assert!(!session.prepare_find(&mut query(3), &doc)?);
        let mut gui = query(2);
        gui["ocrSearch"] = json!({"manual":scope(2),"excluded":true});
        assert!(session.prepare_find(&mut gui, &doc)?);
        assert!(gui.get("ocrSearch").is_none());
        assert_eq!(gui["ocrDraft"]["page"], 2);
        gui["ocrSearch"] = json!({"excluded":true});
        assert!(!session.prepare_find(&mut gui, &doc)?);
        let mut cached = query(3);
        cached["ocrSearch"] = json!({"indexed":true,"excluded":false});
        assert!(!session.prepare_find(&mut cached, &doc)?);
        cached["ocrSearch"] = json!({"automatic":{"page":3,"model":"standard","orient":true}});
        assert!(session.prepare_find(&mut cached, &doc)?);
        Ok(())
    }

    #[test]
    fn status_replaces_automatic_candidates_without_widening_manual_scopes() -> Result<()> {
        let mut s = OcrSession::default();
        let doc = meta(1, 3, &[]);
        s.automatic(&json!({"page":1,"model":"standard"}))?;
        s.register(&scope(2), &review(2))?;
        s.after(
            "ocrStatus",
            &json!({"model":"mixed-v1","orient":true,"turns":{"3":90}}),
            &doc,
            &doc,
            &mut json!({"automatic":[2,3]}),
        )?;
        let selected = s.drafts(true, &doc);
        assert_eq!(selected.as_array().unwrap().len(), 2);
        assert_eq!(selected[0]["model"], "standard");
        assert_eq!(selected[1]["model"], "mixed-v1");
        assert_eq!(selected[1]["manual"], 90);
        Ok(())
    }
}
