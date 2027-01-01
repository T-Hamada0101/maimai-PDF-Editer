use crate::sandbox::Worker;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::path::Path;

pub fn print_test() -> bool {
    matches!(
        std::env::var("PDF_EDITOR_TEST_CASE").as_deref(),
        Ok("print-only" | "print-dialog")
    )
}

// Test builds only. Exercise the same worker as the editor without touching
// either the clipboard or the original PDF.
pub fn layout(args: &[String]) -> Result<()> {
    ensure!(
        args.len() == 6,
        "--check-layout <pdf> <folder> <pages> <dpi> <format>"
    );
    let folder = Path::new(&args[2]);
    let pages = args[3]
        .split(',')
        .map(str::parse::<usize>)
        .collect::<Result<Vec<_>, _>>()?;
    let dpi = args[4].parse::<u32>()?;
    let (fmt, layout, filename) = match args[5].as_str() {
        "html" => ("html", "preserve", "layout.html"),
        "pptx" => ("pptx", "preserve", "layout.pptx"),
        "faithful" => ("pptx", "faithful", "faithful.pptx"),
        _ => anyhow::bail!("Unexpected format"),
    };
    let mut worker = Worker::new()?;
    let bytes = std::fs::read(&args[1])?;
    let (meta, _) = worker.request(json!({"op":"load"}), &bytes)?;
    let start = std::time::Instant::now();
    let (info, data) = worker.request(
        json!({"op":"export","pages":pages,"dpi":dpi,"layout":layout,"format":fmt}),
        &[],
    )?;
    println!(
        "{info} {} bytes in {} ms",
        data.len(),
        start.elapsed().as_millis()
    );
    std::fs::write(folder.join(filename), data)?;
    for n in pages {
        let s = &meta["sizes"][n - 1];
        let edge = (s["w"].as_f64().unwrap().max(s["h"].as_f64().unwrap()) * f64::from(dpi) / 25.4)
            .round() as u32;
        let (_, original) = worker.request(json!({"op":"render","page":n,"edge":edge}), &[])?;
        std::fs::write(folder.join(format!("original-{n}.png")), original)?;
    }
    Ok(())
}

pub fn artwork(args: &[String]) -> Result<()> {
    ensure!(
        args.len() == 3 || (args.len() == 4 && args[2] != "all"),
        "--check-artwork <pdf> <page|all> [first.png]"
    );
    let mut w = Worker::new()?;
    let (meta, _) = w.request(json!({"op":"load"}), &std::fs::read(&args[1])?)?;
    let pages = meta["sizes"].as_array().unwrap().len();
    let range = if args[2] == "all" {
        1..=pages
    } else {
        let number = args[2].parse::<usize>()?;
        ensure!((1..=pages).contains(&number));
        number..=number
    };
    for page in range {
        let start = std::time::Instant::now();
        let (mut data, _) = w.request(json!({"op":"figureBoxes","page":page}), &[])?;
        data["ms"] = json!(start.elapsed().as_millis());
        data["page"] = json!(page);
        let (objects, _) = w.request(json!({"op":"objectBoxes","page":page}), &[])?;
        let rows = objects.as_array().unwrap();
        let mut counts = std::collections::BTreeMap::new();
        for obj in rows {
            let kind = obj["kind"].as_str().unwrap();
            ensure!(matches!(
                kind,
                "path" | "image" | "form" | "shading" | "text"
            ));
            if !obj["visible"].is_null() {
                *counts.entry(kind).or_insert(0) += 1;
            }
        }
        data["objects"] = json!(rows.len());
        let (badge, _) = w.request(json!({"op":"objectBoxes","page":page,"detail":false}), &[])?;
        ensure!(
            badge == counts.values().sum::<usize>(),
            "wrong visible object count on page {page}"
        );
        data["visible"] = json!(counts);
        data["totalMs"] = json!(start.elapsed().as_millis());
        let [width, height] =
            ["w", "h"].map(|k| meta["sizes"][page - 1][k].as_f64().unwrap() * 72. / 25.4);
        for bb in data["boxes"].as_array().unwrap() {
            let [x, y, r, b]: [f64; 4] = serde_json::from_value(bb.clone())?;
            ensure!(
                x >= 0. && y >= 0. && x < r && y < b && r <= width + 0.01 && b <= height + 0.01,
                "invalid figure bounds {bb} on page {page}"
            );
        }
        if let Some(destination) = args.get(3) {
            let path = Path::new(destination);
            ensure!(
                path.extension().is_some_and(|x| x == "png") && !path.exists(),
                "choose a fresh PNG"
            );
            let query = json!({"op":"render","page":page});
            let (_, before) = w.request(query.clone(), &[])?;
            let (info, mut pixels) = w.request(
                json!({"op":"areaCopy","page":page,"bbox":data["boxes"][0]}),
                &[],
            )?;
            let (width, height) = (
                info["w"].as_u64().unwrap() as u32,
                info["h"].as_u64().unwrap() as u32,
            );
            ensure!(
                (1..=5200).contains(&width)
                    && (1..=5200).contains(&height)
                    && pixels.len() == (width * height * 4) as usize
            );
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
            image::save_buffer(path, &pixels, width, height, image::ColorType::Rgba8)?;
            ensure!(
                w.request(query, &[])?.1 == before,
                "area copy affected page"
            );
            data["copy"] = info;
        }
        println!("{data}");
    }
    Ok(())
}

