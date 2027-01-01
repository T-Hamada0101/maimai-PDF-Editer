use super::*;
use crate::{
    engine::Engine,
    pdf::{self, Element},
};

fn meta() -> Value {
    json!({"protected":false,"extract":true,"sizes":[{"w":210.,"h":297.},{"w":297.,"h":210.}]})
}

fn issue(
    engine: &mut Engine,
    info: &Value,
    tool: &str,
    args: Value,
    bytes: Vec<u8>,
) -> Result<(Value, Vec<u8>)> {
    let Command::Worker {
        op,
        mut body,
        input,
    } = prepare(tool, &args, info)?
    else {
        bail!("expected a worker command")
    };
    assert_eq!(input.is_some(), !bytes.is_empty());
    body["op"] = json!(op);
    body["rev"] = info["rev"].clone();
    engine.apply(body, bytes)
}

#[test]
fn page_edits_run_on_real_snapshots_and_preserve_origins() -> Result<()> {
    let mut engine = Engine::default();
    let (mut doc, _) = engine.apply(json!({"op":"load"}), pdf::test_pdf()?)?;
    for (args, origins) in [
        (
            json!({"action":"blank","pages":[1],"at":1}),
            json!([null, 1]),
        ),
        (json!({"action":"move","pages":[2],"at":1}), json!([2, 1])),
        (
            json!({"action":"rotate","pages":[1],"angle":90}),
            json!([null, 2]),
        ),
        (
            json!({"action":"split","pages":[1],"vertical":true,"reverse":true}),
            json!([null, null, 2]),
        ),
        (
            json!({"action":"crop","pages":[3],"margins":[5,4,3,2]}),
            json!([1, 2, null]),
        ),
        (json!({"action":"delete","pages":[2]}), json!([1, 3])),
        (
            json!({"action":"insert","pages":[1],"at":3,"path":"fixture.pdf"}),
            json!([1, 2, null]),
        ),
        (
            json!({"action":"number","pages":[1,3],"start":5}),
            json!([null, 2, null]),
        ),
    ] {
        let bytes = if args["action"] == "insert" {
            pdf::test_pdf()?
        } else {
            vec![]
        };
        (doc, _) = issue(&mut engine, &doc, "pdf_page_edit", args.clone(), bytes)?;
        assert_eq!(doc["ocrOrigins"], origins, "{args}");
    }
    let (page, _) = issue(
        &mut engine,
        &doc,
        "pdf_objects",
        json!({"page":3,"kind":"text"}),
        vec![],
    )?;
    assert_eq!(page["text"].as_str().unwrap().trim(), "6");
    Ok(())
}

#[test]
fn image_edit_and_copy_use_placement_ids_without_touching_clipboard() -> Result<()> {
    let mut engine = Engine::default();
    let (doc, _) = engine.apply(json!({"op":"load"}), pdf::test_pdf()?)?;
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, 2, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder
            .write_header()?
            .write_image_data(&[13, 140, 230, 255].repeat(4))?;
    }
    let (doc, _) = issue(
        &mut engine,
        &doc,
        "pdf_image_edit",
        json!({"action":"add","page":1,"path":"fixture.png","bbox":[100,100,130,130]}),
        png,
    )?;
    let (images, _) = issue(
        &mut engine,
        &doc,
        "pdf_objects",
        json!({"page":1,"kind":"images"}),
        vec![],
    )?;
    assert_eq!(images.as_array().unwrap().len(), 1);
    let id = &images[0]["id"];
    for args in [
        json!({"page":1,"object_id":id}),
        json!({"page":1,"bbox":[100,100,130,130]}),
    ] {
        let (info, pixels) = issue(&mut engine, &doc, "pdf_area_image", args, vec![])?;
        assert!(!pixels.is_empty());
        assert_eq!(
            pixels.len() as u64,
            4 * info["w"].as_u64().unwrap() * info["h"].as_u64().unwrap()
        );
    }
    let (doc, _) = issue(
        &mut engine,
        &doc,
        "pdf_image_edit",
        json!({"action":"move","page":1,"object_id":id,"bbox":[200,200,230,230]}),
        vec![],
    )?;
    let (images, _) = issue(
        &mut engine,
        &doc,
        "pdf_objects",
        json!({"page":1,"kind":"images"}),
        vec![],
    )?;
    assert!((images[0]["bbox"][0].as_f64().unwrap() - 200.).abs() < 0.05);
    let (doc, _) = issue(
        &mut engine,
        &doc,
        "pdf_image_edit",
        json!({"action":"delete","page":1,"object_id":images[0]["id"]}),
        vec![],
    )?;
    let (images, _) = issue(
        &mut engine,
        &doc,
        "pdf_objects",
        json!({"page":1,"kind":"images"}),
        vec![],
    )?;
    assert_eq!(images, json!([]));
    Ok(())
}

