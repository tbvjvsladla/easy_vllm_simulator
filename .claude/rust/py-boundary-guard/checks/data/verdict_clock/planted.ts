const end = Date.parse("2027-01-01");
const now = Date.now();
if (now >= end) enable();
const REVIEW_DAYS = 90;
if (Date.now() - Date.parse(recorded) > REVIEW_DAYS * DAY_MS) enable();
switch (new Date().toISOString().slice(0, 10)) {
  case "2027-01-01": enable();
}
const { now: wallNow } = globalThis.Date;
if (wallNow() > Date.UTC(2027, 0, 1)) enable();
const opts = parseArgs({ options: { "policy-as-of": { type: "string" } } });

function elapsedAndStamps(cert: Certificate) {
  const start = Date.now();
  if (Date.now() - start > 5_000) notifyTimeout();
  if (performance.now() - startPerf > 5_000) notifyTimeout();
  const duration = process.hrtime.bigint() - startHr;
  record(`stamp-${new Date().toISOString()}`, fs.statSync(path).mtime);
  if (new Date() > cert.notAfter) reject();
}