// Test-only instrument. Check all pages in the isolated worker and exercise
// imageCopy without writing any pixels to disk or changing the clipboard.
pub fn image_boxes(args: &[String]) -> Result<()> {
    ensure!(args.len() == 3, "--check-images <pdf> <sample page>");
    let mut w = Worker::new()?;
    let sample: usize = args[2].parse()?;
    let (meta, _) = w.request(json!({"op":"load"}), &std::fs::read(&args[1])?)?;
    let pages = meta["sizes"].as_array().unwrap();
    ensure!((1..=pages.len()).contains(&sample));
    let render = json!({"op":"render","page":sample});
    let (_, before) = w.request(render.clone(), &[])?;
    for page in 1..=pages.len() {
        let q = json!({"op":"imageBoxes","page":page});
        let (data, _) = w.request(q.clone(), &[])?;
        let images = data.as_array().unwrap();
        let mut ids = std::collections::BTreeSet::new();
        let mut copies = vec![];
        for image in images {
            let id = image["id"].as_i64().unwrap();
            ensure!(ids.insert(id), "duplicate placement on page {page}");
            let bbox: [f32; 4] = serde_json::from_value(image["bbox"].clone())?;
            ensure!(bbox[0] < bbox[2] && bbox[1] < bbox[3]);
            let visible: Option<[f32; 4]> = serde_json::from_value(image["visible"].clone())?;
            if let Some([x, y, r, b]) = visible {
                ensure!(
                    x >= 0.
                        && y >= 0.
                        && r > x
                        && b > y
                        && x >= bbox[0]
                        && y >= bbox[1]
                        && r <= bbox[2]
                        && b <= bbox[3]
                );
            }
            if page != sample {
                continue;
            }
            let reply = w.request(json!({"op":"imageCopy","page":page,"objectId":id}), &[]);
            if visible.is_none() {
                ensure!(reply.is_err(), "hidden placement was copied");
                continue;
            }
            let (info, pixels) = reply?;
            let size = info["w"].as_u64().unwrap() * info["h"].as_u64().unwrap();
            ensure!(size > 0 && pixels.len() as u64 == size * 4);
            let ink = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[..3].iter().any(|&v| v < 240))
                .count();
            copies.push(json!({"id":id,"size":info,"ink":ink}));
        }
        if page == sample {
            ensure!(w.request(q, &[])?.0 == data, "image IDs changed after copy");
            ensure!(
                w.request(render.clone(), &[])?.1 == before,
                "copy affected page"
            );
        }
        println!("{}", json!({"page":page,"images":images,"copies":copies}));
    }
    Ok(())
}

