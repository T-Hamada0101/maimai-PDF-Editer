//! Budget and isolation shared by short-lived thumbnail and text readers.
use crate::sandbox::Worker;
use anyhow::{Result, ensure};
use serde_json::json;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

pub(super) const MIB: u64 = 1024 * 1024;
const MAX_READERS: usize = 3;
const MAX_GRID_READERS: usize = 5;

fn helper_count(pages: usize, bytes: u64, cpus: usize, available: u64, tiles: u64) -> usize {
    if pages < 48 || bytes > 96 * MIB || cpus < 4 || available < 2048 * MIB {
        return 0;
    }
    // Keep headroom for the active page, OCR, WebView and other applications.
    // Amortize the extra document loads only for a large visible grid.
    // A small window and a text search keep the original, lower limit.
    let limit = if tiles >= 24 && cpus >= 12 && available >= 8192 * MIB {
        MAX_GRID_READERS
    } else {
        MAX_READERS
    };
    limit
        .min(cpus / 2 - 1)
        .min((available / (1024 * MIB) - 1) as usize)
}

fn free_memory() -> u64 {
    let mut state = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: the output structure has its documented length and lives through the call.
    if unsafe { GlobalMemoryStatusEx(&mut state) } == 0 {
        return 0;
    }
    state.ullAvailPhys.min(state.ullAvailPageFile)
}

pub(super) fn capacity(pages: usize, bytes: u64, tiles: u64) -> usize {
    let cpus = thread::available_parallelism().map_or(1, usize::from);
    helper_count(pages, bytes, cpus, free_memory(), tiles)
}

pub(super) fn open_reader(data: &[u8], pages: usize, cancelled: &AtomicBool) -> Result<Worker> {
    ensure!(
        !cancelled.load(Ordering::Acquire),
        "読み込みを終了しました。"
    );
    let mut child = Worker::reader()?;
    // A close/cancel during AppContainer startup need not send a snapshot.
    ensure!(
        !cancelled.load(Ordering::Acquire),
        "読み込みを終了しました。"
    );
    let (meta, _) = child.request(json!({"op":"load"}), data)?;
    ensure!(
        meta["protected"] == false
            && meta["extract"] == true
            && meta["sizes"].as_array().map(Vec::len) == Some(pages),
        "文書の状態が変わりました。"
    );
    Ok(child)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn memory_and_cpu_budget() {
        let gb = 1024 * MIB;
        assert_eq!(helper_count(47, MIB, 16, 16 * gb, 50), 0);
        assert_eq!(helper_count(48, 96 * MIB + 1, 16, 16 * gb, 50), 0);
        assert_eq!(helper_count(500, MIB, 3, 16 * gb, 50), 0);
        assert_eq!(helper_count(500, MIB, 8, 2 * gb - 1, 50), 0);
        assert_eq!(helper_count(500, MIB, 4, 16 * gb, 50), 1);
        assert_eq!(helper_count(500, MIB, 8, 3 * gb, 50), 2);
        assert_eq!(helper_count(500, MIB, 64, 16 * gb, 0), 3);
    }
    #[test]
    fn large_grid_needs_spare_cpu_and_memory() {
        let gb = 1024 * MIB;
        assert_eq!(helper_count(500, MIB, 16, 16 * gb, 23), 3);
        assert_eq!(helper_count(500, MIB, 11, 16 * gb, 24), 3);
        assert_eq!(helper_count(500, MIB, 16, 8 * gb - 1, 24), 3);
        assert_eq!(helper_count(500, MIB, 12, 8 * gb, 24), 5);
        assert_eq!(helper_count(500, MIB, 64, 32 * gb, u64::MAX), 5);
    }
}
