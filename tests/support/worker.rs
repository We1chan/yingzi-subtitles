//! Stand-in for yingzi-infer.exe. Its second alignment never matches the text.
use std::io::{BufRead, Write};

fn main() {
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let kind = |name: &str| line.contains(&format!("\"kind\":\"{name}\""));
        let wrong = r#"[{"text":"错","start_time":0.1,"end_time":0.5}]"#;
        let data = if kind("vad") {
            "[[[0,2],[3,5],[6,8]]]".into()
        } else if kind("asr") {
            let row = |text| format!(r#"{{"text":"{text}","language":"Chinese"}}"#);
            format!("[{},{},{}]", row("好的。"), row("♪～"), row("气温25℃。"))
        } else if kind("align") && line.contains("好的") {
            let good = r#"{"text":"好","start_time":0.2,"end_time":0.6},{"text":"的","start_time":0.6,"end_time":1.0}"#;
            format!("[[{good}],{wrong}]")
        } else if kind("align") {
            format!("[{wrong}]")
        } else {
            "null".into()
        };
        println!("{{\"data\":{data}}}");
        std::io::stdout().flush().unwrap();
    }
}
