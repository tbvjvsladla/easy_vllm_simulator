use recipe_runtime::operation_record::render_line as render;
use recipe_runtime::generation_api::{answer, constants, deployed_root};
use recipe_runtime::stdio::os_failure;
use std::io::{Read, Write};
use std::process::ExitCode;

/// Writes the whole answer to standard output; a failing descriptor is a deliberate diagnostic and a non-zero status.
fn deliver(bytes: &[u8]) -> ExitCode {
    let mut out = std::io::stdout().lock();
    match out.write_all(bytes).and_then(|()| out.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let line = os_failure(&error).line().into_utf8().unwrap_or_default();
            let _ = writeln!(
                std::io::stderr(),
                "recipe_generation_api: cannot write standard output: {line}"
            );
            ExitCode::from(1)
        }
    }
}

fn main() -> ExitCode {
    let command = std::env::args().nth(1);
    match command.as_deref() {
        Some("constants") => match render(&constants(&deployed_root())) {
            Ok(text) => deliver(format!("{text}\n").as_bytes()),
            Err(failure) => {
                let _ = writeln!(
                    std::io::stderr(),
                    "{}",
                    failure.line().into_utf8().unwrap_or_default()
                );
                ExitCode::from(1)
            }
        },
        Some("evaluate-jsonl") => {
            let mut bytes = Vec::new();
            if let Err(error) = std::io::stdin().lock().read_to_end(&mut bytes) {
                // The bytes read before the failure are not used: a request stream that broke is not a shorter stream.
                let line = os_failure(&error).line().into_utf8().unwrap_or_default();
                let _ = writeln!(
                    std::io::stderr(),
                    "recipe_generation_api: cannot read standard input: {line}"
                );
                return ExitCode::from(1);
            }
            let root = deployed_root();
            match recipe_runtime::operation_record::evaluate_jsonl(&bytes, |line| {
                answer(line, &root)
            }) {
                Ok(out) => deliver(&out),
                Err(failure) => {
                    let _ = writeln!(
                        std::io::stderr(),
                        "recipe_generation_api: {}",
                        failure.line().into_utf8().unwrap_or_default()
                    );
                    ExitCode::from(1)
                }
            }
        }
        _ => {
            let _ = writeln!(
                std::io::stderr(),
                "usage: recipe_generation_api constants | evaluate-jsonl"
            );
            ExitCode::from(2)
        }
    }
}