// Only timings, capacities and counts are reported. No recognized text,
// image, PDF export or model asset is written by this check.
pub fn cache(args: &[String]) -> Result<()> {
    use sha2::{Digest, Sha256};
    use std::time::{Duration, Instant};
    ensure!(args.len() == 4, "--check-cache <pdf> <model> <count|all>");
    let mut worker = Worker::new()?;
    let source = std::fs::read(&args[1])?;
    let (doc, _) = worker.request(json!({"op":"load"}), &source)?;
    let total = doc["sizes"].as_array().unwrap().len();
    let count = if args[3] == "all" {
        total
    } else {
        args[3].parse()?
    };
    ensure!((1..=total).contains(&count));
    let model = &args[2];
    let status = json!({"op":"ocrStatus","model":model});
    let start = Instant::now();
    let mut bytes = 0;
    let mut sum = 0;
    let mut empty = 0;
    let mut reuse = 0.;
    // Compare builds without writing any recognized text or coordinates.
    let mut fingerprint = Sha256::new();
    ensure!(worker.request(status.clone(), &[])?.0["pages"] == json!([]));
    for page in 1..=count {
        let before = Instant::now();
        let mut prime = json!({"op":"ocrPrime","model":model,"page":page,"last":page==count});
        let mut info = worker.request(prime.clone(), &[])?.0;
        let launched = before.elapsed().as_secs_f64() * 1000.;
        if page == 1 && info["status"] == "pending" {
            let t = Instant::now();
            let (_, image) =
                worker.request(json!({"op":"render","page":total.min(2),"edge":960}), &[])?;
            ensure!(image.starts_with(b"\x89PNG"));
            println!(
                "render_ms {:.2} while OCR active",
                t.elapsed().as_secs_f64() * 1000.
            );
        }
        prime["poll"] = json!(true);
        while info["status"] == "pending" {
            ensure!(before.elapsed().as_secs() < 300, "OCR timeout");
            std::thread::sleep(Duration::from_millis(50));
            info = worker.request(prime.clone(), &[])?.0;
        }
        ensure!(info["status"] == "ready", "cache failed on {page}: {info}");
        let now = info["bytes"].as_u64().unwrap();
        ensure!(now >= bytes);
        let t = Instant::now();
        let saved = worker
            .request(json!({"op":"ocr","page":page,"model":model}), &[])?
            .0;
        let ms = t.elapsed().as_secs_f64() * 1000.;
        reuse += ms;
        ensure!(saved["cached"] == true && saved["cacheBytes"] == now);
        let rows = saved["lines"].as_array().unwrap();
        fingerprint.update(serde_json::to_vec(&(&saved["angle"], rows))?);
        sum += rows.len();
        if rows.is_empty() {
            empty += 1;
        }
        println!(
            "page {page} launch_ms {launched:.2} elapsed_ms {:.2} hit_ms {ms:.2} rows {} added_bytes {} bytes {now}",
            before.elapsed().as_secs_f64() * 1000.,
            rows.len(),
            now - bytes
        );
        bytes = now;
    }
    ensure!(
        worker.request(status.clone(), &[])?.0["pages"]
            .as_array()
            .unwrap()
            .len()
            == count
    );
    let other = if model == "standard" {
        "mixed-v1"
    } else {
        "standard"
    };
    ensure!(
        worker
            .request(json!({"op":"ocrStatus","model":other}), &[])?
            .0["pages"]
            == json!([])
    );
    ensure!(
        worker
            .request(json!({"op":"ocrStatus","model":model,"orient":false}), &[])?
            .0["pages"]
            == json!([])
    );
    worker.request(json!({"op":"close"}), &[])?;
    worker.request(json!({"op":"load"}), &source)?;
    let fresh = worker.request(status, &[])?.0;
    ensure!(fresh["pages"] == json!([]) && fresh["bytes"] == 0);
    print!("result_sha256 ");
    for b in fingerprint.finalize() {
        print!("{b:02x}");
    }
    println!();
    println!(
        "PASS {model} pages {count} empty {empty} rows {sum} elapsed_s {:.2} average_hit_ms {:.2} bytes {bytes} reopen_bytes 0",
        start.elapsed().as_secs_f64(),
        reuse / count as f64
    );
    Ok(())
}

