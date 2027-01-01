//! GUI input review and user-only link actions. No paths or URLs from WebView.
use super::*;
use crate::safety;
use std::time::{Duration, Instant};

pub(super) struct LinkTicket {
    request: u64,
    page: u64,
    index: usize,
    address: String,
}

pub(super) struct Pending {
    ticket: u64,
    path: PathBuf,
    bytes: Vec<u8>,
    insertion: Option<Request>,
    generation: u64,
}

impl Session {
    pub(super) fn gui_input(
        &mut self,
        path: PathBuf,
        ticket: u64,
        insertion: Option<Request>,
    ) -> Result<Value> {
        self.review = None;
        let bytes = read(&path, true)?;
        let reasons = safety::quick(&path, &bytes)?;
        let pending = Pending {
            ticket,
            path,
            bytes,
            insertion,
            generation: self.generation,
        };
        if reasons.is_empty() {
            return self.accept_input(pending);
        }
        self.review = Some(pending);
        Ok(json!({"reviewTicket":ticket,"reasons":reasons}))
    }
    fn accept_input(&mut self, p: Pending) -> Result<Value> {
        ensure!(p.generation == self.generation, "文書が変更されています。");
        if let Some(r) = p.insertion {
            self.inserting = Some(p.bytes);
            let result = self.command(r, &AtomicBool::new(false), &|_, _| {});
            self.inserting = None;
            result
        } else {
            self.open_bytes(&p.path, p.bytes)
        }
    }
    pub(super) fn decide_input(&mut self, r: &Request) -> Result<Value> {
        let p = self
            .review
            .take()
            .filter(|p| r.body["ticket"] == p.ticket)
            .context("確認対象が変わりました。")?;
        if r.op == "reviewCancel" {
            return Ok(Value::Null);
        }
        self.accept_input(p)
    }

    pub(super) fn detailed(
        &mut self,
        r: &Request,
        ui: &Sender,
        cancel: &AtomicBool,
    ) -> Result<Value> {
        static RUNNING: AtomicBool = AtomicBool::new(false);
        ensure!(
            !RUNNING.swap(true, Ordering::AcqRel),
            "別の文書を検査中です。"
        );
        struct Guard;
        impl Drop for Guard {
            fn drop(&mut self) {
                RUNNING.store(false, Ordering::Release)
            }
        }
        let _guard = Guard;
        // Never inspect a re-opened path or mutate the editor's active worker.
        let snapshot;
        let bytes = if let Some(ticket) = r.body["ticket"].as_u64() {
            &self
                .review
                .as_ref()
                .filter(|p| ticket == p.ticket && p.generation == self.generation)
                .context("確認対象が変わりました。")?
                .bytes
        } else {
            self.check_revision(r)?;
            snapshot = self
                .worker
                .as_mut()
                .unwrap()
                .request(json!({"op":"safetySnapshot"}), &[])?
                .1;
            &snapshot
        };
        let mut reader = Worker::inspector()?;
        let (meta, _) = reader.request(json!({"op":"load"}), bytes)?;
        let total = meta["sizes"]
            .as_array()
            .context("検査対象を読み込めません。")?
            .len();
        ensure!((1..=10000).contains(&total), "ページ数を確認できません。");
        let (v, _) = reader.request(json!({"op":"safetyStructure"}), &[])?;
        let mut notes: Vec<String> = serde_json::from_value(v)?;
        if meta["protected"] == true || meta["extract"] != true {
            notes.push("文書の権限により本文と外部URLは未確認です。".into());
        }
        let start = Instant::now();
        let mut pages = 0;
        let mut count = 0;
        let mut alerts = 0;
        let mut missing = 0;
        for n in 1..=total {
            if cancel.load(Ordering::Acquire) || start.elapsed() > Duration::from_secs(120) {
                break;
            }
            let Ok((result, _)) =
                reader.request(json!({"op":"safetyPage","page":n,"all":true}), &[])
            else {
                notes.push(format!("{n}ページの解析を完了できませんでした。"));
                break;
            };
            let mut reasons = std::collections::BTreeSet::new();
            for item in result["links"]
                .as_array()
                .context("リンクを確認できません。")?
            {
                count += 1;
                if item["level"] != 0 {
                    alerts += 1
                }
                for reason in item["notes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    reasons.insert(reason);
                }
            }
            for text in result["notes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                reasons.insert(text);
            }
            if !reasons.is_empty() {
                if notes.len() < 100 {
                    notes.push(format!(
                        "{n}ページ　{}",
                        reasons.into_iter().collect::<Vec<_>>().join("、")
                    ))
                } else {
                    missing += 1
                }
            }
            pages = n;
            if n == 1 || n == total || n.is_multiple_of((total / 200).max(1)) {
                ui.send(Event::Progress(r.tab, n, total));
            }
        }
        if missing > 0 {
            notes.push(format!(
                "ほか{missing}ページの注意点は一覧から省略しました。"
            ))
        }
        Ok(json!({"pages":pages,"total":total,"count":count,"alerts":alerts,"notes":notes}))
    }

