//! Method-level filtering for `getclass`.
//!
//! A single class can decompile to tens of kilobytes, most of which is
//! irrelevant to the question at hand. `focus` keeps the class header and any
//! method whose body mentions the requested symbol, so an agent can ask
//! "where is this string used in this class" and get a page-sized answer.
//!
//! The filter runs on the rendered pseudocode rather than the IR. That is
//! deliberate: it must work for any symbol the caller happens to search for
//! (a URL fragment, a field name, a method name) without teaching the
//! decompiler about search, and it cannot change what the decompiler emits.

/// Result of applying a focus filter, including how much was dropped so the
/// caller can tell a narrow match from a broken query.
pub(crate) struct Focused {
    pub text: String,
    pub matched_methods: usize,
    pub dropped_methods: usize,
}

/// Keep the class header plus methods whose bodies contain `needle`.
///
/// `needle` is matched case-sensitively as a plain substring, which is what a
/// caller copying a literal out of `findrefs` expects. Matching is evaluated
/// per method body, not per file, so a hit in one method does not pull in
/// unrelated code.
pub(crate) fn apply(source: &str, needle: &str) -> Focused {
    if needle.is_empty() {
        return Focused {
            text: source.to_owned(),
            matched_methods: 0,
            dropped_methods: 0,
        };
    }

    let lines: Vec<&str> = source.lines().collect();
    let mut head_end = 0;
    let mut matched: Vec<(usize, usize)> = Vec::new();
    let mut dropped = 0usize;
    let mut i = 0;

    while i < lines.len() {
        let Some(end) = method_end(&lines, i) else {
            i += 1;
            continue;
        };
        // Annotations sit on the lines directly above the header at the same
        // indent, so extend the block upward to keep them with their method.
        let start = annotation_start(&lines, i);
        // Everything before the first method is the file header: package,
        // imports, class declaration, and field declarations.
        if matched.is_empty() && dropped == 0 && head_end == 0 {
            head_end = start;
        }
        let body = lines[start..=end].join("\n");
        if body.contains(needle) {
            matched.push((start, end));
        } else {
            dropped += 1;
        }
        i = end + 1;
    }

    if matched.is_empty() {
        return Focused {
            text: format!(
                "no method in this class mentions {needle:?}\n\
                 hint: the symbol may live in another class. use findrefs to locate it first.\n"
            ),
            matched_methods: 0,
            dropped_methods: dropped,
        };
    }

    // Fields are part of the header and are always kept: they are cheap and
    // usually the context needed to read the matching method. Trailing blank
    // lines are dropped so the first method follows the header immediately.
    let header_end = lines[..head_end]
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map_or(0, |index| index + 1);
    let mut out = String::new();
    out.push_str(&format!(
        "focus: {needle}\nmatched_methods: {}\ndropped_methods: {dropped}\n---\n",
        matched.len()
    ));
    for line in &lines[..header_end] {
        out.push_str(line);
        out.push('\n');
    }
    for (start, end) in &matched {
        for line in &lines[*start..=*end] {
            out.push_str(line);
            out.push('\n');
        }
        out.push('\n');
    }

    Focused {
        text: out,
        matched_methods: matched.len(),
        dropped_methods: dropped,
    }
}

/// Walk upward over the annotation lines that belong to the method at `header`,
/// returning the index of the first line of the block.
///
/// Stops at a blank line, at anything that is not an annotation, or at the
/// class body opening, so it never absorbs the previous method's closing brace.
fn annotation_start(lines: &[&str], header: usize) -> usize {
    let mut start = header;
    while start > 0 {
        let previous = lines[start - 1].trim();
        if previous.starts_with('@') {
            start -= 1;
        } else {
            break;
        }
    }
    start
}

/// Detect a method declaration starting at `start` and return the index of its
/// closing brace, or `None` when the line is not a method header.
///
/// The decompiler emits methods at one indent level with the opening brace on
/// the next line and a closing brace at the same indent, so brace counting is
/// reliable for its output specifically. This is not a general Java parser and
/// does not try to be one.
fn method_end(lines: &[&str], start: usize) -> Option<usize> {
    let header = lines[start];
    if !header.starts_with("    ") || header.starts_with("        ") {
        return None;
    }
    let trimmed = header.trim();
    // Annotations are emitted at the same indent as the method they precede and
    // can end with `)` themselves (`@Signature(value={...})`), so they must be
    // rejected before the suffix test or the real header is skipped.
    if trimmed.starts_with('@') {
        return None;
    }
    // A declaration ends with `)` (no trailing brace on the same line), and
    // carries a modifier or a return type. Field lines end with `;`.
    if !trimmed.ends_with(')') || trimmed.starts_with("if ") || trimmed.starts_with("for ") {
        return None;
    }
    if !trimmed.contains('(') {
        return None;
    }
    // The following non-empty line must open the body.
    let mut j = start + 1;
    while j < lines.len() && lines[j].trim().is_empty() {
        j += 1;
    }
    if j >= lines.len() || lines[j].trim() != "{" {
        return None;
    }

    let mut depth = 0i32;
    let mut k = j;
    while k < lines.len() {
        for ch in lines[k].chars() {
            match ch {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
        }
        if depth == 0 {
            return Some(k);
        }
        k += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::apply;

    /// Shape emitted by the decompiler: two space package line, class line, four
    /// space fields, then methods at four spaces with the brace on its own line.
    const CLASS: &str = "\
package a.b;
 class C {
    private int count;
    static final String TAG = \"c\";

    public C()
    {
        return;
    }

    public void alpha(String p1)
    {
        this.log(TAG);
    }

    public void beta(String p1)
    {
        this.count = p1.length();
    }
}
";

    #[test]
    fn keeps_only_matching_method_and_the_header() {
        let focused = apply(CLASS, "count");
        assert_eq!(focused.matched_methods, 1);
        assert_eq!(focused.dropped_methods, 2);
        // Header and fields survive so the kept method is readable.
        assert!(focused.text.contains("class C {"));
        assert!(focused.text.contains("private int count;"));
        assert!(focused.text.contains("void beta"));
        // The unrelated method is gone.
        assert!(!focused.text.contains("void alpha"));
    }

    #[test]
    fn annotations_do_not_swallow_the_method_below_them() {
        // `@Signature(...)` ends with `)` and sits at the same indent, which used
        // to be mistaken for a method header and hid `findViewById` entirely.
        let source = "\
 class C {
    @Signature(value={\"<T:\"})
    public android.view.View findViewById(int p2)
    {
        return this.mWindow.findViewById(p2);
    }

    public void other()
    {
        return;
    }
}
";
        let focused = apply(source, "findViewById");
        assert_eq!(focused.matched_methods, 1);
        assert_eq!(focused.dropped_methods, 1);
        assert!(focused.text.contains("@Signature"));
        assert!(focused.text.contains("public android.view.View findViewById"));
    }

    #[test]
    fn reports_no_match_with_a_hint_instead_of_an_empty_page() {
        let focused = apply(CLASS, "nowhere");
        assert_eq!(focused.matched_methods, 0);
        assert_eq!(focused.dropped_methods, 3);
        assert!(focused.text.contains("findrefs"));
    }

    #[test]
    fn empty_needle_is_a_no_op() {
        let focused = apply(CLASS, "");
        assert_eq!(focused.text.trim_end(), CLASS.trim_end());
        assert_eq!(focused.matched_methods, 0);
    }
}