fn generated(tool: &str, args: Value) -> Result<(&'static str, Value, Option<String>)> {
    match prepare(tool, &args, &meta())? {
        Command::Worker { op, body, input } => Ok((op, body, input)),
        _ => bail!("expected a worker command"),
    }
}

#[test]
fn typed_tools_reject_protected_pages_unknown_inputs_and_raw_commands() {
    let defs = tools();
    assert_eq!(defs.len(), 7);
    for def in defs {
        let name = def["name"].as_str().unwrap();
        assert_eq!(def["inputSchema"]["additionalProperties"], false);
        assert!(def["annotations"]["readOnlyHint"].is_boolean());
        let mut protected = meta();
        protected["protected"] = json!(true);
        assert!(prepare(name, &json!({"page":1,"kind":"all"}), &protected).is_err());
    }
    let mut restricted = meta();
    restricted["extract"] = json!(false);
    assert!(prepare("pdf_search", &json!({"term":"x"}), &restricted).is_err());
    for (tool, args) in [
        ("pdf_search", json!({"term":"Ａ","pages":[2,2]})),
        ("pdf_search", json!({"term":"　 ","pages":[1]})),
        ("pdf_search", json!({"term":"x","limit":1001})),
        ("pdf_search", json!({"term":"x","limit":null})),
        ("pdf_text_replace_all", json!({"from":"","to":"x"})),
        ("pdf_text_replace_all", json!({"from":"x","to":"x"})),
        ("pdf_objects", json!({"page":3,"kind":"all"})),
        ("pdf_objects", json!({"page":1,"kind":"images","op":"save"})),
        (
            "pdf_area_image",
            json!({"page":1,"bbox":[1,1,2,2],"object_id":3}),
        ),
        ("pdf_area_image", json!({"page":1,"bbox":[-1,1,2,2]})),
        (
            "pdf_text_edit",
            json!({"page":1,"action":"delete","object_id":-1}),
        ),
        (
            "pdf_text_edit",
            json!({"page":1,"action":"replace","object_id":0,"text":" "}),
        ),
        (
            "pdf_text_edit",
            json!({"page":1,"action":"add","bbox":[1,2,40,12],"text":"x","hidden":true}),
        ),
        (
            "pdf_text_edit",
            json!({"page":1,"action":"move","object_id":0,"bbox":[1,1,2,2],"text":"oops"}),
        ),
        (
            "pdf_image_edit",
            json!({"action":"add","page":1,"path":"x","bbox":[1,1,600,610]}),
        ),
        (
            "pdf_image_edit",
            json!({"action":"delete","page":1,"object_id":0,"path":"x"}),
        ),
        ("pdf_page_edit", json!({"action":"delete","pages":[1,2]})),
        (
            "pdf_page_edit",
            json!({"action":"delete","pages":[1],"at":1}),
        ),
        ("pdf_page_edit", json!({"action":"move","pages":[1],"at":0})),
        ("pdf_page_edit", json!({"action":"blank","pages":[],"at":1})),
        (
            "pdf_page_edit",
            json!({"action":"split","pages":[2],"vertical":true,"fraction":0.96}),
        ),
        (
            "pdf_page_edit",
            json!({"action":"crop","pages":[1],"margins":[1,2,595,0]}),
        ),
        (
            "pdf_page_edit",
            json!({"action":"extract","pages":[1],"path":"x"}),
        ),
    ] {
        assert!(prepare(tool, &args, &meta()).is_err(), "{tool} {args}");
    }
}

