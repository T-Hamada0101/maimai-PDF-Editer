use super::{MAX_HITS, MAX_PAGES, MAX_TERM_BYTES};
use serde_json::{Value, json};

fn tool(
    name: &str,
    description: &str,
    read_only: bool,
    properties: Value,
    required: &[&str],
) -> Value {
    json!({
        "name":name,
        "description":description,
        "inputSchema":{"type":"object","properties":properties,
            "required":required,"additionalProperties":false},
        "annotations":{"readOnlyHint":read_only},
    })
}

pub(crate) fn tools() -> Vec<Value> {
    let page = json!({"type":"integer","minimum":1,"maximum":MAX_PAGES,"description":"1-based page number."});
    let pages = json!({"type":"array","items":page,"minItems":1,"maxItems":MAX_PAGES,"uniqueItems":true,
        "description":"Distinct 1-based pages, in processing order."});
    let object_id = json!({"type":"integer","minimum":i32::MIN,"maximum":i32::MAX,
        "description":"Placement ID from pdf_objects with kind images for this page and revision. Nested IDs may be negative."});
    let bbox = json!({"type":"array","items":{"type":"number"},"minItems":4,"maxItems":4,
        "description":"[left,top,right,bottom] in displayed page points, origin at top left."});
    let path = json!({"type":"string","minLength":1,"description":"Existing input file relative to the allowed root."});
    let action = json!({"type":"string","enum":["add","replace","move","delete"]});
    vec![
        tool(
            "pdf_search",
            "Search all pages or the supplied pages. Match case-insensitively after NFKC normalization, ignoring whitespace. Native start/end are UTF-16 offsets. OCR hits have boxes.",
            true,
            json!({
                "pages":pages,"term":{"type":"string","minLength":1,"maxLength":MAX_TERM_BYTES,"description":"Up to 1024 UTF-8 bytes."},
                "include_ocr":{"type":"boolean","default":true},
                "limit":{"type":"integer","minimum":1,"maximum":MAX_HITS,"default":100}
            }),
            &["term"],
        ),
        tool(
            "pdf_text_replace_all",
            "Preview a count by default. Set preview=false to apply all changes in one undo step. Exact case-sensitive literal matches inside each text object, including invisible text. Omit pages for the whole document. Fonts and appearance may change.",
            false,
            json!({
                "pages":pages,
                "from":{"type":"string","minLength":1},
                "to":{"type":"string","description":"An empty string removes each match."},
                "preview":{"type":"boolean","default":true}
            }),
            &["from", "to"],
        ),
        tool(
            "pdf_objects",
            "Inspect text objects, embedded images, figure regions, or paint-order objects. Use text/images to get editable IDs. Figures and all are for inspection, OCR and area copy. Grouped images are read-only. Refresh IDs after edits.",
            true,
            json!({"page":page,"kind":{"type":"string","enum":["text","images","figures","all"]}}),
            &["page", "kind"],
        ),
        tool(
            "pdf_area_image",
            "Return a rendered region (bbox) including drawings, or an isolated image placement (object_id). Specify exactly one. Does not use the clipboard.",
            true,
            json!({"page":page,"bbox":bbox,"object_id":object_id}),
            &["page"],
        ),
        tool(
            "pdf_text_edit",
            "Add visible text with bbox and text. Replace requires object_id and text, optionally bbox. Move requires object_id and bbox. Delete requires only object_id. Existing invisible text remains invisible. Text is typeset again and its font can change.",
            false,
            json!({
                "page":page,"action":action,
                "object_id":{"type":"integer","minimum":0,"maximum":i32::MAX,
                    "description":"Text object ID from pdf_objects kind text on this page and revision."},
                "bbox":bbox,"text":{"type":"string","minLength":1,"description":"Newlines split the rectangle into equal height rows."},
                "color":{"type":"array","minItems":3,"maxItems":3,
                    "items":{"type":"integer","minimum":0,"maximum":255},"description":"RGB, default [20,26,34]."},
                "white_background":{"type":"boolean","description":"Add only. Rejects overlap with existing text. This is not redaction."}
            }),
            &["page", "action"],
        ),
        tool(
            "pdf_image_edit",
            "Add requires a PNG/JPEG path and bbox. Replace requires object_id, path and bbox. Move/resize requires object_id and bbox. Delete requires only object_id. Use pdf_objects kind images.",
            false,
            json!({"page":page,"action":action,"bbox":bbox,"object_id":object_id,"path":path,
                "visible_only":{"type":"boolean","description":"Move only. Fit the clipped visible portion instead of the full placement."}
            }),
            &["page", "action"],
        ),
        tool(
            "pdf_page_edit",
            "Move pages to at, delete pages, rotate by angle, crop by margins, split with vertical, or number pages. To insert before a 1-based position at (N+1 appends), give one reference page in pages and choose blank, insert (PDF path) or append_image (PNG/JPEG path). Cropping is not redaction.",
            false,
            json!({
                "pages":pages,
                "action":{"type":"string","enum":["move","delete","rotate","crop","split","blank","insert","append_image","number"]},
                "at":{"type":"integer","minimum":1,"description":"1-based first page position after the move or insertion."},
                "path":path,
                "angle":{"type":"integer","enum":[-90,90,180,270],"description":"Clockwise degrees."},
                "margins":{"type":"array","items":{"type":"number","minimum":0},"minItems":4,"maxItems":4,
                    "description":"Points removed from [left,top,right,bottom]."},
                "vertical":{"type":"boolean","description":"True for left/right halves. False for top/bottom."},
                "reverse":{"type":"boolean","description":"Reverse the two halves of each split page."},
                "fraction":{"type":"number","minimum":0.05,"maximum":0.95,"description":"Split location, default 0.5."},
                "start":{"type":"integer","minimum":0,"maximum":99999,"description":"First printed page number, default 1."},
                "size":{"type":"number","minimum":6,"maximum":48,"description":"Page number size in points, default 11."},
                "position":{"type":"string","enum":["bottom","right","left","top"],"description":"Number placement, default bottom center."}
            }),
            &["pages", "action"],
        ),
    ]
}
