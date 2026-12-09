use std::ffi::OsString;
use std::fs;
use std::io;
use std::process::Command;

use rmcp::model::{Tool, ToolAnnotations};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

/// Results larger than this many bytes are written to a file and summarised
/// instead of being returned inline, so one call cannot exhaust the context
/// window of the agent that invoked it.
const INLINE_BYTE_LIMIT: usize = 96 * 1024;

/// Default page size for list-style tools. A page is small enough to stay
/// readable while still being useful in one round trip.
const DEFAULT_LIMIT: usize = 200;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GetClass {
    /// Path to the APK to analyze.
    apk_path: String,
    /// Dotted class name or Dalvik descriptor.
    class_name: String,
    /// Positive worker count. Defaults to available CPU count.
    thread: Option<usize>,
    /// Optional source output file. Existing files are overwritten. Content is also returned.
    output: Option<String>,
    /// Case sensitive substring. Keeps only methods whose body contains it; the header and fields stay.
    #[allow(dead_code)] // read from raw JSON in server::dispatch
    focus: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListClass {
    /// Path to the APK to analyze.
    apk_path: String,
    /// Optional case sensitive class or package prefix.
    prefix: Option<String>,
    /// Positive worker count. Defaults to available CPU count.
    thread: Option<usize>,
    /// Optional class list output file. When set, stdout is empty. Existing files are overwritten.
    output: Option<String>,
    /// Maximum entries to return. Defaults to 200. Use with offset to page.
    #[allow(dead_code)] // read from raw JSON in server::dispatch
    limit: Option<usize>,
    /// Number of entries to skip before returning results. Defaults to 0.
    #[allow(dead_code)] // read from raw JSON in server::dispatch
    offset: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListMethod {
    /// Path to the APK to analyze.
    apk_path: String,
    /// Only list methods defined by this class. Accepts a dotted name or Dalvik descriptor.
    class_name: Option<String>,
    /// Optional case insensitive substring filter over method names.
    filter: Option<String>,
    /// Positive worker count. Defaults to available CPU count.
    thread: Option<usize>,
    /// Optional method list output file. When set, stdout is empty. Existing files are overwritten.
    output: Option<String>,
    /// Maximum entries to return. Defaults to 200. Use with offset to page.
    #[allow(dead_code)] // read from raw JSON in server::dispatch
    limit: Option<usize>,
    /// Number of entries to skip before returning results. Defaults to 0.
    #[allow(dead_code)] // read from raw JSON in server::dispatch
    offset: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListString {
    /// Path to the APK to analyze.
    apk_path: String,
    /// Optional case insensitive substring filter over string values.
    filter: Option<String>,
    /// Positive worker count. Defaults to available CPU count.
    thread: Option<usize>,
    /// Optional string list output file. When set, stdout is empty. Existing files are overwritten.
    output: Option<String>,
    /// Maximum entries to return. Defaults to 200. Use with offset to page.
    #[allow(dead_code)] // read from raw JSON in server::dispatch
    limit: Option<usize>,
    /// Number of entries to skip before returning results. Defaults to 0.
    #[allow(dead_code)] // read from raw JSON in server::dispatch
    offset: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GetManifest {
    /// Path to the APK to analyze.
    apk_path: String,
    /// Optional XML output file. Existing files are overwritten. Content is also returned.
    output: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FindRefs {
    /// Path to the APK to analyze.
    apk_path: String,
    /// Reference target and match mode.
    query: RefQuery,
    /// Positive worker count. Defaults to available CPU count.
    thread: Option<usize>,
    /// Optional reference output file. Existing files are overwritten. Content is also returned.
    output: Option<String>,
    /// Maximum entries to return. Defaults to 200. Use with offset to page.
    #[allow(dead_code)] // read from raw JSON in server::dispatch
    limit: Option<usize>,
    /// Number of entries to skip before returning results. Defaults to 0.
    #[allow(dead_code)] // read from raw JSON in server::dispatch
    offset: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum RefQuery {
    /// Find string constant references.
    String {
        /// Case sensitive string constant substring.
        value: String,
    },
    /// Find type references.
    Type {
        /// Case sensitive Dalvik type descriptor substring.
        value: String,
    },
    /// Find method call references.
    Method {
        /// Case sensitive method name substring. Supply name, class_name, or both.
        name: Option<String>,
        /// Dotted name or Dalvik descriptor of the declaring class.
        class_name: Option<String>,
        /// Match class_name as a case sensitive descriptor substring.
        #[serde(default)]
        fuzzy_class: bool,
    },
    /// Find field access references.
    Field {
        /// Case sensitive field name substring. Supply name, class_name, or both.
        name: Option<String>,
        /// Dotted name or Dalvik descriptor of the declaring class.
        class_name: Option<String>,
        /// Match class_name as a case sensitive descriptor substring.
        #[serde(default)]
        fuzzy_class: bool,
    },
    /// Find classes that directly extend the given class.
    Extends {
        /// Dotted name or Dalvik descriptor of the superclass.
        value: String,
    },
    /// Find classes that implement the given interface.
    Impl {
        /// Dotted name or Dalvik descriptor of the interface.
        value: String,
    },
}

/// Shape used only to generate the `overview` input schema. The call itself is
/// implemented in `mcp::overview`, which re-parses the same JSON, so these
/// fields are intentionally not read here.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)] // schema-only; overview::run parses the same shape
struct Overview {
    /// Path to the APK to analyze.
    apk_path: String,
    /// Positive worker count. Defaults to available CPU count.
    thread: Option<usize>,
}

fn read_only_tool<I: JsonSchema + 'static>(name: &'static str, description: &'static str) -> Tool {
    Tool::new(name, description, serde_json::Map::new())
        .with_input_schema::<I>()
        .with_annotations(
            ToolAnnotations::new()
                .read_only(true)
                .destructive(false)
                .idempotent(true)
                .open_world(false),
        )
}

pub(super) fn tools() -> Vec<Tool> {
    vec![
        read_only_tool::<GetClass>(
            "getclass",
            "Decompile one APK class. Pass `focus` to keep only methods whose body mentions that string.",
        ),
        read_only_tool::<ListClass>(
            "listclass",
            "List class descriptors from every DEX in an APK. Paged: returns at most `limit` \
             entries (default 200) plus the total count, so you can page with `offset`.",
        ),
        read_only_tool::<ListMethod>(
            "listmethod",
            "List defined method descriptors from every DEX in an APK. Paged: returns at most \
             `limit` entries (default 200) plus the total count. Filter with `class_name` or \
             `filter` to narrow results before paging.",
        ),
        read_only_tool::<ListString>(
            "liststring",
            "List string pool values from every DEX in an APK. Paged: returns at most `limit` \
             entries (default 200) plus the total count. Use `filter` to search for URLs, keys, \
             or other literals.",
        ),
        read_only_tool::<GetManifest>(
            "getmanifest",
            "Decode AndroidManifest.xml to formatted XML. Use this first to learn the package \
             name, activities, permissions, and exported components.",
        ),
        read_only_tool::<FindRefs>(
            "findrefs",
            "Find classes or methods by cross-reference. Kinds: `string` (who uses a literal), \
             `type` (who references a type), `method`/`field` (who calls/accesses a member), \
             `extends`/`impl` (subclasses/implementors). Paged: at most `limit` entries (default \
             200) plus the total count.",
        ),
        read_only_tool::<Overview>(
            "overview",
            "Summarise an APK in one call: package name, version, activities, services, \
             receivers, providers, permissions, DEX count, class count, and native libraries. \
             Prefer this over several list calls to get oriented quickly.",
        ),
    ]
}

pub(super) struct Query {
    args: Vec<OsString>,
}

impl Query {
    pub(super) fn parse(name: &str, args: Value) -> Result<Self, String> {
        let args = match name {
            "getclass" => getclass(serde_json::from_value(args).map_err(invalid_args)?),
            "listclass" => listclass(serde_json::from_value(args).map_err(invalid_args)?),
            "listmethod" => listmethod(serde_json::from_value(args).map_err(invalid_args)?),
            "liststring" => liststring(serde_json::from_value(args).map_err(invalid_args)?),
            "getmanifest" => getmanifest(serde_json::from_value(args).map_err(invalid_args)?),
            "findrefs" => findrefs(serde_json::from_value(args).map_err(invalid_args)?),
            "overview" => return Err("overview is handled by the MCP layer, not the CLI".to_owned()),
            _ => return Err("unknown tool".to_owned()),
        };
        Ok(Self { args })
    }

    /// Drop the CLI `-o <path>` pair, leaving stdout as the only result sink.
    ///
    /// The MCP layer always wants the body back so it can page it or count it
    /// before deciding where to put it. Letting the CLI write directly would
    /// return an empty stdout and make the response impossible to summarise.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn without_output(mut self) -> Self {
        if let Some(pos) = self.args.iter().position(|arg| arg == "-o") {
            if pos + 1 < self.args.len() {
                self.args.drain(pos..=pos + 1);
            }
        }
        self
    }

    pub(super) fn into_args(self) -> Vec<OsString> {
        self.args
    }
}

fn invalid_args(error: serde_json::Error) -> String {
    format!("invalid arguments: {error}")
}

fn push_thread(args: &mut Vec<OsString>, thread: Option<usize>) {
    if let Some(thread) = thread {
        args.push("--thread".into());
        args.push(thread.to_string().into());
    }
}

fn getclass(input: GetClass) -> Vec<OsString> {
    let mut args = vec!["getclass".into()];
    push_thread(&mut args, input.thread);
    args.push(input.apk_path.into());
    args.push(input.class_name.into());
    push_output(&mut args, input.output);
    args
}

fn listclass(input: ListClass) -> Vec<OsString> {
    let mut args = vec!["listclass".into()];
    push_thread(&mut args, input.thread);
    if let Some(prefix) = input.prefix {
        args.push("--prefix".into());
        args.push(prefix.into());
    }
    args.push(input.apk_path.into());
    push_output(&mut args, input.output);
    args
}

fn listmethod(input: ListMethod) -> Vec<OsString> {
    let mut args = vec!["listmethod".into()];
    push_thread(&mut args, input.thread);
    if let Some(class) = input.class_name {
        args.push(format!("--class={class}").into());
    }
    if let Some(filter) = input.filter {
        args.push(format!("--filter={filter}").into());
    }
    push_output(&mut args, input.output);
    args.push("--".into());
    args.push(input.apk_path.into());
    args
}

fn liststring(input: ListString) -> Vec<OsString> {
    let mut args = vec!["liststring".into()];
    push_thread(&mut args, input.thread);
    if let Some(filter) = input.filter {
        args.push(format!("--filter={filter}").into());
    }
    push_output(&mut args, input.output);
    args.push("--".into());
    args.push(input.apk_path.into());
    args
}

fn getmanifest(input: GetManifest) -> Vec<OsString> {
    let mut args = vec!["getmanifest".into(), input.apk_path.into()];
    push_output(&mut args, input.output);
    args
}

fn findrefs(input: FindRefs) -> Vec<OsString> {
    let mut args = vec!["findrefs".into()];
    push_thread(&mut args, input.thread);
    args.push(input.apk_path.into());
    match input.query {
        RefQuery::String { value } => {
            args.push("string".into());
            args.push(value.into());
        }
        RefQuery::Type { value } => {
            args.push("type".into());
            args.push(value.into());
        }
        RefQuery::Extends { value } => {
            args.push("extends".into());
            args.push(value.into());
        }
        RefQuery::Impl { value } => {
            args.push("impl".into());
            args.push(value.into());
        }
        RefQuery::Method {
            name,
            class_name,
            fuzzy_class,
        } => push_member(&mut args, "method", name, class_name, fuzzy_class),
        RefQuery::Field {
            name,
            class_name,
            fuzzy_class,
        } => push_member(&mut args, "field", name, class_name, fuzzy_class),
    }
    push_output(&mut args, input.output);
    args
}

fn push_output(args: &mut Vec<OsString>, output: Option<String>) {
    if let Some(output) = output {
        args.push("-o".into());
        args.push(output.into());
    }
}

fn push_member(
    args: &mut Vec<OsString>,
    kind: &str,
    name: Option<String>,
    class_name: Option<String>,
    fuzzy_class: bool,
) {
    args.push(kind.into());
    if let Some(name) = name {
        args.push(name.into());
    }
    if let Some(class_name) = class_name {
        args.push("--class".into());
        args.push(class_name.into());
    }
    if fuzzy_class {
        args.push("--fuzzy-class".into());
    }
}

pub(super) fn execute(args: Vec<OsString>) -> Result<String, String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("cannot resolve rust_ASC executable: {error}"))?;
    let output = Command::new(executable)
        .args(args)
        .output()
        .map_err(|error| format!("cannot start rust_ASC CLI: {error}"))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }

    let stderr = String::from_utf8_lossy(&output.stderr);
    let message = stderr.trim();
    if message.is_empty() {
        Err(format!("rust_ASC CLI exited with {}", output.status))
    } else {
        Err(message.to_owned())
    }
}

// ---------------------------------------------------------------------------
// Result shaping
// ---------------------------------------------------------------------------

/// Page a newline-delimited CLI listing. The CLI always computes the full
/// result, so the total is exact rather than an estimate.
pub(super) fn paginate(stdout: &str, limit: Option<usize>, offset: Option<usize>) -> String {
    let limit = limit.unwrap_or(DEFAULT_LIMIT).max(1);
    let offset = offset.unwrap_or(0);
    let lines: Vec<&str> = stdout.lines().collect();
    let total = lines.len();
    let start = offset.min(total);
    let end = (start + limit).min(total);
    let page = &lines[start..end];
    let truncated = end < total;

    let mut out = format!(
        "total: {total}\nreturned: {}\noffset: {start}\ntruncated: {truncated}\n",
        page.len()
    );
    if truncated {
        out.push_str(&format!(
            "next_offset: {end}\nhint: call again with offset={end} to continue\n"
        ));
    }
    out.push_str("---\n");
    let mut escaped = 0usize;
    for line in page {
        let printable = escape_controls(line);
        if printable.len() != line.len() {
            escaped += 1;
        }
        out.push_str(&printable);
        out.push('\n');
    }
    // Say so explicitly: an agent that sees `\x02` should know it is looking at
    // an escaped binary string rather than a corrupted response.
    if escaped > 0 {
        out.push_str(&format!(
            "note: {escaped} entries contained non-printable bytes, shown as \\xNN escapes. \
             The raw bytes are unchanged in the full listing.\n"
        ));
    }
    out
}

/// Render control characters as `\xNN` so a DEX string pool stays readable.
///
/// A large share of real string pools are binary: protobuf buffers, packed
/// integers, obfuscated blobs. Returned raw they are mostly unreadable and
/// waste context, since a single such entry is 60 percent control bytes.
/// Escaping keeps the bytes recoverable while making the shape visible.
fn escape_controls(line: &str) -> String {
    if !line.bytes().any(|byte| byte < 0x20 || byte == 0x7f) {
        return line.to_owned();
    }
    let mut out = String::with_capacity(line.len() + 8);
    for character in line.chars() {
        if (character as u32) < 0x20 || character as u32 == 0x7f {
            out.push_str(&format!("\\x{:02x}", character as u32));
        } else {
            out.push(character);
        }
    }
    out
}

/// Decide whether a listing must be spilled to disk instead of returned inline.
pub(super) fn should_spill(text: &str) -> bool {
    text.len() > INLINE_BYTE_LIMIT
}

/// Write `text` to `path`, creating parent directories when needed.
pub(super) fn write_text(path: &str, text: &str) -> Result<(), String> {
    if let Some(parent) = std::path::Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|error| io_message(parent.display(), &error))?;
        }
    }
    fs::write(path, text).map_err(|error| io_message(path.to_owned(), &error))
}

