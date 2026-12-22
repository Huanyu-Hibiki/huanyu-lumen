//! `lumen` binary entry point: parse argv, run the library, print one JSON
//! envelope object, exit 0/1.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = lumen_cli::run(&args);
    let envelope = match &result {
        Ok(data) => serde_json::json!({ "ok": true, "data": data }),
        Err(err) => serde_json::json!({ "ok": false, "error": err }),
    };
    println!("{envelope}");
    std::process::exit(if result.is_ok() { 0 } else { 1 });
}
