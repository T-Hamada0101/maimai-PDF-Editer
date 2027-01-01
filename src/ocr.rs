//! OCR stays in process and reads only the assets pinned by build.rs.
use crate::pdf::{Document, Raster};
use anyhow::{Result, ensure};
use reader_ocr::{
    Affine, CancelToken, ImageRef, Ocr, OcrOptions, OcrRequest, OwnedImage,
    paddle::{Orientation, PaddleEngine},
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, rc::Rc, time::Instant};

#[path = "ocr_cache.rs"]
mod cache;
#[path = "ocr_preview.rs"]
mod preview;
#[path = "ocr_review.rs"]
mod review;
pub use review::Layer;

macro_rules! asset {
    ($path:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), $path))
    };
}
#[derive(Default, Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "kebab-case")]
pub enum Model {
    #[default]
    Standard,
    MixedV1,
}

impl Model {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "standard" => Ok(Self::Standard),
            "mixed-v1" => Ok(Self::MixedV1),
            _ => anyhow::bail!("認識モデルが不正です。"),
        }
    }
    fn load(self) -> Result<PaddleEngine> {
        let (weights, vocab): (&[u8], &[u8]) = match self {
            Self::Standard => (
                asset!("/standard/PP-OCRv6_small_rec/inference.onnx"),
                asset!("/standard/PP-OCRv6_small_rec/inference.yml"),
            ),
            Self::MixedV1 => (
                asset!("/mixed/inference.onnx"),
                asset!("/mixed/inference.yml"),
            ),
        };
        let orientation = Orientation::from_bytes(
            asset!("/standard/PP-LCNet_x1_0_doc_ori/inference.onnx").to_vec(),
        )?;
        let paddle = PaddleEngine::from_model_bytes(
            asset!("/standard/PP-OCRv6_small_det/inference.onnx").to_vec(),
            std::str::from_utf8(asset!("/standard/PP-OCRv6_small_det/inference.yml"))?,
            weights.to_vec(),
            std::str::from_utf8(vocab)?,
        )?
        .with_orientation(orientation);
        Ok(paddle)
    }
}

#[test]
fn embedded_dictionaries_only_contain_single_characters() {
    // The two pinned CTC dictionaries use plain or single-quoted YAML scalars.
    // Keep U+3000 and unescape apostrophes. Reject unknown syntax on updates.
    fn characters(bytes: &[u8]) -> Vec<char> {
        let text = std::str::from_utf8(bytes).unwrap();
        let mut lines = text.lines();
        lines.find(|l| l.trim() == "character_dict:").unwrap();
        lines
            .map(|line| {
                let item = line.strip_prefix("  - ").unwrap();
                let value = item
                    .strip_prefix('\'')
                    .and_then(|s| s.strip_suffix('\''))
                    .unwrap_or(item)
                    .replace("''", "'");
                assert_eq!(value.chars().count(), 1, "unexpected dictionary entry");
                value.chars().next().unwrap()
            })
            .collect()
    }
    let standard = characters(asset!("/standard/PP-OCRv6_small_rec/inference.yml"));
    let mixed = characters(asset!("/mixed/inference.yml"));
    assert_eq!((standard.len(), mixed.len()), (18_708, 6_813));
    let keep: std::collections::HashSet<_> = mixed.iter().copied().collect();
    assert_eq!(keep.len(), mixed.len());
    assert_eq!(
        standard
            .into_iter()
            .filter(|c| keep.contains(c))
            .collect::<Vec<_>>(),
        mixed
    );
}

