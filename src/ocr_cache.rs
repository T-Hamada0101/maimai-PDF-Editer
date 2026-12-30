//! The background job only owns a raster and the inference engine. PDFium,
//! revision bookkeeping and the complete result map stay on the PDF thread.
use super::{
    CancelToken, Document, Inference, Line, Model, PageResult, Raster, RecognitionKey, Recognizer,
    Word, orientation, page_image,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, rc::Rc, thread, time::Instant};

// Stop speculative work for very large documents. Retain all existing hits.
const AUTO_BUDGET: usize = 128 * 1024 * 1024;

pub(super) struct Job {
    key: RecognitionKey,
    cancel: CancelToken,
    handle: thread::JoinHandle<(Inference, Result<PageResult>)>,
}
impl Drop for Recognizer {
    fn drop(&mut self) {
        if let Some(job) = self.pending.take() {
            job.cancel.cancel();
            let _ = job.handle.join();
        }
    }
}

#[derive(Clone, Copy)]
struct Page {
    rev: usize,
    number: usize,
    model: Model,
    turn: Option<u32>,
}
impl Page {
    fn key(self, pixels: super::Fingerprint) -> RecognitionKey {
        RecognitionKey {
            pixels,
            model: self.model,
            turn: self.turn,
        }
    }
}
impl PageResult {
    // Count the owned buffers by capacity. This is a payload estimate, not
    // the process working set (model weights, PDFium, allocator overhead, UI).
    fn retained_bytes(&self) -> usize {
        size_of::<Self>()
            + 2 * size_of::<usize>()
            + self.engine.capacity()
            + self.lines.capacity() * size_of::<Line>()
            + self
                .lines
                .iter()
                .map(|line| {
                    line.text.capacity()
                        + line.words.capacity() * size_of::<Word>()
                        + line
                            .words
                            .iter()
                            .map(|word| word.text.capacity())
                            .sum::<usize>()
                })
                .sum::<usize>()
    }
}
fn table_bytes<K, V>(map: &HashMap<K, V>) -> usize {
    map.capacity() * (size_of::<(K, V)>() + 1)
}

impl Recognizer {
    pub fn cache_bytes(&self) -> usize {
        self.result_bytes
            + table_bytes(&self.results)
            + table_bytes(&self.stamps)
            + table_bytes(&self.angles)
    }
    fn store(&mut self, key: RecognitionKey, result: PageResult) -> Rc<PageResult> {
        self.results
            .entry(key)
            .or_insert_with(|| {
                self.result_bytes += result.retained_bytes();
                Rc::new(result)
            })
            .clone()
    }
    fn known(&self, page: Page) -> Option<RecognitionKey> {
        self.stamps
            .get(&(page.rev, page.number))
            .map(|&stamp| page.key(stamp))
    }
    fn ready(&self, page: Page) -> Option<Rc<PageResult>> {
        self.results.get(&self.known(page)?).cloned()
    }
    fn prepare(
        &mut self,
        doc: &Document,
        page: Page,
        size: [f32; 2],
    ) -> Result<(RecognitionKey, Raster)> {
        let bmp = page_image(doc, page.number, size)?;
        let stamp = *self
            .stamps
            .entry((page.rev, page.number))
            .or_insert_with(|| {
                Sha256::new()
                    .chain_update(size[0].to_le_bytes())
                    .chain_update(size[1].to_le_bytes())
                    .chain_update(bmp.width.to_le_bytes())
                    .chain_update(bmp.height.to_le_bytes())
                    .chain_update(&bmp.pixels)
                    .finalize()
                    .into()
            });
        Ok((page.key(stamp), bmp))
    }
    // Only a manual request may wait. A different manual page takes priority
    // at the next cancellable inference step. An identical request joins the job.
    fn collect(&mut self, wanted: Option<RecognitionKey>, manual: bool) -> Result<()> {
        let Some(job) = &self.pending else {
            return Ok(());
        };
        let same = Some(job.key) == wanted;
        if !job.handle.is_finished() {
            if !manual {
                return Ok(());
            }
            if !same {
                job.cancel.cancel()
            }
        }
        let job = self.pending.take().unwrap();
        let (engine, value) = job
            .handle
            .join()
            .map_err(|_| anyhow::anyhow!("自動OCRが中断されました。"))?;
        self.inference = engine;
        match value {
            Ok(result) => {
                self.store(job.key, result);
            }
            Err(e) if same => return Err(e),
            Err(_) => {} // A different model, revision or page is now wanted.
        }
        Ok(())
    }
    pub fn page(
        &mut self,
        doc: &Document,
        page: usize,
        model: Model,
        orient: bool,
        manual: Option<u64>,
        revision: usize,
    ) -> Result<(Rc<PageResult>, bool)> {
        let start = Instant::now();
        ensure!(
            !doc.protected && doc.extract,
            "保護された文書のOCRは画面での確認のみ可能です。"
        );
        let size = doc.points(page)?;
        let turn = orientation(orient, manual)?;
        let page = Page {
            rev: revision,
            number: page,
            model,
            turn,
        };
        if let Some(result) = self.ready(page) {
            return Ok((result, true));
        }
        self.collect(self.known(page), true)?;
        if let Some(result) = self.ready(page) {
            return Ok((result, true));
        }
        let (key, bmp) = self.prepare(doc, page, size)?;
        if let Some(result) = self.results.get(&key) {
            return Ok((result.clone(), true));
        }
        let result = self
            .inference
            .recognize_image(bmp, size, model, turn, start, None)?;
        Ok((self.store(key, result), false))
    }

