//! Optional, bounded readers for a burst of page thumbnails. Each reader
//! owns one PDFium instance in an isolated process. The document worker stays
//! free for navigation and edits. The UI retries missed tiles on that worker.
use super::{Event, Request, Sender, Session, preview_event, readers};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

struct Tile {
    id: u64,
    page: u64,
    edge: u64,
    shared: bool,
}

#[derive(Default)]
pub(super) struct Pool {
    lanes: Vec<mpsc::SyncSender<Tile>>,
    threads: Vec<thread::JoinHandle<()>>,
    cancelled: Arc<AtomicBool>,
}
impl Pool {
    // Leaving the grid must not hold the document worker behind the last
    // thumbnail. A reader will finish at most one outstanding PDFium call.
    fn stop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        self.lanes.clear();
    }
}
impl Drop for Pool {
    fn drop(&mut self) {
        self.stop();
        for th in self.threads.drain(..) {
            let _ = th.join();
        }
    }
}

fn run(
    reader: mpsc::Receiver<Tile>,
    ui: Sender,
    data: Arc<Vec<u8>>,
    pages: usize,
    cancelled: Arc<AtomicBool>,
) {
    let mut child = readers::open_reader(&data, pages, &cancelled).ok();
    drop(data);
    // End abandoned sessions even if the WebView becomes unresponsive.
    while let Ok(tile) = reader.recv_timeout(Duration::from_secs(8)) {
        let rendered = child
            .as_mut()
            .filter(|_| !cancelled.load(Ordering::Acquire))
            .and_then(|worker| {
                let (_, png) = worker
                    .request(
                        json!({"op":"render","page":tile.page,"edge":tile.edge,"color":true}),
                        &[],
                    )
                    .ok()?;
                preview_event(tile.id, tile.shared, png).ok()
            });
        ui.send(rendered.unwrap_or(Event::Reply(tile.id, Ok(Value::Null))));
    }
    // A submission can race the idle timeout while the receiver still exists.
    // Release PDFium now and answer any late requests until the pool is closed.
    drop(child);
    for tile in reader {
        ui.send(Event::Reply(tile.id, Ok(Value::Null)));
    }
}

impl Session {
    pub(super) fn thumbnail_readers(&mut self, r: &Request, ui: &Sender) -> Result<Value> {
        if r.body["enable"] != true {
            if let Some(pool) = &mut self.thumbnails {
                pool.stop();
            }
            return Ok(json!(0));
        }
        let pages = self.meta["sizes"].as_array().map_or(0, Vec::len);
        let bytes = self.meta["bytes"].as_u64().unwrap_or(u64::MAX);
        if self.scan.is_some()
            || self.meta["protected"] != false
            || self.meta["extract"] != true
            || bytes < 8 * readers::MIB
            || r.body["rev"] != self.meta["rev"]
        {
            return Ok(json!(0));
        }
        if let Some(pool) = &self.thumbnails
            && !pool.lanes.is_empty()
        {
            return Ok(json!(pool.lanes.len()));
        }
        self.thumbnails = None;
        let count = readers::capacity(pages, bytes, r.body["tiles"].as_u64().unwrap_or(0));
        if count == 0 {
            return Ok(json!(0));
        }
        let main = self.worker.as_mut().context("文書を開いてください。")?;
        // Use the current in-memory revision, never the original path. This
        // internal operation does not write a file or mark the document saved.
        let (_, data) = main.request(json!({"op":"save"}), &[])?;
        if data.len() as u64 != bytes {
            return Ok(json!(0));
        }
        let data = Arc::new(data);
        let mut pool = Pool::default();
        for _ in 0..count {
            let (tx, rx) = mpsc::sync_channel(1);
            let ui = ui.clone();
            let data = data.clone();
            let cancelled = pool.cancelled.clone();
            if let Ok(th) = thread::Builder::new()
                .name("pdf-thumbnail".into())
                .spawn(move || run(rx, ui, data, pages, cancelled))
            {
                pool.lanes.push(tx);
                pool.threads.push(th);
            }
        }
        let started = pool.lanes.len();
        #[cfg(feature = "ui-test")]
        crate::browser::trace(&format!("Thumbnail readers {started}"));
        if started > 0 {
            self.thumbnails = Some(pool)
        }
        Ok(json!(started))
    }

    pub(super) fn submit_thumbnail(&self, r: &Request) -> Option<()> {
        let lane = r.body["thumbReader"].as_u64()?;
        let page = r.body["page"].as_u64()?;
        let edge = r.body["edge"].as_u64()?;
        if self.meta["rev"] != r.body["rev"]
            || self.meta["protected"] != false
            || r.body["color"] != true
            || !(1..=self.meta["sizes"].as_array()?.len() as u64).contains(&page)
            || !(96..=256).contains(&edge)
        {
            return None;
        }
        self.thumbnails
            .as_ref()?
            .lanes
            .get(usize::try_from(lane).ok()?)?
            .try_send(Tile {
                id: r.id,
                page,
                edge,
                shared: r.body["sharedPreview"] == true,
            })
            .ok()
    }
}
