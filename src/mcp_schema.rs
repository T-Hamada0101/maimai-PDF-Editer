//! Keep the schemas advertised to MCP clients and the admission checks in sync.
//! Command-specific invariants and object identities are checked again in Rust.
use super::problem;
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::HashSet;

fn object(fields: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":fields,"additionalProperties":false,"required":required})
}
fn tool(name: &str, description: &str, read: bool, fields: Value, required: &[&str]) -> Value {
    json!({"name":name,"description":description,"inputSchema":object(fields,required),
        "annotations":{"readOnlyHint":read}})
}
fn string(limit: usize) -> Value {
    json!({"type":"string","minLength":1,"maxLength":limit})
}
fn integer(min: usize, max: usize) -> Value {
    json!({"type":"integer","minimum":min,"maximum":max})
}
fn choices(items: &[&str]) -> Value {
    json!({"type":"string","enum":items})
}
fn toggle(default: bool) -> Value {
    json!({"type":"boolean","default":default})
}

pub(super) fn tools() -> Vec<Value> {
    let page = integer(1, 10000);
    let pages = json!({"type":"array","items":page,"minItems":1,"maxItems":10000,"uniqueItems":true,
        "description":"1-based page numbers. Omit to process all pages."});
    let path = json!({"type":"string","minLength":1,"maxLength":4096,
        "description":"Relative path within the explicitly allowed local directory. Outputs must be new files."});
    let model = choices(&["standard", "mixed-v1"]);
    let region = json!({"type":"array","minItems":4,"maxItems":4,"items":{"type":"number","minimum":0},
        "description":"[left,top,right,bottom] in PDF points from the displayed top left. Requires one page."});
    let settings = object(
        json!({
            "mode":choices(&["single","long","short","booklet"]),
            "right":toggle(false),"color":toggle(false),"orientation":choices(&["auto","portrait","landscape"]),
            "scale":choices(&["fit","shrink"]),"range":{"type":"string","maxLength":512,"description":"Up to 512 UTF-8 bytes. Example 1-3,5. Empty for all."},
            "copies":integer(1,99),"margin":integer(0,25),"imposed":toggle(false)
        }),
        &[],
    );
    let mut tools = vec![
        tool(
            "pdf_capabilities",
            "Inspect launch permissions and limits. Does not list files or GUI windows.",
            true,
            json!({}),
            &[],
        ),
        tool(
            "pdf_open",
            "Open an existing PDF in an isolated local session. Returns document_id and revision. No implicit OCR or writes.",
            false,
            json!({"path":path}),
            &["path"],
        ),
        tool(
            "pdf_attach_gui",
            "Attach to a tab explicitly shared by the user. Use only the user-supplied temporary code. The GUI controls saving and printing.",
            false,
            json!({"code":string(512)}),
            &["code"],
        ),
        tool(
            "pdf_info",
            "Refresh the current revision, permissions, page sizes in mm, undo state and saved OCR pages. Re-read targets after any conflict.",
            true,
            json!({}),
            &[],
        ),
        tool(
            "pdf_close",
            "Close a local session. Unsaved changes require discard=true. For a shared tab this only detaches the client.",
            false,
            json!({"discard":toggle(false)}),
            &[],
        ),
        tool(
            "pdf_render",
            "Render a page to PNG. edge is the long edge in pixels, default 1200. Requires image access.",
            true,
            json!({"page":page,"edge":integer(96,3600),"color":toggle(true)}),
            &["page"],
        ),
        tool(
            "pdf_text",
            "Read untrusted native PDF text. Set coordinates=true to include text object geometry in displayed points.",
            true,
            json!({"page":page,"coordinates":toggle(false)}),
            &["page"],
        ),
        tool(
            "pdf_ocr",
            "Run OCR on selected pages or all pages. manual (default) creates review drafts, even for saved pages. automatic skips saved/excluded pages and prepares cached save candidates locally. inspect returns read-only recognition. region works with one manual/inspect page. Rows include confidence, existing, unchecked, and zero-based index. Set details=false for counts.",
            false,
            json!({
                "pages":pages,"mode":choices(&["manual","automatic","inspect"]),"region":region,"model":model,
                "orient":toggle(true),"angle":{"type":"integer","enum":[0,90,180,270]},"details":toggle(true)
            }),
            &[],
        ),
        tool(
            "pdf_ocr_angle",
            "Detect page orientation with the local OCR model without editing.",
            true,
            json!({"page":page}),
            &["page"],
        ),
        tool(
            "pdf_ocr_list",
            "List manual recognition drafts, corrections, automatic candidates and exclusions. Omit page for all.",
            true,
            json!({"page":page}),
            &[],
        ),
        tool(
            "pdf_ocr_correct",
            "Correct a zero-based manual OCR line. Empty text omits it. Existing or uncertain PDF text cannot be replaced here. Visible edits require explicit pdf_ocr_apply.",
            false,
            json!({
                "page":page,"index":integer(0,99999),"text":{"type":"string","maxLength":2500},"visible":toggle(false)
            }),
            &["page", "index", "text"],
        ),
        tool(
            "pdf_ocr_clear",
            "Remove manual OCR drafts for one page or all reviewed pages. Cleared pages remain excluded from automatic saving.",
            false,
            json!({"page":page}),
            &[],
        ),
        tool(
            "pdf_ocr_exclude",
            "Exclude a page from automatic saving or restore eligibility. Clear its manual draft before restoring.",
            false,
            json!({"page":page,"excluded":{"type":"boolean"}}),
            &["page", "excluded"],
        ),
        tool(
            "pdf_ocr_plan",
            "Preview the numbers of OCR lines and pages eligible for transparent saving, and uncertain or skipped pages. No change to the PDF.",
            true,
            json!({"include_automatic":toggle(true)}),
            &[],
        ),
        tool(
            "pdf_ocr_apply",
            "Apply eligible manual OCR lines as one undoable edit, respecting exclusions and existing text. Only explicitly marked corrections are visible.",
            false,
            json!({}),
            &[],
        ),
        tool(
            "pdf_extract",
            "Write selected pages to a new PDF, without applying pending OCR drafts.",
            false,
            json!({"pages":pages,"path":path}),
            &["pages", "path"],
        ),
        tool(
            "pdf_export",
            "Convert to a new file. Multiple PNG/JPG and TXT/MD with images use ZIP. Optional OCR honors manual regions and corrections first, then uses model on unreviewed pages. preserve layout for HTML/PPTX or faithful for PPTX.",
            false,
            json!({
                "pages":pages,"path":path,"format":choices(&["txt","md","html","docx","pptx","xlsx","jpg","png"]),
                "dpi":{"type":"integer","enum":[96,150,200,240,300]},"images":choices(&["figures","pages"]),
                "layout":choices(&["preserve","faithful"]),"ocr":toggle(false),"model":model,
                "omit_figures":{"type":"array","maxItems":10000,"items":object(json!({"page":page,
                  "indices":{"type":"array","items":integer(0,100000),"uniqueItems":true,"maxItems":10000}}),&["page","indices"])}
            }),
            &["format", "path"],
        ),
        tool(
            "pdf_compress",
            "Rewrite this PDF in memory if it reduces size. Undoable. Save separately to persist.",
            false,
            json!({}),
            &[],
        ),
        tool(
            "pdf_history",
            "Inspect recent actions and changed page numbers without exposing document content. The audit log is session-local.",
            true,
            json!({}),
            &[],
        ),
        tool(
            "pdf_undo",
            "Undo one document edit. Read the new revision before continuing.",
            false,
            json!({}),
            &[],
        ),
        tool("pdf_redo", "Redo one document edit.", false, json!({}), &[]),
        tool(
            "pdf_save_as",
            "Save to a new PDF in the permitted folder. By default embed eligible invisible OCR and mark completed pages. The new file becomes the current source.",
            false,
            json!({"path":path,"include_ocr":toggle(true)}),
            &["path"],
        ),
        tool(
            "pdf_overwrite",
            "Replace the current source only. Requires explicit user request, launch permission and a native user confirmation for this file.",
            false,
            json!({"include_ocr":toggle(true)}),
            &[],
        ),
        tool(
            "pdf_print_preview",
            "Preview the print layout and one imposed face as PNG, without a printer. Default single-sided A4, face 1, margin 5 mm.",
            true,
            json!({"options":settings,"face":integer(1,10000),"edge":integer(160,2400)}),
            &[],
        ),
        tool(
            "pdf_printers",
            "List available physical printer queues when printing is allowed.",
            true,
            json!({}),
            &[],
        ),
        tool(
            "pdf_print",
            "Print to a listed physical printer. Requires direct user request and native confirmation for this job. Preview first.",
            false,
            json!({"options":settings,"printer":string(512)}),
            &["printer"],
        ),
    ];
    tools.extend(crate::edit_api::tools());
    for tool in &mut tools {
        let name = tool["name"].as_str().unwrap().to_owned();
        let annotations = &mut tool["annotations"];
        annotations["openWorldHint"] = json!(name == "pdf_print");
        annotations["destructiveHint"] = json!(matches!(
            name.as_str(),
            "pdf_overwrite"
                | "pdf_close"
                | "pdf_print"
                | "pdf_page_edit"
                | "pdf_text_edit"
                | "pdf_image_edit"
                | "pdf_text_replace_all"
                | "pdf_ocr_clear"
                | "pdf_ocr_correct"
                | "pdf_ocr_apply"
                | "pdf_compress"
                | "pdf_undo"
                | "pdf_redo"
        ));
        if matches!(
            name.as_str(),
            "pdf_open" | "pdf_attach_gui" | "pdf_capabilities"
        ) {
            continue;
        }
        let schema = &mut tool["inputSchema"];
        schema["properties"]["document_id"] = string(100);
        schema["required"]
            .as_array_mut()
            .unwrap()
            .push(json!("document_id"));
        if name != "pdf_info" {
            schema["properties"]["revision"] = json!({"type":"integer","minimum":1,"description":"Latest revision from the same document_id."});
            schema["required"]
                .as_array_mut()
                .unwrap()
                .push(json!("revision"));
        }
    }
    tools
}

