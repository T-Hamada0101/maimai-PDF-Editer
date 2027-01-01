#![windows_subsystem = "windows"]
mod browser;
mod config;
mod dialogs;
mod edit_api;
mod engine;
mod export;
mod font;
mod gui_bridge;
mod host;
mod layout;
mod mcp;
mod ocr;
mod ocr_session;
mod output;
mod pdf;
mod print_edits;
mod printer;
mod safety;
mod sandbox;
mod service;

#[cfg(feature = "ui-test")]
fn eval_ocr(args: &[String]) -> anyhow::Result<()> {
    anyhow::ensure!(args.len() == 4, "--ocr-json <pdf> <page> <model>");
    use serde_json::json;
    let mut worker = sandbox::Worker::new()?;
    let bytes = std::fs::read(&args[1])?;
    let (info, _) = worker.request(json!({"op":"load"}), &bytes)?;
    let pages: Vec<usize> = if args[2] == "all" {
        (1..=info["sizes"].as_array().unwrap().len()).collect()
    } else {
        vec![args[2].parse()?]
    };
    for page in pages {
        let (result, _) = worker.request(
            json!({"op":"ocr","page":page,"model":args[3],"orient":true}),
            &[],
        )?;
        println!("{}", serde_json::to_string(&result)?);
    }
    Ok(())
}
#[cfg(feature = "ui-test")]
mod checks;
fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--mcp")) {
        if let Err(err) = mcp::serve(std::env::args_os().skip(2)) {
            eprintln!("MCP: {err:#}");
            std::process::exit(1);
        }
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--pdf-worker") {
        if sandbox::serve().is_err() {
            std::process::exit(2)
        }
        return;
    }
    #[cfg(feature = "ui-test")]
    {
        let args: Vec<_> = std::env::args().skip(1).collect();
        if args.first().is_some_and(|x| x == "--check-layout") {
            if let Err(err) = checks::layout(&args) {
                eprintln!("{err:#}");
                std::process::exit(1);
            }
            return;
        }
        if args.first().is_some_and(|x| x == "--check-cache") {
            if let Err(err) = checks::cache(&args) {
                eprintln!("{err:#}");
                std::process::exit(1);
            }
            return;
        }
        if args.first().is_some_and(|x| x == "--check-artwork") {
            if let Err(err) = checks::artwork(&args) {
                eprintln!("{err:#}");
                std::process::exit(1);
            }
            return;
        }
        if args.first().is_some_and(|x| x == "--check-images") {
            if let Err(err) = checks::image_boxes(&args) {
                eprintln!("{err:#}");
                std::process::exit(1);
            }
            return;
        }
        if args.first().is_some_and(|x| x == "--check-worker") {
            if let Err(err) = checks::check(&args[1], std::path::Path::new(&args[2])) {
                eprintln!("{err:#}");
                std::process::exit(1);
            }
            return;
        }
        if args.first().is_some_and(|x| x == "--ocr-json") {
            if let Err(err) = eval_ocr(&args) {
                eprintln!("{err:#}");
                std::process::exit(1);
            }
            return;
        }
    }

    if let Err(err) = host::start() {
        #[cfg(feature = "ui-test")]
        {
            eprintln!("{err:#}");
            browser::trace(&format!("FAIL {err:#}"));
        }
        #[cfg(not(feature = "ui-test"))]
        dialogs::message(
            std::ptr::null_mut(),
            config::TITLE,
            &format!("{err:#}"),
            windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONERROR,
        );
        std::process::exit(1);
    }
}