pub fn check(file: &str, folder: &Path) -> Result<()> {
    let mut w = Worker::new()?;
    let source = std::fs::read(file)?;
    let (meta, _) = w.request(json!({"op":"load"}), &source)?;
    println!(
        "isolated worker, pages {}",
        meta["sizes"].as_array().unwrap().len()
    );
    let (_, before) = w.request(json!({"op":"render","page":1}), &[])?;
    let (out, _) = w.request(json!({"op":"ocr","model":"mixed-v1","page":1}), &[])?;
    let lines = out["lines"].as_array().unwrap();
    ensure!(
        lines
            .iter()
            .any(|l| l["text"].as_str().unwrap().contains("取扱説明書")),
        "missing title"
    );
    println!("PASS isolated mixed-v1 {} lines", lines.len());
    ensure!(out["cached"] == false);
    let full = json!({"op":"ocr","model":"mixed-v1","page":1});
    let start = std::time::Instant::now();
    let hit = w.request(full.clone(), &[])?.0;
    let elapsed = start.elapsed().as_secs_f64() * 1000.;
    ensure!(hit["cached"] == true && hit["lines"] == out["lines"]);
    ensure!(
        hit["lines"][0]["words"][0]["quad"].is_array()
            && hit["lines"][0]["words"][0]["confidence"].is_number()
    );
    let title = lines
        .iter()
        .find(|r| r["text"].as_str().unwrap().contains("取扱説明書"))
        .unwrap();
    let region =
        json!({"op":"ocr","model":"mixed-v1","page":1,"review":true,"region":title["bbox"]});
    let find = json!({"op":"ocrFind","model":"mixed-v1","page":1,"term":"取扱説明書"});
    let matches = w.request(find.clone(), &[])?.0;
    ensure!(
        matches[0]["ocr"] == true && matches[0]["boxes"][0].is_array(),
        "OCR match before writing text"
    );
    let part = w.request(region.clone(), &[])?.0;
    ensure!(part["cached"] == true && part["lines"].as_array().unwrap().len() < lines.len());
    ensure!(
        part["lines"].as_array().unwrap().iter().any(|l| l["text"]
            .as_str()
            .unwrap()
            .contains("取扱説明書")
            && l["existing"] == false)
    );
    println!(
        "PASS mixed-v1 OCR {:.2} ms, memory reuse {:.2} ms, same words, coordinates, confidence, region",
        out["ms"].as_f64().unwrap(),
        elapsed
    );
    let standard =
        json!({"op":"ocr","page":1,"model":"standard","review":true,"region":title["bbox"]});
    let first = w.request(standard, &[])?.0;
    let rest = w
        .request(
            json!({"op":"ocr","page":1,"model":"standard","review":true}),
            &[],
        )?
        .0;
    ensure!(
        first["cached"] == false
            && rest["cached"] == true
            && first["lines"].as_array().unwrap().len() < rest["lines"].as_array().unwrap().len(),
        "model keys or region-first lookup"
    );
    let manual = json!({"op":"ocr","model":"mixed-v1","page":1,"manual":0});
    ensure!(w.request(manual, &[])?.0["cached"] == false);
    ensure!(
        w.request(
            json!({"op":"ocr","model":"mixed-v1","page":1,"orient":false}),
            &[]
        )?
        .0["cached"]
            == true
    );
    ensure!(w.request(full.clone(), &[])?.0["cached"] == true);
    println!("PASS model separation, region first, fixed orientation and return to auto");
    let rows = lines
        .iter()
        .map(|r| json!({"page":1,"text":r["text"],"bbox":r["bbox"],"angle":r["angle"]}))
        .collect::<Vec<Value>>();
    let (next, _) = w.request(json!({"op":"overlay","lines":rows}), &[])?;
    ensure!(
        next["undo"] == true && next["dirty"] == true,
        "record edits"
    );
    let (_, pdf) = w.request(json!({"op":"save"}), &[])?;
    std::fs::create_dir_all(folder)?;
    std::fs::write(folder.join("searchable.pdf"), pdf)?;
    let (content, _) = w.request(json!({"op":"content","page":1}), &[])?;
    let (_, after) = w.request(json!({"op":"render","page":1}), &[])?;
    let text = content["text"].as_str().unwrap();
    println!(
        "{} chars read back, preview identical = {}",
        text.chars().count(),
        before == after
    );
    ensure!(text.contains("取扱説明書"), "no searchable Japanese title");
    ensure!(before == after, "appearance changed");
    ensure!(
        w.request(find.clone(), &[])?.0 == Value::Null,
        "stale OCR text after edit"
    );
    let probe = json!({"op":"ocrPrime","model":"mixed-v1","page":1});
    ensure!(
        w.request(probe, &[])?.0["status"] == "ready",
        "unchanged pixels not reused"
    );
    ensure!(
        w.request(find.clone(), &[])?.0 == json!([]),
        "OCR duplicated the searchable title"
    );
    let part = w.request(region, &[])?.0;
    ensure!(
        part["cached"] == true && part["lines"][0]["existing"] == true,
        "transparent layer should refresh coverage and reuse recognition"
    );
    let (meta, _) = w.request(json!({"op":"undo"}), &[])?;
    ensure!(w.request(find, &[])?.0 == matches, "search after undo");
    ensure!(w.request(full.clone(), &[])?.0["cached"] == true);
    ensure!(meta["dirty"] == false && meta["redo"] == true, "undo");
    let (_, original) = w.request(json!({"op":"save"}), &[])?;
    ensure!(source == original, "undo did not restore original bytes");
    w.request(json!({"op":"redo"}), &[])?;
    ensure!(std::fs::read(file)? == source, "source changed");
    println!("PASS transparency, search, undo/redo, unchanged source");
    exercise(&mut w, &source, folder)?;
    w.request(json!({"op":"load"}), &source)?;
    ensure!(w.request(full.clone(), &[])?.0["cached"] == false);
    ensure!(w.request(json!({"op":"load"}), b"invalid PDF").is_err());
    ensure!(w.request(full.clone(), &[])?.0["cached"] == true);
    page_op(&mut w, "move", json!({"pages":[1],"at":2}), &[])?;
    let moved = w
        .request(json!({"op":"ocr","page":2,"model":"mixed-v1"}), &[])?
        .0;
    ensure!(moved["cached"] == true && moved["page"] == 2 && moved["lines"] == out["lines"]);
    w.request(json!({"op":"undo"}), &[])?;
    w.request(json!({"op":"overlay","lines":[{"page":1,"text":"VISIBLE","bbox":[16,16,150,40],"visible":true}]}), &[])?;
    ensure!(w.request(full.clone(), &[])?.0["cached"] == false);
    w.request(json!({"op":"undo"}), &[])?;
    ensure!(w.request(full.clone(), &[])?.0["cached"] == true);
    w.request(json!({"op":"close"}), &[])?;
    ensure!(w.request(full.clone(), &[]).is_err());
    w.request(json!({"op":"load"}), &source)?;
    ensure!(w.request(full, &[])?.0["cached"] == false);
    check_saved_layer(&mut w, &source)?;
    println!(
        "PASS OCR reuse on page move and undo, invalidation on visible edit, reload and close"
    );
    ensure!(std::fs::read(file)? == source, "source changed at end");
    Ok(())
}