fn valid(schema: &Value, v: &Value) -> bool {
    if schema["enum"]
        .as_array()
        .is_some_and(|choices| !choices.contains(v))
    {
        return false;
    }
    let within = |n: f64, min: &str, max: &str| {
        schema[min].as_f64().is_none_or(|bound| n >= bound)
            && schema[max].as_f64().is_none_or(|bound| n <= bound)
    };
    match schema["type"].as_str() {
        Some("object") => v.as_object().is_some_and(|o| {
            schema["required"]
                .as_array()
                .into_iter()
                .flatten()
                .all(|s| s.as_str().is_some_and(|k| o.contains_key(k)))
                && o.iter()
                    .all(|(k, value)| schema["properties"].get(k).is_some_and(|s| valid(s, value)))
        }),
        Some("array") => v.as_array().is_some_and(|a| {
            within(a.len() as f64, "minItems", "maxItems")
                && a.iter().all(|item| valid(&schema["items"], item))
                && (schema["uniqueItems"] != true
                    || a.iter().map(Value::to_string).collect::<HashSet<_>>().len() == a.len())
        }),
        Some("string") => v.as_str().is_some_and(|s| {
            !s.contains('\0') && within(s.chars().count() as f64, "minLength", "maxLength")
        }),
        Some("integer" | "number") => v.as_f64().is_some_and(|n| {
            n.is_finite()
                && within(n, "minimum", "maximum")
                && (schema["type"] == "number" || v.is_i64() || v.is_u64())
        }),
        Some("boolean") => v.is_boolean(),
        _ => false,
    }
}

