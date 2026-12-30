//! Volatile edits for printable, protected documents. Only original protected
//! bytes are retained as a snapshot. A draft never goes through the PDF writer.
use crate::pdf::{Document, ImageEdit, Overlay, PageEdit};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Rights {
    pub content: bool,
    pub annotate: bool,
    pub assemble: bool,
}

impl Rights {
    pub fn from_user(revision: i32, flags: u32) -> Self {
        // PDF user permission bits 3, 4, 6 and 11 (one-based). Revision 2
        // has no independent document assembly permission.
        if !(2..=6).contains(&revision) || flags & (1 << 2) == 0 {
            return Self::default();
        }
        let content = flags & (1 << 3) != 0;
        Self {
            content,
            annotate: flags & (1 << 5) != 0,
            assemble: if revision == 2 {
                content
            } else {
                flags & (1 << 10) != 0
            },
        }
    }

    pub fn permits(self, op: &str, action: &Value) -> bool {
        match op {
            "printNote" => self.annotate,
            "overlay" | "editBounds" => self.content,
            "image" => {
                self.content
                    && matches!(action.as_str(), Some("add" | "replace" | "delete" | "move"))
            }
            "pages" => {
                self.assemble
                    && matches!(
                        action.as_str(),
                        Some("rotate" | "move" | "delete" | "blank" | "insert" | "appendImage")
                    )
            }
            "undo" | "redo" => self.content || self.annotate || self.assemble,
            _ => false,
        }
    }
}

enum Change {
    Text(Vec<Overlay>),
    Note(Vec<Overlay>),
    Picture(ImageEdit, Vec<u8>),
    Pages(PageEdit, Vec<u8>),
}

impl Change {
    fn parse(q: &Value, bytes: Vec<u8>) -> Result<Self> {
        let op = q["op"].as_str().context("印刷用の操作が不明です。")?;
        Ok(match op {
            "overlay" | "printNote" => {
                let lines: Vec<Overlay> = serde_json::from_value(q["lines"].clone())?;
                ensure!(
                    q["turns"].is_null()
                        && !lines.is_empty()
                        && lines.len() <= 10_000
                        && lines.iter().all(|l| l.visible && l.angle == 0),
                    "印刷用の文字と位置を確認してください。"
                );
                if op == "printNote" {
                    ensure!(
                        lines
                            .iter()
                            .all(|l| l.replace.is_none() && !l.cover && l.page == lines[0].page)
                            && lines.iter().any(|l| !l.text.trim().is_empty()),
                        "注釈では本文を変更できません。"
                    );
                    Self::Note(lines)
                } else {
                    Self::Text(lines)
                }
            }
            "image" => Self::Picture(serde_json::from_value(q.clone())?, bytes),
            "pages" => Self::Pages(serde_json::from_value(q.clone())?, bytes),
            _ => bail!("この操作は印刷専用モードでは使えません。"),
        })
    }

    fn size(&self) -> usize {
        match self {
            Self::Text(lines) | Self::Note(lines) => {
                lines.len() * size_of::<Overlay>()
                    + lines.iter().map(|row| row.text.len()).sum::<usize>()
            }
            Self::Picture(_, bytes) => bytes.len(),
            Self::Pages(cmd, bytes) => bytes.len() + cmd.pages.len() * size_of::<usize>(),
        }
    }

    fn apply(&self, doc: &mut Document) -> Result<()> {
        match self {
            Self::Text(lines) => doc.print_text(lines),
            Self::Note(lines) => doc.print_notes(lines),
            Self::Picture(cmd, bytes) => doc.print_image(cmd, bytes),
            Self::Pages(cmd, bytes) => doc.print_pages(cmd, bytes),
        }
    }
}

#[derive(Default)]
pub struct History {
    changes: Vec<Change>,
    applied: usize,
}

impl History {
    pub fn undo(&self) -> bool {
        self.applied > 0
    }
    pub fn redo(&self) -> bool {
        self.applied < self.changes.len()
    }

