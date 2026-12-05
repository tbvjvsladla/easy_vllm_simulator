//! Reporting API call validation.

use agent_runtime_support::json::wire::Record;
use sweep_stop::bench_reporting_api::evaluate_operation;
use sweep_stop::report_support::Diagnostics;

#[test]
fn an_unknown_operation_and_wrong_calls_fail_as_python_calls_do() {
    let mut diagnostics = Diagnostics::default();
    let empty = Record::Object(Vec::new());
    let unknown = evaluate_operation("doc_naming.nope", &empty, &mut diagnostics).unwrap_err();
    assert_eq!(unknown.class(), "ValueError");
    let missing = evaluate_operation("doc_naming.gpu_key", &empty, &mut diagnostics).unwrap_err();
    assert_eq!(missing.class(), "TypeError");
    assert_eq!(
        missing.message().into_utf8().unwrap(),
        "gpu_key() missing 1 required positional argument: 'gpu_model'"
    );
    let mut stray = Record::Object(Vec::new());
    stray.set("gpu_model", Record::Null);
    stray.set("extra", Record::Null);
    let extra = evaluate_operation("doc_naming.gpu_key", &stray, &mut diagnostics).unwrap_err();
    assert_eq!(
        extra.message().into_utf8().unwrap(),
        "gpu_key() got an unexpected keyword argument 'extra'"
    );
}