    fn prime(&mut self, doc: &Document, page: Page, poll: bool) -> Result<&'static str> {
        let start = Instant::now();
        let size = doc.points(page.number)?;
        self.collect(self.known(page), false)?;
        if self.ready(page).is_some() {
            return Ok("ready");
        }
        if self.pending.is_some() {
            return Ok("pending");
        }
        // Polling can never start a new job after pause, a revision change
        // or manual preemption of an earlier job.
        if poll {
            return Ok("idle");
        }
        if self.cache_bytes() >= AUTO_BUDGET {
            return Ok("limit");
        }
        let (key, bmp) = self.prepare(doc, page, size)?;
        if self.results.contains_key(&key) {
            return Ok("ready");
        }
        let mut engine = std::mem::take(&mut self.inference);
        let cancel = CancelToken::new();
        let token = cancel.clone();
        let handle = thread::Builder::new()
            .name("ocr-idle".into())
            .spawn(move || {
                let value =
                    engine.recognize_image(bmp, size, key.model, key.turn, start, Some(&token));
                (engine, value)
            })?;
        self.pending = Some(Job {
            key,
            cancel,
            handle,
        });
        Ok("pending")
    }

    pub fn cache_command(&mut self, doc: &Document, rev: usize, q: &Value) -> Result<Value> {
        ensure!(
            !doc.protected && doc.extract,
            "このPDFでは自動OCRや認識結果の検索はできません。"
        );
        let model = Model::parse(q["model"].as_str().unwrap_or("standard"))?;
        let orient = q["orient"] != false;
        if q["op"] == "ocrStatus" {
            // A revision or settings change can retire a UI poll while
            // inference is still finishing. Publish its result exactly once.
            self.collect(None, false)?;
            let turns: Option<HashMap<usize, u64>> = serde_json::from_value(q["turns"].clone())?;
            let mut pages = Vec::new();
            let mut pending = None;
            for number in 1..=doc.sizes.len() {
                let manual = turns.as_ref().and_then(|t| t.get(&number)).copied();
                let turn = orientation(orient, manual)?;
                let page = Page {
                    rev,
                    number,
                    model,
                    turn,
                };
                if self.ready(page).is_some() {
                    pages.push(number);
                } else if self
                    .pending
                    .as_ref()
                    .is_some_and(|job| self.known(page) == Some(job.key))
                {
                    pending = Some(number);
                }
            }
            return Ok(json!({"pages":pages,"pending":pending,"bytes":self.cache_bytes()}));
        }
        let number = q["page"].as_u64().context("ページを指定してください。")? as usize;
        doc.points(number)?;
        let turn = orientation(orient, serde_json::from_value(q["manual"].clone())?)?;
        let page = Page {
            rev,
            number,
            model,
            turn,
        };
        if q["op"] == "ocrFind" {
            let term = q["term"].as_str().context("検索語を指定してください。")?;
            ensure!(term.len() <= 1024, "検索語が長すぎます。");
            let Some(result) = self.ready(page) else {
                return Ok(Value::Null);
            };
            return result.find(doc, number, term);
        }
        let status = self.prime(doc, page, q["poll"] == true)?;
        // Once the queue is drained or paused, the cached text alone is
        // sufficient for searches and reviews. Drop the idle model and pool.
        if (status == "limit" || q["last"] == true && status == "ready")
            && matches!(self.inference.loaded, Some((_, true, _)))
        {
            self.inference = Inference::default();
        }
        Ok(json!({"status":status, "bytes":self.cache_bytes()}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Recognizer, Page, RecognitionKey) {
        let page = Page {
            rev: 1,
            number: 1,
            model: Model::Standard,
            turn: None,
        };
        let mut cache = Recognizer::default();
        cache.stamps.insert((1, 1), [3; 32]);
        (cache, page, page.key([3; 32]))
    }
    fn empty_page() -> PageResult {
        PageResult {
            model: Model::Standard,
            width: 400.,
            height: 600.,
            engine: "test".into(),
            ms: 4.,
            lines: Vec::new(),
            angle: 0,
        }
    }
    #[test]
    fn blank_page_reuse_counts_once_and_is_scoped_to_settings() {
        let (mut cache, page, key) = setup();
        let original = cache.store(key, empty_page());
        let bytes = cache.cache_bytes();
        assert!(bytes > size_of::<PageResult>());
        assert!(Rc::ptr_eq(&cache.store(key, empty_page()), &original));
        assert_eq!(bytes, cache.cache_bytes());
        assert!(
            cache
                .ready(Page {
                    model: Model::MixedV1,
                    ..page
                })
                .is_none()
        );
        assert!(
            cache
                .ready(Page {
                    turn: Some(0),
                    ..page
                })
                .is_none()
        );
        assert!(cache.ready(Page { rev: 2, ..page }).is_none());
        cache.stamps.insert((2, 3), key.pixels);
        assert!(Rc::ptr_eq(
            &cache
                .ready(Page {
                    rev: 2,
                    number: 3,
                    ..page
                })
                .unwrap(),
            &original
        ));
    }
    #[test]
    fn a_manual_request_joins_or_preempts_but_never_duplicates() {
        let (mut cache, page, key) = setup();
        let cancel = CancelToken::new();
        let flag = cancel.clone();
        cache.pending = Some(Job {
            key,
            cancel,
            handle: thread::spawn(move || {
                assert!(!flag.is_cancelled());
                (Inference::default(), Ok(empty_page()))
            }),
        });
        cache.collect(Some(key), true).unwrap();
        assert!(cache.pending.is_none() && cache.ready(page).is_some());
        let cancel = CancelToken::new();
        let flag = cancel.clone();
        let mut other = key;
        other.turn = Some(90);
        cache.pending = Some(Job {
            key: other,
            cancel,
            handle: thread::spawn(move || {
                let start = Instant::now();
                while !flag.is_cancelled() {
                    assert!(start.elapsed().as_secs() < 5);
                    thread::yield_now();
                }
                (Inference::default(), Err(anyhow::anyhow!("cancelled")))
            }),
        });
        cache.collect(Some(key), false).unwrap();
        assert!(cache.pending.is_some());
        cache.collect(Some(key), true).unwrap();
        assert!(cache.pending.is_none() && cache.ready(page).is_some());
        assert!(!cache.results.contains_key(&other));
    }
}