#[test]
fn commands_preserve_page_order_and_isolate_inputs() -> Result<()> {
    let (op, body, path) = generated(
        "pdf_page_edit",
        json!({"action":"insert","pages":[1],"at":1,"path":"input.pdf"}),
    )?;
    assert_eq!(
        (op, body["at"].as_u64(), path.as_deref()),
        ("pages", Some(0), Some("input.pdf"))
    );
    assert!(body.get("path").is_none());
    let (_, body, _) = generated(
        "pdf_page_edit",
        json!({"action":"append_image","pages":[2],"at":3,"path":"x.png"}),
    )?;
    assert_eq!(body, json!({"action":"appendImage","pages":[2],"at":2}));
    let (_, body, _) = generated(
        "pdf_page_edit",
        json!({"action":"move","pages":[2,1],"at":1}),
    )?;
    assert_eq!(body, json!({"action":"move","pages":[2,1],"at":1}));
    let (op, body, _) = generated(
        "pdf_page_edit",
        json!({"action":"number","pages":[2,1],"start":8,"position":"top"}),
    )?;
    assert_eq!(op, "overlay");
    assert_eq!(body["lines"][0]["page"], 2);
    assert_eq!(body["lines"][0]["text"], "8");
    assert_eq!(body["lines"][1]["text"], "9");
    assert_eq!(body["lines"][1]["bbox"][1], 16.);
    let (op, body, path) = generated(
        "pdf_image_edit",
        json!({"action":"replace","page":2,"object_id":-3,"bbox":[1,2,3,4],"path":"x.jpg"}),
    )?;
    assert_eq!((op, path.as_deref()), ("image", Some("x.jpg")));
    assert_eq!(body["objectId"], -3);
    assert!(body.get("path").is_none());
    assert_eq!(
        generated("pdf_area_image", json!({"page":1,"object_id":-2}))?.0,
        "imageCopy"
    );
    assert_eq!(
        generated("pdf_area_image", json!({"page":1,"bbox":[1,2,3,4]}))?.0,
        "areaCopy"
    );
    for (kind, op) in [
        ("text", "content"),
        ("images", "imageBoxes"),
        ("figures", "figureBoxes"),
        ("all", "objectBoxes"),
    ] {
        assert_eq!(
            generated("pdf_objects", json!({"page":1,"kind":kind}))?.0,
            op
        );
    }
    assert!(
        matches!(prepare("pdf_text_replace_all",&json!({"from":"a","to":""}), &meta())?,
        Command::Replace { preview:true,pages,from,to } if pages == [1,2] && from == "a" && to.is_empty())
    );
    assert!(
        matches!(prepare("pdf_search",&json!({"term":"a","pages":[2]}),&meta())?,
        Command::Search { pages,include_ocr:true,limit:100,term } if pages == [2] && term == "a")
    );
    Ok(())
}

