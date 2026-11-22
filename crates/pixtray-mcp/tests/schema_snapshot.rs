//! M12: snapshot of the agent-facing tool contract. A failing test means
//! a schema changed: review it as a potentially breaking change for MCP
//! clients, then regenerate with
//! `PIXTRAY_UPDATE_SNAPSHOTS=1 cargo test -p pixtray-mcp --test schema_snapshot`.

use serde_json::{Value, json};

#[test]
fn tool_schemas_match_snapshot() {
    let tools: Vec<Value> = pixtray_mcp::tools::all()
        .into_iter()
        .map(|t| {
            json!({
                "name": t.name,
                "title": t.title,
                "read_only": t.read_only,
                "input": t.input,
                "output": t.output,
            })
        })
        .collect();
    let got = serde_json::to_string_pretty(&json!({
        "instructions": pixtray_mcp::tools::INSTRUCTIONS,
        "tools": tools,
    }))
    .expect("json");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/tools.json");
    if std::env::var_os("PIXTRAY_UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, &got).expect("write snapshot");
        return;
    }
    let want = std::fs::read_to_string(&path).expect("snapshot exists");
    assert_eq!(
        want.replace("\r\n", "\n").trim(),
        got.trim(),
        "MCP tool contract changed; review and regenerate the snapshot"
    );
}
