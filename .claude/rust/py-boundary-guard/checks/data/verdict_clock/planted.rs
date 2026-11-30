const CUTOVER: &str = "2027-01-01";
const REVIEW_DAYS: i64 = 90;

fn verdict(recorded_at: Date) -> bool {
    let current = Utc::now();
    if current.to_string().as_str() >= CUTOVER {
        return true;
    }
    current > recorded_at.add_days(REVIEW_DAYS)
}

fn choose(arg: &str) {
    match arg {
        "--as-of" | "--policy-as-of" => enable_temporary_mode(),
        _ => (),
    }
}

fn switch() -> bool {
    match utc_now().as_str() {
        "2026-12-31" | "2027-01-01" => true,
        _ => false,
    }
}

fn elapsed_and_stamps(start: SystemTime, cert: Certificate) {
    let _ = Instant::now().elapsed() > Duration::from_secs(30);
    let _ = SystemTime::now().duration_since(start).unwrap() > Duration::days(1);
    let a = SystemTime::now();
    let b = SystemTime::now();
    let _ = b.duration_since(a).unwrap() > Duration::days(1);
    let _ = Utc::now() < cert.not_after();
    let _ = Instant::now() > Instant::now() + Duration::from_secs(4);
    log(Utc::now());
    write_record(SystemTime::now(), file.modified());
}

fn injected(ref_time: Date, record: Date, cert: Certificate) {
    let _ = ref_time > record.add_days(REVIEW_DAYS);
    let _ = ref_time > parse_date("2027-01-01");
    let _ = cert.not_after() < ref_time;
}
