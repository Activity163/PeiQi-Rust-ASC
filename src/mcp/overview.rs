//! `overview` aggregates several CLI listings into one orientation payload.
//!
//! The point is to replace the four or five round trips an agent would
//! otherwise spend on `getmanifest` + `listclass` + `listmethod` + zip
//! inspection when it only wants to get its bearings in a new APK.
//! It reuses the CLI output as-is, so nothing here can drift from the
//! command-line behaviour.

use std::ffi::OsString;

use serde::Deserialize;
use serde_json::Value;

use super::packer;
use super::schema;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OverviewArgs {
    apk_path: String,
    thread: Option<usize>,
}

pub(super) fn run(args: Value) -> Result<String, String> {
    let args: OverviewArgs = serde_json::from_value(args)
        .map_err(|error| format!("invalid arguments: {error}"))?;

    let manifest = schema::execute(vec!["getmanifest".into(), args.apk_path.clone().into()])?;
    let mut class_args: Vec<OsString> = vec!["listclass".into()];
    if let Some(thread) = args.thread {
        class_args.push("--thread".into());
        class_args.push(thread.to_string().into());
    }
    class_args.push(args.apk_path.clone().into());
    let classes = schema::execute(class_args)?;

    let class_lines: Vec<&str> = classes.lines().filter(|line| !line.is_empty()).collect();
    let dex_count = count_dex_entries(&args.apk_path);

    let mut out = String::new();
    out.push_str(&format!("package: {}\n", attr(&manifest, "package").unwrap_or("-")));
    out.push_str(&format!(
        "version_name: {}\n",
        attr(&manifest, "android:versionName").unwrap_or("-")
    ));
    out.push_str(&format!(
        "version_code: {}\n",
        attr(&manifest, "android:versionCode").unwrap_or("-")
    ));
    out.push_str(&format!(
        "min_sdk: {}\ntarget_sdk: {}\n",
        attr(&manifest, "android:minSdkVersion").unwrap_or("-"),
        attr(&manifest, "android:targetSdkVersion").unwrap_or("-"),
    ));
    out.push_str(&format!("dex_count: {dex_count}\n"));
    out.push_str(&format!("class_count: {}\n", class_lines.len()));

    out.push_str("\nactivities (dot names as declared in the manifest):\n");
    push_section(&mut out, &manifest, "<activity", "android:name", 40);
    out.push_str("services:\n");
    push_section(&mut out, &manifest, "<service", "android:name", 20);
    out.push_str("receivers:\n");
    push_section(&mut out, &manifest, "<receiver", "android:name", 20);
    out.push_str("providers:\n");
    push_section(&mut out, &manifest, "<provider", "android:name", 20);

    out.push_str("\npermissions:\n");
    for name in collect_attr(&manifest, "<uses-permission", "android:name") {
        out.push_str(&format!("  {name}\n"));
    }

    // One archive scan serves both the inventory and packer detection.
    let libs = native_libs(&args.apk_path);
    out.push_str("\nnative_libs:\n");
    for name in &libs {
        out.push_str(&format!("  {name}\n"));
    }

    out.push_str("\npackage_prefixes (top subpackages, class counts):\n");
    for (prefix, count) in top_packages(&class_lines, 12) {
        out.push_str(&format!("  {count:>5}  {prefix}\n"));
    }

    // A packed APK otherwise looks like a small, healthy app. Say so here,
    // before the caller spends round trips on classes that cannot be read.
    //
    // Both a signature and a structural confirmation are required: an SDK that
    // happens to share a packer's package name must not condemn a readable app.
    if let Some(detected) = packer::detect(&class_lines, &libs) {
        let components = manifest_components(&manifest);
        let missing = packer::missing_component_share(&components, &class_lines);
        if packer::code_is_hidden(&class_lines, missing) {
            out.push_str(&packer::warning(&detected, class_lines.len(), missing));
        }
    }

    Ok(out)
}

/// Every component the manifest declares, as dot names.
///
/// These are what the app claims to ship. Comparing them against the DEX is
/// the packer signal that works without knowing the packer.
fn manifest_components(manifest: &str) -> Vec<String> {
    let mut out = Vec::new();
    for tag in ["<activity", "<service", "<receiver", "<provider"] {
        out.extend(collect_attr(manifest, tag, "android:name"));
    }
    out
}

/// Count `classes*.dex` entries by scanning the archive for their names.
///
/// Counting `dex\n` magic in the raw bytes does not work: DEX entries are
/// usually deflated, so the magic only exists after decompression. A
/// multidex app with 9 DEX files would report 1 that way.
fn count_dex_entries(apk_path: &str) -> usize {
    match std::fs::read(apk_path) {
        Ok(bytes) => count_dex_names(&bytes),
        Err(_) => 0,
    }
}

/// The name scan behind `count_dex_entries`, split out so it can be tested
/// without an APK on disk.
fn count_dex_names(bytes: &[u8]) -> usize {
    let mut names: Vec<&str> = Vec::new();
    let mut i = 0;
    while i + 8 <= bytes.len() {
        if !bytes[i..].starts_with(b"classes") {
            i += 1;
            continue;
        }
        let end = bytes[i..]
            .iter()
            .position(|&byte| !is_path_byte(byte))
            .map_or(bytes.len(), |offset| i + offset);
        if let Ok(name) = std::str::from_utf8(&bytes[i..end]) {
            // `classes.dex`, `classes2.dex`, ... but not `classes.foo`.
            if name.ends_with(".dex") && !names.contains(&name) {
                names.push(name);
            }
        }
        i = end.max(i + 1);
    }
    names.len()
}