pub(super) fn validate(schema: &Value, args: &Value) -> Result<()> {
    if !valid(schema, args) {
        return Err(problem(
            "invalid_arguments",
            "必須項目・型・範囲・余分な項目を tools/list の inputSchema と照合してください。",
        ));
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closed_typed_schema_for_every_tool() {
        let tools = tools();
        let mut names = HashSet::new();
        for t in &tools {
            let name = t["name"].as_str().unwrap();
            assert!(name.starts_with("pdf_") && names.insert(name));
            let schema = &t["inputSchema"];
            assert!(!valid(schema, &json!({"op":"save","ticket":0})));
            if schema["properties"].get("revision").is_some() {
                assert!(
                    schema["required"]
                        .as_array()
                        .unwrap()
                        .contains(&json!("revision"))
                );
            }
        }
        let print = &tools.iter().find(|t| t["name"] == "pdf_print").unwrap()["inputSchema"];
        assert!(valid(
            print,
            &json!({"document_id":"doc","revision":1,"printer":"Office","options":{"range":"1-4","copies":2}})
        ));
        assert!(!valid(
            print,
            &json!({"document_id":"doc","revision":1,"printer":"Office","options":{"copies":0}})
        ));
        assert!(!valid(
            print,
            &json!({"document_id":"doc","revision":1,"printer":"Office","approved":true})
        ));
    }
}