    pub(super) fn gui_links(&mut self, r: &Request, ui: &Sender) -> Result<Value> {
        let pending = if r.op != "safetyPage" {
            self.link_ticket.take()
        } else {
            None
        };
        self.check_revision(r)?;
        ensure!(
            r.body["rev"] == self.meta["rev"],
            "文書が変更されています。"
        );
        let page = r.body["page"]
            .as_u64()
            .context("ページを指定してください。")?;
        let (mut result, _) = self
            .worker
            .as_mut()
            .unwrap()
            .request(json!({"op":"safetyPage","page":page}), &[])?;
        if r.op == "safetyPage" {
            result["generation"] = json!(self.generation);
            for link in result["links"]
                .as_array_mut()
                .context("リンクの取得に失敗しました。")?
            {
                link.as_object_mut()
                    .context("リンクの形式が不正です。")?
                    .remove("url");
            }
            return Ok(result);
        }
        ensure!(
            r.body["generation"] == self.generation
                && self.meta["extract"] == true
                && self.meta["protected"] == false,
            "文書が変更されたか、権限がありません。"
        );
        let id = r.body["index"]
            .as_u64()
            .context("リンクを選択してください。")? as usize;
        let item = &result["links"][id];
        ensure!(
            item["level"].as_u64().is_some_and(|v| v < 3),
            "このリンクは開けません。"
        );
        let target = item["url"].as_str().context("外部URLではありません。")?;
        // Never trust a worker-supplied command, display string or scheme.
        let checked = safety::assess(item["label"].as_str().unwrap_or(""), target);
        ensure!(
            checked["url"] == target && checked["level"].as_u64().is_some_and(|l| l < 3),
            "URLを確認できません。"
        );
        if r.op == "linkAddress" {
            self.link_ticket = Some(LinkTicket {
                request: r.id,
                page,
                index: id,
                address: target.into(),
            });
            return Ok(json!({"address":target,"token":r.id}));
        }
        ensure!(r.op == "openLink", "操作を確認できません。");
        ensure!(
            pending.is_some_and(|p| p.request == r.body["token"]
                && p.page == page
                && p.index == id
                && p.address == target),
            "リンク先をもう一度確認してください。"
        );
        confirm_and_open(ui.target, target, &checked)
    }
}
#[cfg(feature = "ui-test")]
fn confirm_and_open(_: usize, _: &str, checked: &Value) -> Result<Value> {
    // Instrumented builds never launch another application.
    Ok(json!({"testHost":checked["host"]}))
}
#[cfg(not(feature = "ui-test"))]
fn confirm_and_open(hwnd: usize, target: &str, checked: &Value) -> Result<Value> {
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    use windows::core::{HSTRING, PCWSTR};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO,
    };
    let host = checked["host"].as_str().context("接続先がありません。")?;
    let risk = if checked["level"] == 2 {
        "表示との相違・文字の偽装などに注意してください。\n"
    } else {
        ""
    };
    let text = format!(
        "{risk}既定のブラウザーで開きますか？\n\n接続先（ASCII）\n{host}\n\n{}\n\n転送後の接続先やサイトの安全性は確認できません。",
        target.chars().take(450).collect::<String>()
    );
    if crate::dialogs::message(
        hwnd as _,
        "外部サイトへの接続確認",
        &text,
        MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
    ) != IDYES
    {
        return Ok(Value::Bool(false));
    }
    // Strictly serialized, absolute HTTP(S); no shell command, arguments or file paths.
    let result = unsafe {
        ShellExecuteW(
            Some(windows::Win32::Foundation::HWND(hwnd as _)),
            &HSTRING::from("open"),
            &HSTRING::from(target),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    ensure!(result.0 as isize > 32, "ブラウザーを開けません。");
    Ok(Value::Bool(true))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safety_review_holds_original_input_and_consumes_ticket_once() -> Result<()> {
        let mut session = Session::default();
        let path = std::env::temp_dir().join(format!(
            "maimai-review-{}-{}.pdf",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        let bytes = b"%PDF-1.7\n%%EOF\nextra";
        let mut file = File::create_new(&path)?;
        file.write_all(bytes)?;
        drop(file);
        let result = session.gui_input(path.clone(), 31, None);
        std::fs::write(&path, b"changed")?;
        std::fs::remove_file(&path)?;
        assert_eq!(result?["reviewTicket"], 31);
        assert_eq!(session.review.as_ref().unwrap().bytes, bytes);
        assert!(session.worker.is_none());
        let cancel =
            serde_json::from_value(json!({"op":"reviewCancel","id":32,"tab":1,"ticket":31}))?;
        assert!(session.decide_input(&cancel)?.is_null());
        assert!(session.decide_input(&cancel).is_err());
        Ok(())
    }
}