fn saved(w: &mut Worker, folder: &Path, name: &str) -> Result<Vec<u8>> {
    let (_, pdf) = w.request(json!({"op":"save"}), &[])?;
    ensure!(pdf.starts_with(b"%PDF-"));
    std::fs::write(folder.join(name), &pdf)?;
    Ok(pdf)
}
fn check_saved_layer(w: &mut Worker, source: &[u8]) -> Result<()> {
    // Reuse the existing first-page mixed-v1 recognition. Cancelling after
    // PDF generation must preserve both the original bytes and the history.
    let one = json!({"page":1,"model":"mixed-v1","orient":true});
    let plan = json!({"op":"ocrPlan","ticket":60,"drafts":[one]});
    let save = json!({"op":"save","ocrTicket":60});
    let summary = w.request(plan.clone(), &[])?.0;
    ensure!(
        summary["pages"] == 1
            && summary["complete"] == 1
            && summary["lines"].as_u64().unwrap() > 20
    );
    let mut omitted = plan.clone();
    omitted["drafts"][0]["edits"] = json!({"0":{"text":""}});
    let reviewed = w.request(omitted.clone(), &[])?.0;
    ensure!(
        reviewed["complete"] == 1 && reviewed["lines"].as_u64().unwrap() + 1 == summary["lines"]
    );
    let first = w
        .request(
            json!({"op":"ocr","page":1,"model":"mixed-v1","review":true}),
            &[],
        )?
        .0;
    omitted["drafts"][0]["region"] = first["lines"][0]["bbox"].clone();
    let partial = w.request(omitted, &[])?.0;
    ensure!(
        partial["complete"] == 0
            && partial["lines"].as_u64().unwrap() < summary["lines"].as_u64().unwrap()
    );
    w.request(plan.clone(), &[])?;
    w.request(save.clone(), &[])?;
    w.request(json!({"op":"cancelOcrSave","ticket":60}), &[])?;
    ensure!(w.request(save.clone(), &[]).is_err());
    ensure!(w.request(json!({"op":"save"}), &[])?.1 == source);
    w.request(plan.clone(), &[])?;
    let saved = w.request(save, &[])?.1;
    let meta = w.request(json!({"op":"saved","ocrTicket":60}), &[])?.0;
    ensure!(meta["dirty"] == false && meta["undo"] == true && meta["ocrSaved"] == json!([1]));
    ensure!(w.request(json!({"op":"undo"}), &[])?.0["ocrSaved"] == json!([]));
    ensure!(w.request(json!({"op":"redo"}), &[])?.0["ocrSaved"] == json!([1]));
    let reopened = w.request(json!({"op":"load"}), &saved)?.0;
    ensure!(reopened["ocrSaved"] == json!([1]));
    ensure!(w.request(json!({"op":"ocrPrime","page":1}), &[])?.0["status"] == "saved");
    ensure!(w.request(json!({"op":"ocrStatus"}), &[])?.0["bytes"] == 0);
    ensure!(w.request(plan.clone(), &[]).is_err(), "no OCR at save time");
    let read = json!({"op":"ocr","page":1,"model":"mixed-v1","review":true});
    let reviewed = w.request(read, &[])?.0;
    ensure!(
        reviewed["cached"] == false
            && reviewed["lines"]
                .as_array()
                .unwrap()
                .iter()
                .all(|l| l["existing"] == true)
    );
    ensure!(w.request(plan, &[])?.0["lines"] == 0);
    let meta = page_op(w, "move", json!({"pages":[1],"at":3}), &[])?;
    ensure!(meta["ocrSaved"] == json!([3]));
    let extracted = w
        .request(json!({"op":"pages","action":"extract","pages":[2,3]}), &[])?
        .1;
    let meta = page_op(w, "insert", json!({"pages":[1],"at":1}), &extracted)?;
    ensure!(meta["ocrSaved"] == json!([3, 5]));
    let moved = w.request(json!({"op":"save"}), &[])?.1;
    ensure!(w.request(json!({"op":"load"}), &moved)?.0["ocrSaved"] == json!([3, 5]));
    for page in [3, 5] {
        let text = w
            .request(json!({"op":"content","page":page,"detail":false}), &[])?
            .0;
        ensure!(text["text"].as_str().unwrap().contains("取扱説明書"));
    }
    let png = w
        .request(json!({"op":"render","page":1,"edge":128}), &[])?
        .1;
    let meta = w
        .request(
            json!({"op":"image","action":"add","page":3,"bbox":[10,10,30,42]}),
            &png,
        )?
        .0;
    ensure!(meta["ocrSaved"] == json!([5]));
    let meta = page_op(w, "delete", json!({"pages":[1]}), &[])?;
    ensure!(meta["ocrSaved"] == json!([4]));
    let meta = page_op(w, "split", json!({"pages":[4],"vertical":true}), &[])?;
    ensure!(meta["ocrSaved"] == json!([]));
    // A revision change can end the old UI poll before a page finishes.
    // Recover it via status alone and make sure it is still eligible to save.
    w.request(json!({"op":"load"}), source)?;
    ensure!(w.request(json!({"op":"ocrPrime","page":1}), &[])?.0["status"] == "pending");
    page_op(w, "move", json!({"pages":[1],"at":2}), &[])?;
    let start = std::time::Instant::now();
    loop {
        let info = w.request(json!({"op":"ocrStatus"}), &[])?.0;
        if info["pending"].is_null() {
            ensure!(info["automatic"] == json!([2]) && info["pages"] == json!([2]));
            break;
        }
        ensure!(info["pending"] == 2 && start.elapsed().as_secs() < 30);
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    println!(
        "PASS OCR save transaction, omissions, skip, duplicate suppression, move, extract, insert, image edit, delete, split, pending OCR"
    );
    Ok(())
}

fn page_op(w: &mut Worker, action: &str, mut body: Value, blob: &[u8]) -> Result<Value> {
    body["op"] = json!("pages");
    body["action"] = json!(action);
    Ok(w.request(body, blob)?.0)
}
fn content(w: &mut Worker, n: usize) -> Result<Value> {
    Ok(w.request(json!({"op":"content","page":n}), &[])?.0)
}
fn examples(w: &mut Worker, folder: &Path) -> Result<()> {
    let cover = w.request(json!({"op":"figureBoxes","page":1}), &[])?.0;
    ensure!(
        cover["boxes"]
            .as_array()
            .is_some_and(|boxes| boxes.len() == 8),
        "cover artwork {cover}"
    );
    for fmt in ["txt", "docx", "xlsx", "pptx", "html", "md", "png", "jpg"] {
        let (_, bytes) = w.request(
            json!({"op":"export","format":fmt,"pages":[1],"dpi":96}),
            &[],
        )?;
        std::fs::write(folder.join(format!("export.{fmt}")), bytes)?;
    }
    let (_, bytes) = w.request(
        json!({"op":"export","format":"png","pages":[1,2],"dpi":96}),
        &[],
    )?;
    std::fs::write(folder.join("export.zip"), bytes)?;
    println!("PASS export requests for searchable text, DOCX, XLSX, PPTX, HTML, MD, PNG, JPG, ZIP");
    let (_, text) = w.request(
        json!({"op":"export","format":"txt","pages":[1],"recognized":{"1":"画像内の追加対象"}}),
        &[],
    )?;
    let combined = String::from_utf8(text)?;
    ensure!(combined.contains("取扱説明書") && combined.matches("画像内の追加対象").count() == 1);
    ensure!(
        !content(w, 1)?["text"]
            .as_str()
            .unwrap()
            .contains("画像内の追加対象")
    );
    println!("PASS native and additional image text exported without changing PDF");
    let (report, files) = w.request(
        json!({"op":"export","format":"md","images":"figures","pages":[4],"dpi":150}),
        &[],
    )?;
    ensure!(
        report["images"] == 7,
        "expected seven distinct line drawings"
    );
    std::fs::write(folder.join("line-art.zip"), files)?;
    println!("PASS BAL vector artwork, {} regions", report["images"]);
    Ok(())
}

fn picture_examples(w: &mut Worker, folder: &Path) -> Result<()> {
    for mode in ["figures", "pages"] {
        let pages = if mode == "figures" {
            vec![1]
        } else {
            vec![1, 2]
        };
        for fmt in ["docx", "xlsx", "html", "txt", "md"] {
            let (report, bytes) = w.request(
                json!({"op":"export","format":fmt,"pages":pages,"dpi":96,"images":mode}),
                &[],
            )?;
            ensure!(
                report["images"] == pages.len(),
                "picture count {fmt} {mode} {report}"
            );
            let suffix = if matches!(fmt, "md" | "txt") {
                ".zip"
            } else {
                ""
            };
            std::fs::write(folder.join(format!("{mode}.{fmt}{suffix}")), bytes)?;
        }
    }
    let (report, bytes) = w.request(
        json!({"op":"export","format":"md","images":"figures","pages":[1],"dpi":300}),
        &[],
    )?;
    ensure!(report["images"] == 1);
    std::fs::write(folder.join("figures-300.zip"), bytes)?;
    page_op(w, "rotate", json!({"pages":[1],"angle":90}), &[])?;
    let (report, bytes) = w.request(
        json!({"op":"export","format":"md","images":"figures","pages":[1],"dpi":96}),
        &[],
    )?;
    ensure!(report["images"] == 1);
    std::fs::write(folder.join("figures-rotated.zip"), bytes)?;
    w.request(json!({"op":"undo"}), &[])?;
    println!("PASS figure and full-page exports, 5 formats, 96 and 300 dpi, rotated figure");
    Ok(())
}

fn exercise(w: &mut Worker, source: &[u8], folder: &Path) -> Result<()> {
    examples(w, folder)?;
    let original = w.request(json!({"op":"load"}), source)?.0;
    let count = original["sizes"].as_array().unwrap().len();
    ensure!(count == 8, "expected BAL 8 pages");
    let rev = original["rev"].clone();
    // Invalid operations cannot damage or become a new revision of this document.
    for item in [
        json!({"op":"load"}),
        json!({"op":"pages","action":"delete","pages":[1,2,3,4,5,6,7,8]}),
        json!({"op":"pages","action":"move","pages":[1],"at":99}),
        json!({"op":"pages","action":"crop","pages":[1],"margins":[800,0,0,0]}),
        json!({"op":"pages","action":"split","pages":[1],"fraction":1.5}),
        json!({"op":"pages","action":"insert","pages":[1]}),
        json!({"op":"pages","action":"rotate","pages":[1,1],"angle":90}),
        json!({"op":"overlay","lines":[{"page":1,"bbox":[0,0,9000,9000],"text":"Bad"}]}),
        json!({"op":"image","action":"add","page":1,"bbox":[10,10,50,50]}),
        json!({"op":"render","page":30}),
        json!({"op":"ocr","model":"unknown"}),
        json!({"op":"ocr","review":true,"region":[20,20,10,10]}),
        json!({"op":"ocr","manual":91}),
        json!({"op":"ocrStatus","turns":{"1":12}}),
        json!({"op":"ocrPrime","page":0}),
        json!({"op":"ocrPrime","page":2,"manual":55}),
        json!({"op":"ocrFind","page":1,"term":"a".repeat(1025)}),
        json!({"op":"export","format":"txt","pages":[1],"images":"figures","omitFigures":{"1":[999]}}),
        json!({"op":"export","format":"pptx","pages":[1],"dpi":10}),
        json!({"op":"export","format":"html","pages":[1],"layout":"preserve","recognized":{"1":[{"text":"invalid","bbox":[10,5,7,15]}]}}),
        json!({"op":"export","format":"pptx","pages":[1],"layout":"faithful","images":"figures"}),
        json!({"op":"render","rev":0,"page":1}),
    ] {
        ensure!(
            w.request(item.clone(), b"bad input").is_err(),
            "expected rejection {item}"
        )
    }
    ensure!(w.request(json!({"op":"save","rev":rev}), &[])?.1 == source);
    println!("PASS 22 validation errors with original revision intact");

    let (info, _) = w.request(json!({"op":"angle","page":1}), &[])?;
    ensure!(info["angle"].is_u64());
    let rotated = page_op(w, "rotate", json!({"pages":[1],"angle":90}), &[])?;
    ensure!(rotated["sizes"][0]["w"].as_f64().unwrap() > 290.);
    let (ocr, _) = w.request(
        json!({"op":"ocr","page":1,"model":"standard","manual":270}),
        &[],
    )?;
    let row = ocr["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["text"].as_str().unwrap().contains("取扱説明書"))
        .ok_or_else(|| anyhow::anyhow!("rotated OCR title"))?;
    ensure!(row["angle"] == 90, "rotated title {}", row["angle"]);
    let mut line = row.clone();
    line["page"] = json!(1);
    w.request(
        json!({"op":"overlay","lines":[line],"turns":{"1":-90}}),
        &[],
    )?;
    ensure!(
        content(w, 1)?["text"]
            .as_str()
            .unwrap()
            .contains("取扱説明書")
    );
    saved(w, folder, "rotated-ocr.pdf")?;
    w.request(json!({"op":"undo"}), &[])?;
    w.request(json!({"op":"undo"}), &[])?;
    println!("PASS manual orientation, standard OCR, rotation and searchable output");

    let (_, pages) = w.request(json!({"op":"pages","action":"extract","pages":[2,5]}), &[])?;
    std::fs::write(folder.join("extracted.pdf"), &pages)?;
    ensure!(
        page_op(w, "insert", json!({"at":0,"pages":[1]}), &pages)?["sizes"]
            .as_array()
            .unwrap()
            .len()
            == 10
    );
    page_op(w, "delete", json!({"pages":[1,2]}), &[])?;
    page_op(w, "move", json!({"pages":[1,2],"at":7}), &[])?;
    saved(w, folder, "moved.pdf")?;
    page_op(w, "crop", json!({"pages":[1],"margins":[10,20,30,40]}), &[])?;
    saved(w, folder, "cropped.pdf")?;
    page_op(
        w,
        "split",
        json!({"pages":[1],"vertical":true,"reverse":true,"fraction":0.4}),
        &[],
    )?;
    saved(w, folder, "split.pdf")?;
    println!("PASS move, extract, insert, delete, crop and split operations");

    // Work on an inserted blank page so image coordinates and text can be checked
    // independently of the scan and of the PDF's existing graphics.
    w.request(json!({"op":"load"}), source)?;
    page_op(w, "blank", json!({"pages":[1],"at":0}), &[])?;
    let blank = json!({"op":"ocr","page":1});
    let empty = w.request(blank.clone(), &[])?.0;
    ensure!(empty["cached"] == false && empty["lines"].as_array().unwrap().is_empty());
    ensure!(
        w.request(blank, &[])?.0["cached"] == true,
        "blank page was recognized twice"
    );
    for (recognized, expected) in [
        (json!({"1":""}), "対象ページ"),
        (json!({}), "画像内の文字も OCR"),
    ] {
        let err = w
            .request(
                json!({"op":"export","format":"txt","pages":[1],"recognized":recognized}),
                &[],
            )
            .unwrap_err();
        ensure!(
            err.to_string().contains(expected),
            "blank TXT output: {err}"
        );
    }
    println!("PASS blank TXT guidance with and without OCR");
    let lines = json!([
        {"page":1,"text":"取扱説明書 改訂 0012","visible":true,"bbox":[50,60,310,81],"color":[210,19,18]},
        {"page":1,"text":"検索用の文字","bbox":[50,130,245,151]}
    ]);
    w.request(json!({"op":"overlay","lines":lines}), &[])?;
    saved(w, folder, "added.pdf")?;
    let data = content(w, 1)?;
    ensure!(data["text"].as_str().unwrap().contains("取扱説明書"));
    let row = data["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["hidden"] == false)
        .unwrap();
    w.request(
        json!({"op":"overlay","lines":[{
            "page":1,"text":"型番 0075","visible":true,"replace":row["id"],"bbox":[50,60,186,81]
        }]}),
        &[],
    )?;
    let data = content(w, 1)?;
    let text = data["text"].as_str().unwrap();
    saved(w, folder, "replaced.pdf")?;
    ensure!(
        text.contains("型番")
            && text.contains("0075")
            && text.contains("検索用の文字")
            && !text.contains("0012"),
        "replace: {text}"
    );
    let sample = image::RgbaImage::from_pixel(72, 48, image::Rgba([16, 124, 193, 255]));
    let mut png = std::io::Cursor::new(Vec::new());
    sample.write_to(&mut png, image::ImageFormat::Png)?;
    let image = png.into_inner();
    w.request(
        json!({"op":"image","action":"add","page":1,"bbox":[60,210,204,306]}),
        &image,
    )?;
    let images = json!({"op":"imageBoxes","page":1});
    let data = w.request(images.clone(), &[])?.0;
    ensure!(data.as_array().is_some_and(|v| v.len() == 1) && data[0]["grouped"] == false);
    let id = data[0]["id"].clone();
    let (info, copy) = w.request(json!({"op":"imageCopy","page":1,"objectId":id}), &[])?;
    ensure!(info["w"] == 72 && info["h"] == 48 && copy.len() == 72 * 48 * 4);
    ensure!(
        copy.as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[0] > 150 && p[2] < 40),
        "wrong image copy"
    );
    w.request(
        json!({"op":"image","action":"replace","page":1,"objectId":id,"bbox":[60,210,204,306]}),
        &image,
    )?;
    w.request(
        json!({"op":"image","action":"move","page":1,"objectId":id,"bbox":[100,300,244,396]}),
        &[],
    )?;
    saved(w, folder, "moved-image.pdf")?;
    picture_examples(w, folder)?;
    w.request(
        json!({"op":"image","action":"delete","page":1,"objectId":id,"bbox":[0,0,0,0]}),
        &[],
    )?;
    ensure!(w.request(images, &[])?.0 == json!([]));
    page_op(w, "appendImage", json!({"at":1,"pages":[1]}), &image)?;
    saved(w, folder, "image-page.pdf")?;
    let (report, _) = w.request(
        json!({"op":"export","format":"txt","pages":[1],"images":"figures"}),
        &[],
    )?;
    ensure!(report["images"] == 0 && report["noFigures"] == json!([1]));
    let (report, _) = w.request(
        json!({"op":"export","format":"txt","pages":[2],"images":"pages"}),
        &[],
    )?;
    ensure!(report["images"] == 1 && report["empty"] == json!([2]));
    let (saved, _) = w.request(json!({"op":"saved"}), &[])?;
    ensure!(saved["dirty"] == false && saved["undo"] == true);
    ensure!(w.request(json!({"op":"undo"}), &[])?.0["dirty"] == true);
    ensure!(w.request(json!({"op":"redo"}), &[])?.0["dirty"] == false);
    println!(
        "PASS text color, replacement, image add/copy/replace/move/delete, image page, saved state"
    );
    Ok(())
}
