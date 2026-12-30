//! Bounded, read-only helpers for the first full-text scan of a long PDF.
//! PDFium stays single-threaded in each AppContainer. Only the main worker
//! can edit the session. A failed helper never prevents a serial retry.
use super::{
    Request, Session,
    readers::{capacity, open_reader},
};
use crate::{engine::text_window, sandbox::Worker};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

pub(super) struct Scan {
    token: u64,
    cancelled: Arc<AtomicBool>,
    loading: Option<thread::JoinHandle<Vec<Worker>>>,
    ahead: Option<ReadAhead>,
}
impl Drop for Scan {
    fn drop(&mut self) {
        // Do not leave a PDF snapshot or detached startup task after a close.
        if let Some(handle) = self.loading.take() {
            self.cancelled.store(true, Ordering::Release);
            let _ = handle.join();
        }
    }
}

fn page_text(worker: &mut Worker, page: usize) -> Result<Value> {
    let (mut result, _) =
        worker.request(json!({"op":"content","page":page,"detail":false}), &[])?;
    ensure!(
        result["text"].is_string(),
        "ページの文字を取得できませんでした。"
    );
    Ok(result["text"].take())
}

fn serial_text(worker: &mut Worker, page: usize) -> Result<Value> {
    let (rows, _) = worker.request(json!({"op":"searchRun","page":page}), &[])?;
    Ok(rows)
}

// Keep at most two pages per helper in flight, in PDF order. A slow page
// does not hold a barrier over the whole group. The main worker can claim
// queued work but never shares a document handle with another thread.
type PageRequest = (usize, mpsc::Sender<Value>);
struct ReadAhead {
    jobs: Option<mpsc::SyncSender<PageRequest>>,
    // A failed last reader must disconnect the queue, including unsent replies.
    queue: Weak<Mutex<mpsc::Receiver<PageRequest>>>,
    threads: Vec<thread::JoinHandle<()>>,
    pending: VecDeque<(usize, mpsc::Receiver<Value>)>,
    cancelled: Arc<AtomicBool>,
}
impl Drop for ReadAhead {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        self.jobs.take();
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
    }
}
impl ReadAhead {
    fn start(
        workers: Vec<impl FnMut(usize) -> Result<Value> + Send + 'static>,
        cancelled: Arc<AtomicBool>,
    ) -> Self {
        let (jobs, rx) = mpsc::sync_channel::<PageRequest>(workers.len() * 2);
        let queue = Arc::new(Mutex::new(rx));
        let mut threads = vec![];
        for mut worker in workers {
            let rx = queue.clone();
            let stop = cancelled.clone();
            if let Ok(task) = thread::Builder::new()
                .name("pdf-search".into())
                .spawn(move || {
                    while !stop.load(Ordering::Acquire) {
                        let message = {
                            let Ok(queue) = rx.lock() else { break };
                            queue.recv()
                        };
                        let Ok((page, reply)) = message else { break };
                        if stop.load(Ordering::Acquire) {
                            break;
                        }
                        let Ok(text) = worker(page) else {
                            break;
                        };
                        let _ = reply.send(text);
                    }
                })
            {
                threads.push(task);
            }
        }
        Self {
            jobs: Some(jobs),
            queue: Arc::downgrade(&queue),
            threads,
            pending: VecDeque::new(),
            cancelled,
        }
    }

    fn read(
        &mut self,
        page: usize,
        last: usize,
        mut primary: impl FnMut(usize) -> Result<Value>,
    ) -> Result<Value> {
        // A partial index or a new search may skip already cached pages.
        while self.pending.front().is_some_and(|(n, _)| *n < page) {
            self.pending.pop_front();
        }
        let current = self.pending.pop_front().filter(|(n, _)| *n == page);
        if current.is_none() {
            self.pending.clear();
        }
        let Some(jobs) = &self.jobs else {
            return primary(page);
        };
        let mut next = self.pending.back().map_or(page, |(n, _)| *n);
        while next < last && self.pending.len() < self.threads.len() * 2 {
            let (tx, rx) = mpsc::channel();
            next += 1;
            if jobs.try_send((next, tx)).is_err() {
                break;
            }
            self.pending.push_back((next, rx));
        }
        if let Some((_, rx)) = current {
            if let Ok(text) = rx.try_recv() {
                return Ok(text);
            }
            // Assist one busy lane without blocking on the queue lock.
            let work = self
                .queue
                .upgrade()
                .and_then(|q| q.try_lock().ok()?.try_recv().ok());
            if let Some((n, reply)) = work
                && let Ok(text) = primary(n)
            {
                let _ = reply.send(text);
            }
            if let Ok(text) = rx.recv() {
                return Ok(text);
            }
        }
        // The first page, and any failed helper, use the authoritative worker.
        primary(page)
    }
}

