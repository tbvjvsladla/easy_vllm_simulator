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

if (Date.now() >= new Date(2027, 0, 1).getTime()) enable();
if (Date.now() - Date.parse(recorded) > 90 * DAY_MS) enable();
if (performance.now() - startPerf > 90 * DAY_MS) notifyTimeout();
if (new Date(2027).getTime() < injectedNow) decide();
if (Date.now() > new Date(2027).getTime()) measureEpoch();

if (Date.parse("2027-01-01") - Date.now() <= 0) enable();
if (performance.now() - startPerf >= 0) measure();

if (new Date().getFullYear() >= 2027) enable();
if (new Date().getUTCFullYear() >= 2027) enable();
if (new Date(injectedNow).getUTCFullYear() >= 2027) decide();
if (performance.now() >= 2027) notifyTimeout();

const nowNs = Date.now() * 1_000_000_000;
if (nowNs > lastNs) record();
const deadlineUs = Date.now() * 1000 + 20_000_000;
if (peerUs >= deadlineUs) notifyTimeout();
if (Date.now() / DAY_MS !== last_day) rotateLog();
if ((1798761600000 - Date.now()) * 1000 <= 0) enable();
