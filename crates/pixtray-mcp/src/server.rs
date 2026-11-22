//! rmcp stdio server (M1). Thin by design: `tools/list` is answered
//! locally from [`crate::tools`]; every `tools/call` is relayed to the
//! running app over IPC (`mcp.call`), where policy, masking, quotas,
//! confirmations and audit live. The helper never captures anything.

use std::borrow::Cow;
use std::sync::{Arc, Mutex};

use pixtray_ipc::Connection;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    JsonObject, ListToolsResult, PaginatedRequestParams, Resource, ServerCapabilities,
    ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};
use serde_json::{Value, json};

use crate::tools;

/// The helper-side MCP server.
#[derive(Clone)]
pub struct PixServer {
    ipc: Arc<Mutex<Connection>>,
}

impl PixServer {
    /// Wrap an open IPC connection to the app.
    pub fn new(conn: Connection) -> Self {
        Self {
            ipc: Arc::new(Mutex::new(conn)),
        }
    }
}

/// rmcp tool list built from the catalogue.
pub fn tool_list() -> Vec<Tool> {
    tools::all()
        .into_iter()
        .map(|t| {
            let input: JsonObject = match t.input {
                Value::Object(m) => m,
                _ => JsonObject::new(),
            };
            let mut tool = Tool::new(t.name, t.description, Arc::new(input))
                .with_title(t.title)
                .with_annotations(
                    ToolAnnotations::with_title(t.title)
                        .read_only(t.read_only)
                        .destructive(false)
                        .open_world(false),
                );
            if let Some(Value::Object(o)) = t.output {
                tool = tool.with_raw_output_schema(Arc::new(o));
            }
            tool
        })
        .collect()
}

/// Turn the app's `mcp.call` answer into an MCP tool result.
///
/// Answer shape: `{text, images:[{data,mime}], links:[{uri,name,mime}],
/// structured, is_error}`.
pub fn to_result(v: &Value) -> CallToolResult {
    let mut content = Vec::new();
    if let Some(imgs) = v.get("images").and_then(Value::as_array) {
        for i in imgs {
            if let (Some(d), Some(m)) = (
                i.get("data").and_then(Value::as_str),
                i.get("mime").and_then(Value::as_str),
            ) {
                content.push(ContentBlock::image(d, m));
            }
        }
    }
    if let Some(links) = v.get("links").and_then(Value::as_array) {
        for l in links {
            if let (Some(uri), Some(name)) = (
                l.get("uri").and_then(Value::as_str),
                l.get("name").and_then(Value::as_str),
            ) {
                let mut r = Resource::new(uri, name);
                if let Some(m) = l.get("mime").and_then(Value::as_str) {
                    r = r.with_mime_type(m);
                }
                content.push(ContentBlock::resource_link(r));
            }
        }
    }
    let structured = v.get("structured").cloned().filter(|s| !s.is_null());
    let text = v
        .get("text")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| structured.as_ref().map(Value::to_string))
        .unwrap_or_default();
    content.insert(0, ContentBlock::text(text));
    let is_error = v.get("is_error").and_then(Value::as_bool).unwrap_or(false);
    let mut r = if is_error {
        CallToolResult::error(content)
    } else {
        CallToolResult::success(content)
    };
    r.structured_content = structured;
    r
}

/// Tool-level error the agent can read.
pub fn error_result(code: &str, message: &str) -> CallToolResult {
    to_result(&json!({
        "text": format!("{code}: {message}"),
        "structured": {"error": {"code": code, "message": message}},
        "is_error": true,
    }))
}

impl ServerHandler for PixServer {
    fn get_info(&self) -> ServerConfig {
        let caps = ServerCapabilities::builder().enable_tools().build();
        ServerConfig::new(caps)
            .with_server_info(Implementation::new("pixtray", env!("CARGO_PKG_VERSION")))
            .with_instructions(tools::INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult::with_all_items(tool_list()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let name: Cow<'static, str> = request.name.clone();
        if !tools::all().iter().any(|t| t.name == name) {
            return Ok(error_result("NOT_FOUND", &format!("unknown tool {name}")).into());
        }
        let (client, version) = context.peer.peer_info().map_or_else(
            || ("mcp-client".to_string(), String::new()),
            |p| (p.client_info.name.clone(), p.client_info.version.clone()),
        );
        let params = json!({
            "client": client,
            "client_version": version,
            "tool": name,
            "args": request.arguments.map_or(Value::Object(JsonObject::new()), Value::Object),
        });
        let ipc = Arc::clone(&self.ipc);
        let answer = tokio::task::spawn_blocking(move || {
            let mut conn = ipc
                .lock()
                .map_err(|_| pixtray_ipc::Error::Decode("ipc lock poisoned".into()))?;
            pixtray_ipc::call(&mut *conn, "mcp.call", params)
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        Ok(match answer {
            Ok(resp) => resp.result.as_ref().map_or_else(
                || error_result("INTERNAL", "empty answer from PixTray"),
                to_result,
            ),
            // A structured tool error from the app (policy, quota, ...).
            Err(pixtray_ipc::Error::Rpc(e)) => error_result(&e.code, &e.message),
            Err(e) => error_result(
                "APP_UNREACHABLE",
                &format!("the PixTray app stopped answering: {e}"),
            ),
        }
        .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_list_has_schemas_and_annotations() {
        let tools = tool_list();
        let cap = tools.iter().find(|t| t.name == "capture").expect("capture");
        assert!(cap.output_schema.is_some());
        assert_eq!(
            cap.annotations.as_ref().and_then(|a| a.read_only_hint),
            Some(true)
        );
        let focus = tools
            .iter()
            .find(|t| t.name == "focus_window")
            .expect("focus");
        assert_eq!(
            focus.annotations.as_ref().and_then(|a| a.read_only_hint),
            Some(false)
        );
    }

    #[test]
    fn app_answer_maps_to_mcp_content() {
        let r = to_result(&json!({
            "text": "captured",
            "images": [{"data": "AAAA", "mime": "image/webp"}],
            "links": [{"uri": "file:///C:/x.png", "name": "x.png", "mime": "image/png"}],
            "structured": {"w": 10},
        }));
        assert_eq!(r.is_error, Some(false));
        assert_eq!(r.content.len(), 3);
        assert_eq!(r.structured_content, Some(json!({"w": 10})));
        let e = error_result("MCP_DISABLED", "off");
        assert_eq!(e.is_error, Some(true));
        assert_eq!(
            e.structured_content
                .as_ref()
                .map(|s| s["error"]["code"].clone()),
            Some(json!("MCP_DISABLED"))
        );
    }
}