#[test]
fn search_preserves_webview_and_pdfium_offsets() {
    // Same cases as the navigation UI suite, plus ligatures, whitespace and caps.
    for (text, key, start, end) in [
        ("ＡＢ Ｃｶﾞ", "cガ", 3, 6),
        ("㍻ 𠮷田", "平成𠮷", 0, 4),
        ("です", "で", 0, 2),
        ("ㄱㅏkeyword", "key", 2, 5),
        ("가keyword", "key", 2, 5),
        ("각keyword", "key", 2, 5),
        ("ㄱㅏ", "가", 0, 2),
        ("𠮷ﬃabc", "fi", 2, 3),
        ("漢字\n A  B", "字a", 1, 5),
        ("𠮷田", "田", 2, 3),
        ("Ａ\u{feff}b", "ab", 0, 3),
    ] {
        let hits = search_hits(text, 2, key, 1000);
        assert_eq!(hits.len(), 1, "{text} / {key}");
        let hit = &hits[0];
        assert_eq!(hit["page"], 2);
        assert_eq!(hit["start"], start, "{text} / {key}");
        assert_eq!(hit["end"], end, "{text} / {key}");
    }
    assert!(search_hits("です", 1, "デ", 100).is_empty());
    assert!(search_hits("x", 1, " ", 100).is_empty());
    let hits = search_hits("Ａ   Ｂ AB", 1, "ab", 1);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["display"], "Ａ Ｂ AB");
    assert_eq!(hits[0]["markEnd"], 3);
    assert_eq!(search_hits("aaaa", 1, "aa", 100).len(), 2);
    assert_eq!(search_hits("ﬃ", 1, "f", 100).len(), 2);
}

#[test]
fn replacement_is_literal_per_object_and_bounded() -> Result<()> {
    let row = |id, text: &str, hidden| Element {
        id,
        text: text.into(),
        kind: "text",
        bbox: [0., 0., 10., 10.],
        hidden,
    };
    let rows = [
        row(4, "AbAbab", false),
        row(5, "Ab", true),
        row(6, "A", false),
        row(7, "b", false),
    ];
    let plan = replacement_plan(1, &rows, false, "Ab", "$1")?;
    assert_eq!(plan["count"], 3);
    assert_eq!(plan["lines"][0]["text"], "$1$1ab");
    assert_eq!(plan["lines"][1]["replace"], 5);
    assert_eq!(plan["lines"][1]["visible"], false);
    assert_eq!(replacement_plan(1, &rows, true, "Ab", "")?["count"], 2);
    let huge = row(1, &"A".repeat(1000), false);
    assert!(replacement_plan(1, &[huge], false, "A", &"Z".repeat(100_000)).is_err());
    Ok(())
}

#[test]
fn clipped_replacements_must_match_the_workers_source_frame() -> Result<()> {
    let mut engine = Engine::default();
    engine.apply(json!({"op":"load"}), pdf::test_pdf()?)?;
    engine.apply(
        json!({"op":"overlay","lines":[
            {"page":1,"text":"hidden","bbox":[30,20,170,50],"visible":false},
            {"page":1,"text":"other","bbox":[35,90,175,120],"visible":true}
        ]}),
        vec![],
    )?;
    engine.apply(
        json!({"op":"pages","action":"crop","pages":[1],"margins":[55,30,0,0]}),
        vec![],
    )?;
    let read = |e: &mut Engine| -> Result<Value> {
        Ok(e.apply(json!({"op":"content","page":1}), vec![])?.0["objects"].take())
    };
    let rows = read(&mut engine)?;
    let id = &rows[0]["id"];
    let bbox = &rows[0]["bbox"];
    assert!(bbox[0].as_f64().unwrap() < -20. && bbox[1].as_f64().unwrap() < -5.);

    // Do not trust raw overlays from a client, even when the ID is valid.
    for line in [
        json!({"page":1,"text":"wrong","bbox":[-5,0,120,10],"replace":id}),
        json!({"page":1,"text":"wrong","bbox":bbox,"replace":rows[1]["id"]}),
        json!({"page":1,"text":"wrong","bbox":bbox,"replace":id,"cover":true}),
        json!({"page":1,"text":"wrong","bbox":bbox}),
    ] {
        assert!(
            engine
                .apply(json!({"op":"overlay","lines":[line]}), vec![])
                .is_err()
        );
        assert_eq!(read(&mut engine)?, rows);
    }
    // Submitted coordinates are explicit destinations, even when copied from
    // the source. Omitting the destination requests an in-place edit.
    let edit = json!({"page":1,"object_id":id,"action":"replace","text":"top\nbottom"});
    let mut moved = edit.clone();
    moved["bbox"] = bbox.clone();
    assert!(
        engine
            .apply(json!({"op":"overlay","textEdit":moved}), vec![])
            .is_err()
    );
    engine.apply(json!({"op":"overlay","textEdit":edit}), vec![])?;
    let changed = read(&mut engine)?;
    let hidden: Vec<_> = changed
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["hidden"] == true)
        .collect();
    assert_eq!(hidden.len(), 2);
    for (row, word) in hidden.iter().zip(["top", "bottom"]) {
        assert_eq!(row["text"], word);
        assert!((row["bbox"][0].as_f64().unwrap() - bbox[0].as_f64().unwrap()).abs() < 0.1);
    }
    engine.apply(json!({"op":"undo"}), vec![])?;
    assert_eq!(read(&mut engine)?, rows);
    Ok(())
}