    pub fn apply(&mut self, doc: &mut Document, q: &Value, bytes: Vec<u8>) -> Result<()> {
        let op = q["op"].as_str().context("印刷用の操作が不明です。")?;
        ensure!(doc.print_only(), "この文書は印刷専用モードではありません。");
        if op == "discardPrint" {
            let edited = self.undo();
            *self = Self::default();
            if edited {
                *doc = Document::from_shared(doc.snapshot())?;
            }
            return Ok(());
        }
        ensure!(
            doc.rights.permits(op, &q["action"]),
            "この操作は文書の権限で許可されていません。"
        );
        let mut next = self.applied;
        let change = match op {
            "undo" => {
                ensure!(self.undo(), "元に戻す変更がありません。");
                next -= 1;
                None
            }
            "redo" => {
                ensure!(self.redo(), "やり直す変更がありません。");
                next += 1;
                None
            }
            _ => {
                let change = Change::parse(q, bytes)?;
                let cost =
                    self.changes[..next].iter().map(Change::size).sum::<usize>() + change.size();
                ensure!(
                    next < 128 && cost <= 256 * 1024 * 1024,
                    "印刷用の一時変更が上限に達しました。変更を減らしてください。"
                );
                Some(change)
            }
        };
        // Replaying into a fresh, equally protected handle makes each command
        // transactional, including a failed image import or a partial edit.
        let mut draft = Document::from_shared(doc.snapshot())?;
        ensure!(
            draft.print_only() && draft.rights == doc.rights,
            "文書の権限を再確認できません。"
        );
        for step in self.changes[..next].iter().chain(change.iter()) {
            step.apply(&mut draft)?;
        }
        if let Some(step) = change {
            self.changes.truncate(next);
            self.changes.push(step);
            next += 1;
        }
        *doc = draft;
        self.applied = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;
    use serde_json::json;

    fn check_stamp(before: &[u8], after: &[u8], width: usize) {
        assert_eq!(before.len(), after.len());
        let mut ink = 0;
        for (i, (a, b)) in before
            .as_chunks::<4>()
            .0
            .iter()
            .zip(after.as_chunks::<4>().0)
            .enumerate()
        {
            if a == b {
                continue;
            }
            let (x, y) = (i % width, i / width);
            assert!(
                (48..=282).contains(&x) && (198..=237).contains(&y),
                "misplaced stamp at {x}, {y}"
            );
            ink += 1;
        }
        assert!(ink > 200, "no visible stamp ink: {ink} pixels");
    }

    // Generate the encrypted samples with tests/print-fixtures.py, then set
    // PDF_EDITOR_PRINT_TEST_FIXTURES to that directory. No protected output is saved.
    #[test]
    #[ignore = "requires the synthetic PDF permission matrix"]
    fn protected_print_matrix() -> Result<()> {
        let root = std::path::PathBuf::from(
            std::env::var_os("PDF_EDITOR_PRINT_TEST_FIXTURES")
                .context("missing fixture directory")?,
        );
        let mut engine = Engine::default();
        let pixels = |engine: &mut Engine, page: usize| -> Result<Vec<u8>> {
            Ok(engine
                .apply(
                    json!({"op":"printRaster","page":page,"edge":600,"color":true}),
                    vec![],
                )?
                .1)
        };
        let note = json!({"op":"printNote","lines":[{"page":1,"visible":true,"text":"印刷用　見本","bbox":[50,200,280,235],"color":[190,0,0]}]});
        let text = json!({"op":"overlay","lines":[{"page":1,"visible":true,"text":"印刷用の変更","bbox":[50,280,290,311]}]});
        let rotate = json!({"op":"pages","action":"rotate","pages":[1],"angle":90});
        for (file, flags) in [
            ("blocked", 0),
            ("print", 4),
            ("copy", 20),
            ("note", 36),
            ("pages", 1028),
            ("content", 12),
            ("all", 3132),
        ] {
            eprintln!("Testing {file}");
            let path = root.join(format!("{file}.pdf"));
            let bytes = std::fs::read(&path)?;
            let (info, _) = engine.apply(json!({"op":"load"}), bytes.clone())?;
            assert_eq!(info["protected"], true);
            assert_eq!(info["printOnly"], flags != 0);
            assert_eq!(info["rights"], json!(Rights::from_user(6, flags)));
            assert_eq!(info["extract"], flags & 16 != 0);
            assert_eq!(info["dirty"], false);
            assert_eq!(info["temporary"], false);
            for op in [
                "save",
                "saved",
                "compress",
                "export",
                "imageCopy",
                "areaCopy",
                "figureBoxes",
                "objectBoxes",
            ] {
                assert!(
                    engine.apply(json!({"op":op}), vec![]).is_err(),
                    "{file}: {op}"
                );
            }
            assert!(
                engine
                    .apply(json!({"op":"pages","action":"extract","pages":[1]}), vec![])
                    .is_err()
            );
            assert_eq!(
                engine.apply(json!({"op":"content"}), vec![]).is_ok(),
                flags & 16 != 0
            );
            assert_eq!(
                engine.apply(json!({"op":"editBounds"}), vec![]).is_ok(),
                flags & 8 != 0
            );
            assert_eq!(
                engine.apply(json!({"op":"imageBoxes"}), vec![]).is_ok(),
                flags & 8 != 0
            );
            for (bit, cmd) in [(8, &text), (32, &note), (1024, &rotate)] {
                if flags & bit == 0 {
                    assert!(engine.apply(cmd.clone(), vec![]).is_err(), "{file}: {cmd}");
                }
            }
            if flags == 0 {
                assert!(pixels(&mut engine, 1).is_err());
                continue;
            }
            let original = pixels(&mut engine, 1)?;
            assert_eq!(original.len(), 420 * 600 * 4);
            let (r, _) = engine.apply(json!({"op":"printRaster","page":1,"edge":4200}), vec![])?;
            assert_eq!(r["h"], if flags & 2048 == 0 { 1754 } else { 3508 });
            if flags & 32 != 0 {
                let (meta, _) = engine.apply(note.clone(), vec![])?;
                assert_eq!(meta["temporary"], true);
                assert_eq!(meta["dirty"], false);
                let shown = pixels(&mut engine, 1)?;
                check_stamp(&original, &shown, 420);
                engine.apply(json!({"op":"undo"}), vec![])?;
                assert!(pixels(&mut engine, 1)? == original);
                engine.apply(json!({"op":"redo"}), vec![])?;
                assert!(pixels(&mut engine, 1)? == shown);
                if flags & 16 != 0 {
                    let (source, _) = engine.apply(json!({"op":"content"}), vec![])?;
                    assert!(source["text"].as_str().unwrap().contains("ORIGINAL"));
                    assert!(!source["text"].as_str().unwrap().contains("印刷用"));
                }
            }
            if flags & 8 != 0 {
                let (bounds, _) = engine.apply(json!({"op":"editBounds"}), vec![])?;
                assert!(!bounds["objects"].as_array().unwrap().is_empty());
                assert!(!bounds.to_string().contains("ORIGINAL"));
                let before = pixels(&mut engine, 1)?;
                engine.apply(text.clone(), vec![])?;
                let after = pixels(&mut engine, 1)?;
                assert!(after != before);
                let mut replace = text.clone();
                replace["lines"][0]["replace"] = bounds["objects"][0]["id"].clone();
                engine.apply(replace, vec![])?;
                assert!(pixels(&mut engine, 1)? != after);
                let (images, _) = engine.apply(json!({"op":"imageBoxes"}), vec![])?;
                let id = images[0]["id"].as_i64().context("missing image")?;
                let before = pixels(&mut engine, 1)?;
                engine.apply(
                    json!({"op":"image","action":"move","page":1,"id":id,"bbox":[200,400,300,460]}),
                    vec![],
                )?;
                let moved = pixels(&mut engine, 1)?;
                assert!(moved != before);
                assert!(engine.apply(json!({"op":"image","action":"replace","page":1,"id":id,"bbox":[30,30,130,90]}),vec![1,2,3]).is_err());
                assert!(pixels(&mut engine, 1)? == moved);
                engine.apply(
                    json!({"op":"image","action":"delete","page":1,"id":id,"bbox":[0,0,0,0]}),
                    vec![],
                )?;
                assert!(pixels(&mut engine, 1)? != moved);
                engine.apply(
                    json!({"op":"image","action":"add","page":1,"bbox":[200,400,300,460]}),
                    std::fs::read(root.join("image.png"))?,
                )?;
                assert!(pixels(&mut engine, 1)? != before);
            }
            if flags & 1024 != 0 {
                let (meta, _) = engine.apply(rotate.clone(), vec![])?;
                assert_eq!(meta["sizes"][0]["w"], info["sizes"][0]["h"]);
                let page = pixels(&mut engine, 1)?;
                engine.apply(
                    json!({"op":"pages","action":"move","pages":[1],"at":3}),
                    vec![],
                )?;
                assert!(page == pixels(&mut engine, 3)?);
                for (action, count) in [
                    ("delete", 2),
                    ("blank", 3),
                    ("insert", 6),
                    ("appendImage", 7),
                ] {
                    let input = match action {
                        "insert" => std::fs::read(root.join("plain.pdf"))?,
                        "appendImage" => std::fs::read(root.join("image.png"))?,
                        _ => vec![],
                    };
                    let (meta, _) = engine.apply(
                        json!({"op":"pages","action":action,"pages":[1],"at":1}),
                        input,
                    )?;
                    assert_eq!(meta["sizes"].as_array().unwrap().len(), count);
                }
                assert!(
                    engine
                        .apply(
                            json!({"op":"pages","action":"insert","pages":[1],"at":1}),
                            bytes.clone()
                        )
                        .is_err()
                );
            }
            for op in ["save", "saved", "compress", "export"] {
                assert!(engine.apply(json!({"op":op}), vec![]).is_err());
            }
            let (meta, _) = engine.apply(json!({"op":"discardPrint"}), vec![])?;
            for key in [
                "rights",
                "sizes",
                "protected",
                "printOnly",
                "temporary",
                "dirty",
                "undo",
                "redo",
            ] {
                assert_eq!(meta[key], info[key]);
            }
            assert!(pixels(&mut engine, 1)? == original);
            assert!(engine.apply(json!({"op":"redo"}), vec![]).is_err());
            if file == "all" {
                for angle in [90, 180, 270] {
                    let mut turn = rotate.clone();
                    turn["angle"] = json!(angle);
                    engine.apply(turn, vec![])?;
                    let before = pixels(&mut engine, 1)?;
                    engine.apply(note.clone(), vec![])?;
                    check_stamp(
                        &before,
                        &pixels(&mut engine, 1)?,
                        if angle == 180 { 420 } else { 600 },
                    );
                    let (meta, _) = engine.apply(json!({"op":"discardPrint"}), vec![])?;
                    assert_eq!(meta["sizes"], info["sizes"]);
                }
            }
            if flags & 32 != 0 {
                engine.apply(note.clone(), vec![])?;
            }
            engine.apply(json!({"op":"close"}), vec![])?;
            assert!(pixels(&mut engine, 1).is_err());
            assert!(std::fs::read(path)? == bytes);
        }
        Ok(())
    }

    #[test]
    fn permissions_are_independent_and_require_print() {
        assert_eq!(Rights::from_user(6, !4), Rights::default());
        assert_eq!(Rights::from_user(6, 4 | 16 | 256 | 2048), Rights::default());
        assert_eq!(
            Rights::from_user(6, 4 | 32),
            Rights {
                annotate: true,
                ..Rights::default()
            }
        );
        assert_eq!(
            Rights::from_user(6, 4 | 8),
            Rights {
                content: true,
                ..Rights::default()
            }
        );
        assert_eq!(
            Rights::from_user(6, 4 | 1024),
            Rights {
                assemble: true,
                ..Rights::default()
            }
        );
        assert!(!Rights::from_user(2, 4 | 1024).assemble);
        assert!(Rights::from_user(2, 4 | 8).assemble);
        assert_eq!(Rights::from_user(7, u32::MAX), Rights::default());
    }

    #[test]
    fn print_changes_cannot_export_or_modify_permissions() {
        let all = Rights::from_user(6, 0xffff_fffc);
        for op in [
            "save", "export", "compress", "textFile", "ocrPrime", "copy", "saved",
        ] {
            assert!(!all.permits(op, &Value::Null));
        }
        for action in ["extract", "crop", "split", "other"] {
            assert!(!all.permits("pages", &Value::from(action)));
        }
        assert!(!Rights::from_user(6, 4 | 32).permits("overlay", &Value::Null));
        for property in [
            serde_json::json!({"replace":1}),
            serde_json::json!({"cover":true}),
            serde_json::json!({"visible":false}),
        ] {
            let mut row =
                serde_json::json!({"page":1,"visible":true,"text":"OK","bbox":[10,10,50,20]});
            row.as_object_mut()
                .unwrap()
                .extend(property.as_object().unwrap().clone());
            assert!(
                Change::parse(&serde_json::json!({"op":"printNote","lines":[row]}), vec![])
                    .is_err()
            );
        }
    }
}