impl Scan {
    fn start(token: u64, main: &mut Worker, pages: usize, remaining: usize, bytes: u64) -> Self {
        let count = capacity(remaining, bytes, 0);
        let mut scan = Self {
            token,
            cancelled: Arc::new(AtomicBool::new(false)),
            loading: None,
            ahead: None,
        };
        if count == 0 {
            return scan;
        }
        // The worker's "save" returns its current in-memory snapshot verbatim.
        // No path, disk write, "saved" notification or history change is involved.
        if let Ok((_, data)) = main.request(json!({"op":"save"}), &[])
            && data.len() as u64 == bytes
        {
            let cancelled = scan.cancelled.clone();
            scan.loading = thread::Builder::new()
                .name("pdf-text-load".into())
                .spawn(move || {
                    thread::scope(|scope| {
                        let tasks: Vec<_> = (0..count)
                            .filter_map(|_| {
                                thread::Builder::new()
                                    .spawn_scoped(scope, || open_reader(&data, pages, &cancelled))
                                    .ok()
                            })
                            .collect();
                        tasks
                            .into_iter()
                            .filter_map(|task| {
                                let reader = task.join().ok()?;
                                #[cfg(feature = "ui-test")]
                                if let Err(e) = &reader {
                                    crate::browser::trace(&format!(
                                        "Text reader unavailable: {e:#}"
                                    ));
                                }
                                reader.ok()
                            })
                            .collect()
                    })
                })
                .ok();
        }
        scan
    }

    fn read(&mut self, main: &mut Worker, page: usize, remaining: usize) -> Result<Value> {
        if self
            .loading
            .as_ref()
            .is_some_and(thread::JoinHandle::is_finished)
        {
            let workers = self.loading.take().unwrap().join().unwrap_or_default();
            let readers = workers
                .into_iter()
                .map(|mut worker| move |n| page_text(&mut worker, n))
                .collect();
            let ahead = ReadAhead::start(readers, self.cancelled.clone());
            #[cfg(feature = "ui-test")]
            crate::browser::trace(&format!("Text scan helpers {}", ahead.threads.len()));
            self.ahead = Some(ahead);
        }
        let Some(ahead) = &mut self.ahead else {
            return serial_text(main, page);
        };
        let last = page + remaining - 1;
        text_window(page, last, |n| {
            ahead.read(n, last, |number| page_text(main, number))
        })
    }
}

impl Session {
    pub(super) fn search_text(&mut self, r: &Request) -> Result<Value> {
        let token = r.body["scan"]
            .as_u64()
            .context("検索を開始してください。")?;
        if r.op == "endSearch" {
            if self.scan.as_ref().is_some_and(|s| s.token == token) {
                self.scan = None;
            }
            return Ok(Value::Null);
        }
        let pages = self.meta["sizes"]
            .as_array()
            .context("PDFを開いてください。")?
            .len();
        let page = r.body["page"].as_u64().unwrap_or(0) as usize;
        ensure!((1..=pages).contains(&page), "ページ番号が範囲外です。");
        let main = self.worker.as_mut().context("PDFを開いてください。")?;
        if self.scan.as_ref().is_none_or(|s| s.token != token) {
            self.scan = None;
            // Measure the actual document, not just its file size. When a
            // short burst returns many pages, one IPC per page costs more
            // than reading the text. Recheck after each burst in mixed PDFs.
            let rows = serial_text(main, page)?;
            let count = rows
                .as_array()
                .context("検索結果を取得できませんでした。")?
                .len();
            let remaining = (pages - page + 1).saturating_sub(count);
            if count < 32 && remaining >= 48 {
                let bytes = self.meta["bytes"].as_u64().unwrap_or(u64::MAX);
                self.scan = Some(Scan::start(token, main, pages, remaining, bytes));
            }
            return Ok(rows);
        }
        self.scan
            .as_mut()
            .unwrap()
            .read(main, page, pages - page + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn numbered(n: usize) -> Result<Value> {
        Ok(json!(n))
    }

    #[test]
    fn text_window_keeps_offsets_and_retries_the_first_unreadable_page() -> Result<()> {
        let read = |n: usize| {
            ensure!(n != 8, "unreadable page");
            Ok(json!(n.to_string()))
        };
        assert_eq!(text_window(6, 10, read)?, json!(["6", "7"]));
        assert!(text_window(8, 10, read).is_err());
        assert!(text_window(0, 10, read).is_err());
        assert_eq!(text_window(10, 10, read)?, json!(["10"]));
        let large = text_window(1, 10, |_| Ok(Value::String("a".repeat(1024 * 1024))))?;
        assert_eq!(large.as_array().unwrap().len(), 1);
        Ok(())
    }

    #[test]
    fn ordered_bounded_read_ahead_handles_skips_and_cancellation() -> Result<()> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut pool = ReadAhead::start(vec![numbered; 3], cancelled.clone());
        for page in (1..=40).chain(44..=60).chain(24..=38).chain(90..=92) {
            assert_eq!(pool.read(page, 100, numbered)?, json!(page));
            assert!(pool.pending.len() <= 6);
        }
        drop(pool);
        assert!(cancelled.load(Ordering::Acquire));
        Ok(())
    }

    #[test]
    fn lost_reader_retries_current_and_queued_pages() -> Result<()> {
        let (tx, rx) = mpsc::channel();
        let fail = move |page| {
            let _ = tx.send(page);
            anyhow::bail!("simulated reader failure")
        };
        let mut pool = ReadAhead::start(vec![fail], Arc::new(AtomicBool::new(false)));
        assert_eq!(pool.read(1, 8, numbered)?, json!(1));
        assert_eq!(rx.recv_timeout(Duration::from_secs(3))?, 2);
        for page in 2..=8 {
            assert_eq!(pool.read(page, 8, numbered)?, json!(page));
        }
        Ok(())
    }
}
