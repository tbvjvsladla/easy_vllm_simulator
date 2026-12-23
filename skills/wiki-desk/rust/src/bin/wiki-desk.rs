use std::io::Write;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

fn utc_now() -> Result<String, String> {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?;
    let seconds = libc::time_t::try_from(duration.as_secs()).map_err(|e| e.to_string())?;
    let mut utc = std::mem::MaybeUninit::uninit();
    // gmtime_r initializes the output on success and uses no shared libc state.
    let utc = unsafe {
        if libc::gmtime_r(&seconds, utc.as_mut_ptr()).is_null() {
            return Err("UTC timestamp is out of range".into());
        }
        utc.assume_init()
    };
    Ok(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        utc.tm_year + 1900,
        utc.tm_mon + 1,
        utc.tm_mday,
        utc.tm_hour,
        utc.tm_min,
        utc.tm_sec,
        duration.subsec_millis()
    ))
}

fn run() -> Result<u8, String> {
    let argv: Vec<_> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let output = wiki_desk::cli::run(&argv, &cwd, &utc_now()?).map_err(|e| e.to_string())?;
    std::io::stderr()
        .write_all(output.stderr.as_bytes())
        .map_err(|e| e.to_string())?;
    std::io::stdout()
        .write_all(output.stdout.as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(output.code)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
