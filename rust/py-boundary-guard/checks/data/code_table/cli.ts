// Planted TypeScript (fx/web/cli.ts): a literal exitCode and an unquoted-key value.
const report = { status: "ok" };
console.log(JSON.stringify(report));
process.exitCode = 3;
