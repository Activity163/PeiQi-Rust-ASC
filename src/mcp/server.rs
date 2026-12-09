use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::Value;

use super::focus;
use super::overview;
use super::schema;

/// Hints the arguments that change a call's side effects, so annotations can be
/// computed per request instead of being fixed per tool.
const OUTPUT_ARG: &str = "output";
const LIST_TOOLS: [&str; 4] = ["listclass", "listmethod", "liststring", "findrefs"];

pub(super) struct Server {
    tools: Vec<Tool>,
}

impl Server {
    pub(super) fn new() -> Self {
        Self {
            tools: schema::tools(),
        }
    }
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("rust_ASC", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Stateless Android APK inspector. Start with `overview` or `getmanifest`, then \
                 narrow with `listclass` / `findrefs`, then read code with `getclass`. List tools \
                 are paged: each returns `total`, `returned`, `offset`, and `next_offset`, so page \
                 with `offset` instead of asking for everything at once. Paths resolve on the \
                 server filesystem. Passing `output` writes the result to that file; the call then \
                 returns the path and entry count instead of the body.",
            )
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        if request.is_some_and(|request| request.cursor.is_some()) {
            return Err(ErrorData::invalid_params(
                "tool list has no continuation cursor",
                None,
            ));
        }
        Ok(ListToolsResult::with_all_items(self.tools.clone()))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tools.iter().find(|tool| tool.name == name).cloned()
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if self.get_tool(&request.name).is_none() {
            return Err(ErrorData::invalid_params(
                format!("unknown tool: {}", request.name),
                None,
            ));
        }
        let args = Value::Object(request.arguments.unwrap_or_default());
        let name = request.name.clone();

        let result = tokio::task::spawn_blocking(move || dispatch(&name, args)).await;
        let result = match result {
            Ok(Ok(text)) => CallToolResult::success(vec![ContentBlock::text(text)]),
            Ok(Err(error)) => CallToolResult::error(vec![ContentBlock::text(error)]),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "CLI task failed: {error}"
            ))]),
        };
        Ok(result.into())
    }
}

/// Route one tool call. `overview` is computed in-process from the CLI outputs;
/// everything else forwards to the CLI after taking a page of the result.
fn dispatch(name: &str, args: Value) -> Result<String, String> {
    if name == "overview" {
        return overview::run(args);
    }

    // `getclass` and `getmanifest` return a single document, so they are not
    // paged: they either come back inline or spill to `output`.
    if name == "getclass" || name == "getmanifest" {
        let output = args
            .get(OUTPUT_ARG)
            .and_then(Value::as_str)
            .map(str::to_owned);
        let focus = args
            .get("focus")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        let query = schema::Query::parse(name, args)?.without_output();
        let stdout = schema::execute(query.into_args())?;

        // Focus is applied before writing so an `output` file holds exactly
        // what the response would have contained.
        let (body, focused) = match focus {
            Some(needle) => {
                let focused = focus::apply(&stdout, &needle);
                (focused.text.clone(), Some(focused))
            }
            None => (stdout, None),
        };

        if let Some(path) = output {
            schema::write_text(&path, &body)?;
            let mut report = format!("written: {path}\nbytes: {}\n", body.len());
            if let Some(focused) = &focused {
                report.push_str(&format!(
                    "matched_methods: {}\ndropped_methods: {}\n",
                    focused.matched_methods, focused.dropped_methods
                ));
            }
            return Ok(report);
        }
        return Ok(body);
    }

    debug_assert!(LIST_TOOLS.contains(&name));
    let limit = args.get("limit").and_then(Value::as_u64).map(|v| v as usize);
    let offset = args.get("offset").and_then(Value::as_u64).map(|v| v as usize);
    let output = args
        .get(OUTPUT_ARG)
        .and_then(Value::as_str)
        .map(str::to_owned);

    // Always collect the body: the MCP layer decides between paging, spilling,
    // and writing to a caller-supplied path, and each needs the full text.
    let query = schema::Query::parse(name, args)?.without_output();
    let query_args = query.into_args();
    // Fingerprint before executing so a spill file name reflects the query.
    let query_fingerprint = fingerprint(&query_args);
    let stdout = schema::execute(query_args)?;

    // Full-result modes first: an explicit `output` always writes everything.
    if let Some(path) = output {
        schema::write_text(&path, &stdout)?;
        return Ok(format!(
            "written: {path}\ntotal: {}\nbytes: {}\n",
            stdout.lines().count(),
            stdout.len()
        ));
    }

    let page = schema::paginate(&stdout, limit, offset);

    // A single page can still be enormous when individual entries are long
    // (deep string literals), so spill in that case too.
    if schema::should_spill(&page) {
        let path = spill_path(&name, &query_fingerprint);
        schema::write_text(&path, &stdout)?;
        return Ok(format!(
            "total: {}\nwritten: {path}\nbytes: {}\nnote: the result was larger than the inline \
             limit, so the full listing was written to the path above. Read that file, or narrow \
             the query with `filter` / `class_name`.\n",
            stdout.lines().count(),
            stdout.len()
        ));
    }

    Ok(page)
}

/// Stable fingerprint of the arguments that determine a listing's content.
///
/// Spill files are keyed by this so two concurrent calls to the same tool with
/// different queries do not overwrite each other. `DefaultHasher` is not
/// guaranteed stable across Rust releases, but the name only needs to be unique
/// within one process lifetime, which is all a temp file requires.
fn fingerprint(args: &[std::ffi::OsString]) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for arg in args {
        arg.hash(&mut hasher);
    }
    format!("{:016x}", hasher.finish())
}

/// Deterministic spill location for one tool and query.
fn spill_path(tool: &str, fingerprint: &str) -> String {
    let dir = std::env::temp_dir().join("rust_ASC");
    dir.join(format!("{tool}-{fingerprint}.txt"))
        .display()
        .to_string()
}