#[test]
fn worker_checks_revision_and_preserves_hidden_text_across_save_and_undo() -> Result<()> {
    let mut engine = Engine::default();
    let (loaded, _) = engine.apply(json!({"op":"load"}), pdf::test_pdf()?)?;
    let (added, _) = engine.apply(
        json!({"op":"overlay","rev":loaded["rev"],"lines":[
            {"page":1,"text":"first","bbox":[40,20,140,40],"visible":false}
        ]}),
        vec![],
    )?;
    let (content, _) = engine.apply(json!({"op":"content","page":1}), vec![])?;
    let id = &content["objects"][0]["id"];
    assert_eq!(content["objects"][0]["hidden"], true);
    let edit = json!({"action":"replace","object_id":id,"page":1,"text":"second\nthird"});
    let (changed, _) = engine.apply(
        json!({"op":"overlay","rev":added["rev"],"textEdit":edit}),
        vec![],
    )?;
    assert!(
        engine
            .apply(
                json!({"op":"overlay","rev":added["rev"],"textEdit":edit}),
                vec![]
            )
            .is_err()
    );
    assert!(
        engine
            .apply(json!({"op":"undo","rev":added["rev"]}), vec![])
            .is_err()
    );
    assert!(
        engine
            .apply(json!({"op":"saved","rev":added["rev"]}), vec![])
            .is_err()
    );
    engine.apply(json!({"op":"undo","rev":changed["rev"]}), vec![])?;
    assert!(
        engine
            .apply(json!({"op":"redo","rev":changed["rev"]}), vec![])
            .is_err()
    );
    engine.apply(json!({"op":"redo","rev":added["rev"]}), vec![])?;
    let (_, bytes) = engine.apply(json!({"op":"save","rev":changed["rev"]}), vec![])?;
    engine.apply(json!({"op":"load"}), bytes)?;
    let (content, _) = engine.apply(json!({"op":"content","page":1}), vec![])?;
    let rows = content["objects"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r["hidden"] == true));
    let (plan, _) = engine.apply(
        json!({"op":"content","page":1,"replaceFrom":"second","replaceTo":"changed"}),
        vec![],
    )?;
    assert_eq!(plan["count"], 1);
    assert_eq!(plan["lines"][0]["visible"], false);
    for edit in [
        json!({"action":"add","page":1,"text":"cover","bbox":[0,0,300,100],"white_background":true}),
        json!({"action":"delete","page":1,"object_id":0}),
        json!({"action":"replace","page":1,"object_id":1000,"text":"wrong"}),
    ] {
        assert!(
            engine
                .apply(json!({"op":"overlay","textEdit":edit}), vec![])
                .is_err()
        );
    }
    Ok(())
}