fn io_message(target: impl std::fmt::Display, error: &io::Error) -> String {
    format!("cannot write {target}: {error}")
}

#[cfg(test)]
mod tests {
    use super::{escape_controls, paginate};

    #[test]
    fn plain_lines_are_untouched() {
        assert_eq!(escape_controls("Handling gzip response."), "Handling gzip response.");
        assert_eq!(escape_controls("Lcom/example/Foo;"), "Lcom/example/Foo;");
    }

    #[test]
    fn control_bytes_become_readable_escapes() {
        assert_eq!(escape_controls("\u{2}\u{18}\u{2}"), "\\x02\\x18\\x02");
        assert_eq!(escape_controls("a\u{0}b"), "a\\x00b");
        assert_eq!(escape_controls("\u{7f}"), "\\x7f");
    }

    #[test]
    fn non_ascii_text_is_preserved() {
        assert_eq!(escape_controls("中文内容"), "中文内容");
    }

    #[test]
    fn paginate_escapes_binary_entries_and_says_so() {
        let listing = "a\u{2}b\nnormal line\nc\u{3}d\n";
        let page = paginate(listing, Some(10), Some(0));
        assert!(page.contains("\\x02"), "control bytes should be escaped: {page}");
        assert!(page.contains("normal line"));
        assert!(
            page.contains("2 entries contained non-printable bytes"),
            "the reader must be told the output was escaped: {page}"
        );
    }

    #[test]
    fn paginate_stays_quiet_when_nothing_was_escaped() {
        let page = paginate("one\ntwo\n", Some(10), Some(0));
        assert!(!page.contains("non-printable"));
    }
}