/// Pull `key="value"` out of a manifest fragment.
fn attr<'a>(manifest: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("{key}=\"");
    let start = manifest.find(&pat)? + pat.len();
    let rest = &manifest[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// Every value of `key` inside `<tag ...>` occurrences.
fn collect_attr(manifest: &str, tag: &str, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = manifest;
    while let Some(pos) = rest.find(tag) {
        let after = &rest[pos..];
        // Only inspect the opening tag itself, not the whole remaining document.
        let stop = after.find('>').map_or(after.len(), |i| i + 1);
        if let Some(value) = attr(&after[..stop], key) {
            if !out.iter().any(|existing| existing == value) {
                out.push(value.to_owned());
            }
        }
        rest = &after[stop..];
    }
    out
}

fn push_section(out: &mut String, manifest: &str, tag: &str, key: &str, cap: usize) {
    let names = collect_attr(manifest, tag, key);
    if names.is_empty() {
        out.push_str("  (none)\n");
        return;
    }
    for name in names.iter().take(cap) {
        out.push_str(&format!("  {name}\n"));
    }
    if names.len() > cap {
        out.push_str(&format!("  ... {} more\n", names.len() - cap));
    }
}

/// List `lib/<abi>/*.so` names by scanning the archive for path-like strings.
/// This avoids a full unzip, which matters for multi-hundred-MB APKs.
///
/// The filename in a ZIP central directory is not NUL terminated: it is
/// followed by a fixed-size extra field and a comment, so scanning to NUL runs
/// past the name and never matches `.so`. Bounding by "characters a path can
/// contain" instead lands exactly on the end of the entry name.
fn native_libs(apk_path: &str) -> Vec<String> {
    let Ok(bytes) = std::fs::read(apk_path) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        if &bytes[i..i + 4] == b"lib/" {
            let end = bytes[i..]
                .iter()
                .position(|&b| !is_path_byte(b))
                .map_or(bytes.len(), |offset| i + offset);
            if let Ok(name) = std::str::from_utf8(&bytes[i..end]) {
                if name.ends_with(".so") {
                    let normalized = normalize_lib(name);
                    if !out.iter().any(|existing| existing == &normalized) {
                        out.push(normalized);
                    }
                }
            }
            i = end.max(i + 1);
        } else {
            i += 1;
        }
    }
    out.sort();
    out
}

/// Bytes that can appear inside a ZIP entry path. Anything else ends the name:
/// the central directory header that follows starts with control bytes.
fn is_path_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'_' | b'-' | b'+' | b'~')
}

/// `lib/arm64-v8a/libfoo.so` -> `libfoo.so (arm64-v8a)`.
fn normalize_lib(path: &str) -> String {
    let mut parts = path.split('/');
    let _lib = parts.next();
    let abi = parts.next().unwrap_or("?");
    let file = parts.next().unwrap_or(path);
    format!("{file} ({abi})")
}

/// Collapse the class list into package counts so the caller sees the shape of
/// the app (obfuscated `a/a/a` buckets vs meaningful package names) at a glance.
fn top_packages(classes: &[&str], cap: usize) -> Vec<(String, usize)> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for descriptor in classes {
        let Some(prefix) = package_prefix(descriptor) else {
            continue;
        };
        match counts.iter_mut().find(|(name, _)| name == &prefix) {
            Some((_, count)) => *count += 1,
            None => counts.push((prefix, 1)),
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    counts.truncate(cap);
    counts
}

/// `Lcom/foo/bar/Baz;` -> `com.foo.bar`, keeping the first two segments plus
/// one, which is where Android apps usually separate features.
fn package_prefix(descriptor: &str) -> Option<String> {
    let body = descriptor.strip_prefix('L')?.strip_suffix(';')?;
    let segments: Vec<&str> = body.split('/').collect();
    if segments.len() < 2 {
        return None;
    }
    let take = segments.len().min(3) - 1;
    Some(segments[..take].join("."))
}

#[cfg(test)]
mod tests {
    use super::count_dex_names;

    /// A ZIP central directory stores entry names back to back, separated by
    /// header bytes that are not path characters. Reproduce that shape: names
    /// appear once in the local header area and once in the central directory,
    /// and the count must not double.
    fn archive(names: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for name in names {
            out.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&[0x14, 0x00]);
        }
        // Central directory repeats the names, as a real ZIP does.
        for name in names {
            out.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&[0x14, 0x00]);
        }
        out
    }

    #[test]
    fn counts_every_multidex_entry_once() {
        let names = [
            "classes.dex",
            "classes2.dex",
            "classes3.dex",
            "classes4.dex",
            "classes5.dex",
            "classes6.dex",
            "classes7.dex",
            "classes8.dex",
            "classes9.dex",
        ];
        assert_eq!(count_dex_names(&archive(&names)), 9);
    }

    #[test]
    fn ignores_unrelated_dex_like_names() {
        let bytes = archive(&["classes.dex", "assets/classes.dex.bak", "res/xml/classes.xml"]);
        assert_eq!(count_dex_names(&bytes), 1);
    }

    #[test]
    fn single_dex_archive_counts_one() {
        assert_eq!(count_dex_names(&archive(&["classes.dex"])), 1);
    }

    #[test]
    fn archive_without_dex_counts_zero() {
        assert_eq!(count_dex_names(&archive(&["AndroidManifest.xml", "res/a.png"])), 0);
    }
}
