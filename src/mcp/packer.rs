//! Detect whether an APK's real code is hidden behind an application packer.
//!
//! A hardened APK keeps a tiny stub DEX that only knows how to unpack the real
//! (encrypted) code at runtime. Statically it looks like a complete, healthy
//! app: valid manifest, a `classes.dex`, a few dozen classes. That is the
//! dangerous part — every listing tool returns plausible-looking output for
//! code that does not actually exist, and an agent with no warning will spend
//! round trips asking for classes that can never be decompiled.
//!
//! The detector is deliberately conservative: it reports a packer only when a
//! signal is unambiguous, and it reports the evidence so the caller can judge.
//! Confirming wrongly is worse than staying quiet, because it teaches the agent
//! to distrust a perfectly good result.

/// A packer whose presence is certain enough to warn about.
pub(crate) struct Detected {
    /// Human readable packer name, e.g. "NetEase Yidun (dexshell)".
    pub name: &'static str,
    /// How it was recognised, so the caller can sanity check the conclusion.
    pub evidence: Vec<String>,
}

/// Known packer signatures: (DEX class prefix, reported name).
///
/// Prefixes are matched against the class list. These are the stub packages a
/// packer ships unconditionally, so their presence means the packer is in use.
const CLASS_SIGNATURES: &[(&str, &str)] = &[
    ("com/netease/dexshell", "NetEase Yidun (dexshell)"),
    ("com/netease/nis", "NetEase Yidun (NIS)"),
    ("com/tencent/StubShell", "Tencent Legu"),
    ("com/tencent/bugly/legu", "Tencent Legu"),
    ("com/qihoo/util", "Qihoo 360 Jiagu"),
    ("com/stub/StubApp", "Qihoo 360 Jiagu"),
    ("com/baidu/protect", "Baidu Protect"),
    ("com/ali/mobisecenhance", "Alibaba AliProguard"),
    ("com/taobao/wireless/security", "Alibaba SecurityGuard"),
    ("com/secneo/apkwrapper", "SecNeo"),
    ("com/shell/", "generic shell stub"),
    ("s/h/e/l/l", "Ijiami (aliased)"),
    ("com/ijiami", "Ijiami"),
    ("com/bangcle", "Bangcle"),
    ("com/nqshield", "NQ Shield"),
    ("com/edog", "Edog"),
    ("com/kdp", "KDP"),
    ("com/kehanc", "Kehanc"),
    ("com/vmad", "VMProtect-Android"),
];

/// Native libraries shipped by packers. Unlike class prefixes these can appear
/// in unhardened apps that merely embed an SDK, so they count as supporting
/// evidence rather than proof on their own.
const LIB_SIGNATURES: &[(&str, &str)] = &[
    ("libnenn.so", "NetEase Yidun"),
    ("libmaparmor.so", "NetEase Yidun (map armor)"),
    ("libpanglearmor.so", "ByteDance Pangle armor"),
    ("libjiagu.so", "Qihoo 360 Jiagu"),
    ("libjiagu_art.so", "Qihoo 360 Jiagu"),
    ("libjiagu_x86.so", "Qihoo 360 Jiagu"),
    ("libshella.so", "Bangcle"),
    ("libshellx.so", "Bangcle"),
    ("libsecexe.so", "Bangcle"),
    ("libsecmain.so", "Bangcle"),
    ("libDexHelper.so", "NAGA DexHelper"),
    ("libDexHelper-x86.so", "NAGA DexHelper"),
    ("libmobisec.so", "Alibaba AliProguard"),
    ("libtup.so", "Tencent Legu"),
    ("libexecmain.so", "Tencent Legu"),
    ("libsgmain.so", "Alibaba SecurityGuard"),
    ("libsgsecuritybody.so", "Alibaba SecurityGuard"),
    ("libnesec.so", "NetEase Yidun"),
    ("libapp.so", "generic packer"),
];

/// Class prefixes that are packer runtime, not app code. Used to explain a low
/// class count without accusing a legitimate app of being packed.
const RUNTIME_PREFIXES: &[&str] = &[
    "com/netease/dexshell",
    "com/netease/nis",
    "com/tencent/StubShell",
    "com/qihoo/util",
    "com/stub/",
];

/// Inspect the class list and the native library inventory.
///
/// `classes` are Dalvik descriptors (`Lcom/x/Y;`), `libs` are normalized
/// `libfoo.so (arm64-v8a)` entries from the archive.
pub(crate) fn detect(classes: &[&str], libs: &[String]) -> Option<Detected> {
    let mut evidence = Vec::new();
    let mut name: Option<&'static str> = None;

    // Class prefixes are authoritative: a packer's stub package in the DEX
    // means the app is wrapped, no matter what else is present.
    for (prefix, packer) in CLASS_SIGNATURES {
        let needle = format!("L{prefix}");
        let hits = classes
            .iter()
            .filter(|descriptor| descriptor.starts_with(&needle))
            .count();
        if hits > 0 {
            evidence.push(format!("{hits} stub classes under {prefix}"));
            name.get_or_insert(packer);
        }
    }

    // Libraries corroborate but do not decide on their own.
    for (lib, packer) in LIB_SIGNATURES {
        if libs.iter().any(|entry| entry.starts_with(lib)) {
            evidence.push(format!("native library {lib}"));
            name.get_or_insert(packer);
        }
    }

    name.map(|name| Detected { name, evidence })
}

