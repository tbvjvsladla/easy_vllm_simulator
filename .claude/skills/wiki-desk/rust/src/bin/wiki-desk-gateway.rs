use std::process::ExitCode;

fn run() -> Result<u8, wiki_desk::gateway::Failure> {
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = wiki_desk::gateway::delivered_root(&executable)?;
    let cli = executable.with_file_name("wiki-desk");
    let args = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let original = std::env::var_os("SSH_ORIGINAL_COMMAND");
    wiki_desk::gateway::run(
        root,
        cli,
        &args,
        original.as_deref().map(|s| s.to_string_lossy()).as_deref(),
    )
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("{}", error.message);
            ExitCode::from(error.code)
        }
    }
}
