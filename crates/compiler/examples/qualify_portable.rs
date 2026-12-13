use std::{env, fs};

use appwrap_compiler::portable::build::{compile, BuildRequest};

fn main() {
    let request_path = env::args().nth(1).expect("request path");
    let text = fs::read_to_string(request_path).expect("read request");
    let request: BuildRequest = serde_json::from_str(&text).expect("parse request");
    match compile(request) {
        Ok(result) => println!("{}", serde_json::to_string_pretty(&result).unwrap()),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}
