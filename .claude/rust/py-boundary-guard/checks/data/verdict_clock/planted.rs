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

fn prune_document_ledger(now: SystemTime, recorded: SystemTime) {
    let _ = now.duration_since(recorded)? > Duration::from_secs(REVIEW_DAYS * 86_400);
}

fn housekeeping(recorded: SystemTime) {
    prune_document_ledger(SystemTime::now(), recorded);
}

fn record_age(file: Metadata, started: SystemTime, clock: Instant) {
    let recorded = file.modified()?;
    let _ = recorded.elapsed()? > Duration::from_secs(REVIEW_DAYS * 86_400);
    let _ = file.modified()?.elapsed()? > Duration::from_secs(REVIEW_DAYS * 86_400);
    let _ = started.elapsed()? > Duration::from_secs(REVIEW_DAYS * 86_400);
    let _ = clock.elapsed() > Duration::from_secs(REVIEW_DAYS * 86_400);
    let recorded = Instant::now();
    let _ = recorded.elapsed() > Duration::from_secs(REVIEW_DAYS * 86_400);
    let initial = SystemTime::now();
    let _ = initial.elapsed()? > Duration::from_secs(REVIEW_DAYS * 86_400);
    let before: SystemTime = read_record_time();
    let _ = before.elapsed()? > Duration::from_secs(REVIEW_DAYS * 86_400);
}

fn countdown() {
    const CUTOVER_EPOCH: i64 = 1_798_761_600;
    let now_secs = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
    let left = CUTOVER_EPOCH - now_secs;
    let _ = left <= 0;
    let _ = now_secs - CUTOVER_EPOCH >= 0;
    let start = Instant::now();
    let _ = 30 - start.elapsed().as_secs() as i64 <= 0;
}

fn day_units(recorded: SystemTime, timer: Instant) {
    let _ = SystemTime::now().duration_since(recorded)? > Duration::from_secs(90 * SECS_PER_DAY);
    let _ = timer.elapsed() > Duration::from_secs(90 * SECS_PER_DAY);
}

fn datetime_macros(injected: OffsetDateTime, start: Instant) {
    let _ = OffsetDateTime::now_utc() >= datetime!(2027-01-01 0:00 UTC);
    let _ = injected >= time::macros::datetime!(2027-01-01 0:00 UTC);
    let _ = start.elapsed() > Duration::from_secs(30);
}

fn chrono(recorded: NaiveDate, reference: DateTime<Utc>, start: Instant, n: Days, months: Months) {
    let _ = Utc::now().date_naive() > recorded.checked_add_days(Days::new(90)).unwrap();
    let _ = Utc::now().date_naive() > recorded + Days::new(90);
    let _ = Utc::now().date_naive() > recorded + Months::new(3);
    let _ = Utc::now().date_naive() > recorded.checked_sub_days(n).unwrap();
    let _ = Utc::now().date_naive() > recorded.checked_add_months(months).unwrap();
    let _ = Utc::now().date_naive() > recorded.checked_sub_months(months).unwrap();
    let _ = Utc::now().signed_duration_since(reference).num_days() > 90;
    let _ = Utc::now().signed_duration_since(reference).num_weeks() > 12;
    let _ = Utc::now() > reference + TimeDelta::try_days(90).unwrap();
    let _ = Utc::now() > reference + TimeDelta::try_weeks(12).unwrap();
    let _ = Utc::now() >= Utc.with_ymd_and_hms(2027, 1, 1, 0, 0, 0).unwrap();
    let _ = reference >= Utc.with_ymd_and_hms(2027, 1, 1, 0, 0, 0).unwrap();
    let _ = start.elapsed() > Duration::from_secs(30);
}

use std::time::{Instant as Steady, SystemTime as Wall};

fn clock_types(start: Wall, recorded: Steady) {
    let _ = start.elapsed()? > Duration::from_secs(REVIEW_DAYS * 86_400);
    let _ = recorded.elapsed() > Duration::from_secs(REVIEW_DAYS * 86_400);
    let _ = Wall::elapsed(&start)? > Duration::from_secs(REVIEW_DAYS * 86_400);
    let _ = Steady::elapsed(&recorded) > Duration::from_secs(REVIEW_DAYS * 86_400);
    let stored = UNIX_EPOCH + Duration::from_secs(seconds_from_record);
    let _ = stored.elapsed()? > Duration::from_secs(REVIEW_DAYS * 86_400);
    let _ = OffsetDateTime::now_utc() >= time::macros::datetime!(2027-01-01 0:00 UTC);
    let _ = Steady::now().elapsed() > Duration::from_secs(REVIEW_DAYS * 86_400);
}

fn record_rollover(last_day: &str, FIRST_YEAR: i32, year_month: &str) {
    let today = Utc::now();
    let _ = today.format("%Y%m%d").to_string() != last_day;
    let _ = today.year() != FIRST_YEAR;
    let _ = today.format("%Y-%m").to_string() != year_month;
    let _ = today.format("%Y%m%d").to_string() >= "20270101".to_string();
}

fn record_deadlines(last_ns: u64, peer_us: u128, last_day: u64) {
    const SECS_PER_DAY: u64 = 86_400;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let now_ns = now.as_secs() * 1_000_000_000 + u64::from(now.subsec_nanos());
    let _ = now_ns > last_ns;
    let deadline_us = now.as_micros() + 20_000_000;
    let _ = peer_us >= deadline_us;
    let _ = now.as_secs() / SECS_PER_DAY != last_day;
    let until_ms = 1_798_761_600_u64.saturating_sub(now.as_secs()) * 1000;
    let _ = until_ms == 0;
}
