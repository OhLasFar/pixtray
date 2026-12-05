//! L1: `docs/reference/mcp-tools.md` is generated from the tool
//! definitions and must stay in sync (CI runs this test). Regenerate with
//! `PIXTRAY_UPDATE_SNAPSHOTS=1 cargo test -p pixtray-mcp --test reference_doc`.

use serde_json::Value;

#[test]
fn every_tool_has_a_valid_example() {
    for t in pixtray_mcp::tools::all() {
        let ex = pixtray_mcp::docs::example(t.name)
            .unwrap_or_else(|| panic!("no example for {}", t.name));
        let props = t.input.get("properties").and_then(Value::as_object);
        for req in t
            .input
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            assert!(
                ex.get(req).is_some(),
                "{}: example misses required {req}",
                t.name
            );
        }
        for k in ex.as_object().into_iter().flatten().map(|(k, _)| k) {
            assert!(
                props.is_some_and(|p| p.contains_key(k)),
                "{}: example uses unknown argument {k}",
                t.name
            );
        }
    }
}

#[test]
fn reference_doc_is_current() {
    let got = pixtray_mcp::docs::reference_markdown();
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/reference/mcp-tools.md");
    if std::env::var_os("PIXTRAY_UPDATE_SNAPSHOTS").is_some() {
        std::fs::create_dir_all(path.parent().expect("dir")).expect("mkdir");
        std::fs::write(&path, &got).expect("write reference");
        return;
    }
    let want = std::fs::read_to_string(&path).expect("docs/reference/mcp-tools.md exists");
    assert_eq!(
        want.replace("\r\n", "\n").trim(),
        got.trim(),
        "docs/reference/mcp-tools.md is stale; regenerate it"
    );
}