/// How much of the class list is packer runtime rather than app code, as a
/// percentage. A high share is strong circumstantial evidence even when no
/// signature matched: real apps carry their own code too.
pub(crate) fn runtime_share(classes: &[&str]) -> usize {
    if classes.is_empty() {
        return 0;
    }
    let runtime = classes
        .iter()
        .filter(|descriptor| {
            RUNTIME_PREFIXES.iter().any(|prefix| {
                descriptor.starts_with(&format!("L{prefix}"))
            })
        })
        .count();
    runtime * 100 / classes.len()
}

/// Fraction of manifest-declared components that are absent from the DEX, in
/// percent, or `None` when the manifest declares none.
///
/// This is the strongest packer signal that needs no signature at all: a
/// normal app defines (almost) every component it declares, while a stub DEX
/// defines none of them because they all live in the encrypted payload.
pub(crate) fn missing_component_share(components: &[String], classes: &[&str]) -> Option<usize> {
    if components.is_empty() {
        return None;
    }
    let missing = components
        .iter()
        .filter(|name| {
            let descriptor = format!("L{};", name.replace('.', "/"));
            !classes.contains(&descriptor.as_str())
        })
        .count();
    Some(missing * 100 / components.len())
}

/// Build the warning block appended to `overview`.
///
/// Kept as text rather than a struct so it reads as guidance in the tool output
/// instead of machine fields the model has to interpret.
pub(crate) fn warning(detected: &Detected, class_count: usize, missing: Option<usize>) -> String {
    let mut out = String::new();
    out.push_str("\n!! PACKED APK — the code below is a stub loader, not the app\n");
    out.push_str(&format!("packer: {}\n", detected.name));
    for line in &detected.evidence {
        out.push_str(&format!("evidence: {line}\n"));
    }
    if let Some(share) = missing {
        if share >= 80 {
            out.push_str(&format!(
                "missing_components: {share}% of manifest components are not defined in any DEX\n"
            ));
        }
    }
    out.push_str(&format!(
        "stub_class_count: {class_count} (real code is decrypted at runtime and cannot be read statically)\n"
    ));
    out.push_str(
        "what_this_means: listclass/listmethod/getclass only see the packer stub. `not found` for a \
         business class does not mean the class is absent from the app, only that it is not \
         statically visible. Decompiling this APK requires unpacking first (dump the DEX from a \
         running process), which is outside what these tools do.\n",
    );
    out.push_str(
        "what_is_still_useful: getmanifest (full declared components), liststring on what the stub \
         holds, and the native library inventory.\n",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn netease_stub_is_detected_from_class_prefix() {
        let classes = vec![
            "Lcom/netease/dexshell/ProxyApplication;",
            "Lcom/netease/dexshell/Utils;",
            "Landroidx/core/app/CoreComponentFactory;",
        ];
        let detected = detect(&classes, &[]).expect("stub classes should be recognised");
        assert!(detected.name.contains("NetEase"));
        assert!(detected.evidence[0].contains("2 stub classes"));
    }

    #[test]
    fn packer_library_alone_is_enough_to_name_a_packer() {
        let detected = detect(&[], &["libjiagu.so (arm64-v8a)".to_owned()]).unwrap();
        assert!(detected.name.contains("Qihoo"));
    }

    #[test]
    fn ordinary_app_is_not_flagged() {
        let classes = vec![
            "Lcom/example/app/MainActivity;",
            "Lcom/example/app/net/Api;",
            "Landroidx/core/app/ActivityCompat;",
        ];
        let libs = vec!["libsqlite3.so (arm64-v8a)".to_owned()];
        assert!(detect(&classes, &libs).is_none());
        assert_eq!(runtime_share(&classes), 0);
    }

    #[test]
    fn runtime_share_counts_stub_packages() {
        let classes = vec![
            "Lcom/netease/dexshell/Utils;",
            "Lcom/netease/dexshell/R;",
            "Lcom/example/Other;",
            "Lcom/example/More;",
        ];
        assert_eq!(runtime_share(&classes), 50);
    }

    #[test]
    fn missing_components_expose_a_stub_dex() {
        let components = vec![
            "com.netease.uu.activity.LaunchActivity".to_owned(),
            "com.netease.uu.boost.MainActivity".to_owned(),
        ];
        let classes = vec!["Lcom/netease/dexshell/ProxyApplication;"];
        assert_eq!(missing_component_share(&components, &classes), Some(100));
    }

    #[test]
    fn defined_components_are_not_counted_as_missing() {
        let components = vec!["com.example.app.MainActivity".to_owned()];
        let classes = vec!["Lcom/example/app/MainActivity;"];
        assert_eq!(missing_component_share(&components, &classes), Some(0));
    }

    #[test]
    fn empty_component_list_reports_none_instead_of_zero() {
        assert_eq!(missing_component_share(&[], &[]), None);
    }
}