#[test]
fn embedded_models_load_with_mixed_attribution() {
    let notice = include_str!("../assets/MIXED-NOTICE.txt").trim();
    let yaml = std::str::from_utf8(asset!("/mixed/inference.yml")).unwrap();
    assert!(yaml.starts_with(&format!("# {notice}\n")));
    for model in [Model::Standard, Model::MixedV1] {
        model.load().unwrap();
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Word {
    pub text: String,
    pub quad: [[f32; 2]; 4],
    pub confidence: f32,
}
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Line {
    pub text: String,
    pub bbox: [f32; 4],
    pub block: usize,
    pub confidence: f32,
    pub angle: i32,
    pub words: Vec<Word>,
}
#[derive(Serialize, Deserialize)]
pub struct PageResult {
    pub model: Model,
    pub width: f32,
    pub height: f32,
    pub engine: String,
    pub ms: f64,
    pub lines: Vec<Line>,
    pub angle: i32,
}

// One recognizer belongs to one open file. A revision/page shortcut avoids
// even rendering on repeat requests and known unchanged pages. After a visual
// edit we verify the pixels before reusing an earlier result.
// Nothing in this cache owns a bitmap, a PDF handle or a path.
type Fingerprint = [u8; 32];
#[derive(Clone, Copy, Hash, Eq, PartialEq)]
struct RecognitionKey {
    pixels: Fingerprint,
    model: Model,
    // None means automatic orientation. Fixed 0 is a separate setting.
    turn: Option<u32>,
}

#[derive(Default)]
pub struct Recognizer {
    inference: Inference,
    pending: Option<cache::Job>,
    view: Option<PaddleEngine>,
    stamps: HashMap<(usize, usize), Fingerprint>,
    // Only background search results are eligible for automatic embedding.
    // A range selection or an export also caches a full page, but does not
    // grant permission to save the rest of that page.
    automatic: HashMap<(usize, usize), u16>,
    results: HashMap<RecognitionKey, Rc<PageResult>>,
    result_bytes: usize,
    angles: HashMap<(usize, usize), u32>,
}

// Only the inference engine and an owned raster may leave the PDF thread.
#[derive(Default)]
struct Inference {
    loaded: Option<(Model, bool, Ocr)>,
}
fn r2(n: f32) -> f32 {
    (n * 100.).round() / 100.
}
fn bounding(words: &[Word]) -> [f32; 4] {
    let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for [x, y] in words.iter().flat_map(|w| w.quad) {
        bounds[0] = bounds[0].min(x);
        bounds[1] = bounds[1].min(y);
        bounds[2] = bounds[2].max(x);
        bounds[3] = bounds[3].max(y);
    }
    bounds
}

pub(crate) fn orientation(orient: bool, manual: Option<u64>) -> Result<Option<u32>> {
    let turn = manual.unwrap_or(0);
    ensure!(
        [0, 90, 180, 270].contains(&turn),
        "認識する向きが不正です。"
    );
    Ok((!orient || manual.is_some()).then_some(turn as u32))
}

fn page_image(doc: &Document, page: usize, [width, height]: [f32; 2]) -> Result<Raster> {
    let edge = (width.max(height) * (240. / 72.)).round() as u32;
    doc.raster(page, edge, true)
}

impl Recognizer {
    // Low-resolution preview needs orientation only, not detection or transcription.
    pub fn angle(&mut self, doc: &Document, page: usize, revision: usize) -> Result<u32> {
        if let Some(&angle) = self.angles.get(&(revision, page)) {
            return Ok(angle);
        }
        let mut bmp = doc.raster(page, 960, true)?;
        if bmp.width.min(bmp.height) < 64 {
            return Ok(0);
        }
        for px in bmp.pixels.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        let (w, h) = (bmp.width as u32, bmp.height as u32);
        let image = ImageRef::new(&bmp.pixels, w, h, w as usize * 4)?;
        if self.view.is_none() {
            self.view = Some(Model::Standard.load()?);
        }
        let (k, confidence) = self.view.as_ref().unwrap().page_rotation(image)?;
        let angle = if confidence > 0.6 { k * 90 } else { 0 };
        self.angles.insert((revision, page), angle);
        Ok(angle)
    }

    // Only a successfully opened page can be viewed. Keep its transient
    // transcription out of the regular OCR cache and out of the IPC response.
    pub fn screen_review(
        &mut self,
        doc: &Document,
        page: usize,
        model: Model,
        orient: bool,
        manual: Option<u64>,
        region: Option<[f32; 4]>,
    ) -> Result<serde_json::Value> {
        ensure!(doc.protected, "保護文書の画面確認専用です。");
        let start = Instant::now();
        let turn = orientation(orient, manual)?;
        let size = doc.points(page)?;
        let bmp = page_image(doc, page, size)?;
        self.inference
            .recognize_image(bmp, size, model, turn, start, None)?
            .screen_rows(region)
    }
}

impl Inference {
    fn recognize_image(
        &mut self,
        mut bmp: Raster,
        [width, height]: [f32; 2],
        model: Model,
        turn: Option<u32>,
        start: Instant,
        background: Option<&CancelToken>,
    ) -> Result<PageResult> {
        let automatic = turn.is_none();
        let turn = turn.unwrap_or_default();
        ensure!(
            !background.is_some_and(CancelToken::is_cancelled),
            "自動OCRを中断しました。"
        );
        for px in bmp.pixels.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        let (w, h) = (bmp.width as u32, bmp.height as u32);
        let original = OwnedImage::new(bmp.pixels, w, h)?;
        let image = if turn == 0 {
            original
        } else {
            let rotated = original.rotate(turn / 90);
            drop(original);
            rotated
        };
        let (sx, sy) = (width / w as f32, height / h as f32);
        let affine = match turn {
            90 => Affine::from([0., -sy, sx, 0., 0., height]),
            180 => Affine::from([-sx, 0., 0., -sy, width, height]),
            270 => Affine::from([0., sy, -sx, 0., width, 0.]),
            _ => Affine::image_to_page_top_left(w, h, width, height),
        };
        let request = OcrRequest::new(image.as_ref())
            .with_transform(affine)
            .with_options(OcrOptions {
                languages: vec!["ja".into()],
                engine: Some("paddle".into()),
                detect_orientation: automatic,
                ..Default::default()
            });
        let idle = background.is_some();
        if self.loaded.as_ref().map(|x| (x.0, x.1)) != Some((model, idle)) {
            self.loaded = None;
            let mut engine = model.load()?;
            if idle {
                let cpus = std::thread::available_parallelism().map_or(2, usize::from);
                engine.config.threads = Some((cpus / 2).clamp(1, 12));
            }
            self.loaded = Some((model, idle, Ocr::new().with_engine(engine)));
        }
        let engine = &self.loaded.as_ref().unwrap().2;
        let layer = if let Some(cancel) = background {
            ensure!(!cancel.is_cancelled(), "自動OCRを中断しました。");
            engine.recognize_cancellable(&request, cancel)?
        } else {
            engine.recognize(&request)?
        };
        drop(image);
        let mut votes = [0_usize; 4];
        let mut lines = Vec::new();
        for (block, b) in layer.blocks.into_iter().enumerate() {
            for l in b.lines {
                if l.words.is_empty() || l.text.trim().is_empty() {
                    continue;
                }
                let words: Vec<_> = l
                    .words
                    .into_iter()
                    .map(|w| Word {
                        text: w.text,
                        quad: w.quad.0.map(|p| [r2(p.x), r2(p.y)]),
                        confidence: (w.confidence * 1000.).round() / 1000.,
                    })
                    .collect();
                let angle =
                    (((l.quad.angle().to_degrees() / 90.).round() as i32).rem_euclid(4)) * 90;
                votes[(angle / 90) as usize] += l.text.chars().count();
                lines.push(Line {
                    text: l.text,
                    bbox: bounding(&words),
                    block,
                    angle,
                    confidence: l.confidence,
                    words,
                });
            }
        }
        let mut angle = 0;
        if let Some((k, v)) = votes.iter().enumerate().max_by_key(|t| t.1)
            && *v >= 4
            && *v * 2 > votes.iter().sum::<usize>()
        {
            angle = k as i32 * 90;
        }
        lines.shrink_to_fit();
        Ok(PageResult {
            model,
            width: r2(width),
            height: r2(height),
            engine: layer.engine,
            ms: start.elapsed().as_secs_f64() * 1000.,
            lines,
            angle,
        })
    }
}
