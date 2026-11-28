//! Container archive unpackers (KCAP for data, LAC for audio).
pub mod kcap;
pub mod lac;

/// CP932 trail bytes can equal '\'; split the decoded name, not the bytes.
/// Each output component is a normal Windows filename (no drive, stream, or
/// device names); preserve valid Japanese names rather than replacing the tree.
#[cfg(windows)]
fn windows_out_path(root: &std::path::Path, name: &[u8]) -> std::path::PathBuf {
    let mut out = root.to_owned();
    for part in crate::codec::sjis::decode(name).split(['/', '\\']) {
        let mut part: String = part.trim_end_matches(['.', ' ']).chars()
            .map(|c| if c.is_control() || r#"<>:"|?*"#.contains(c) { '_' } else { c }).collect();
        if part.is_empty() { continue; }
        let stem = part.split('.').next().unwrap().trim_end().to_uppercase();
        let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
            || stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT"))
                .is_some_and(|n| ["1","2","3","4","5","6","7","8","9","¹","²","³"].contains(&n));
        if reserved { part.insert(0, '_'); }
        out.push(part);
    }
    out
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::windows_out_path;
    use std::path::Path;
    #[test]
    fn archive_names_remain_inside_the_output_tree() {
        let root = Path::new("fixtures");
        assert_eq!(windows_out_path(root, br"..\..\C:\NUL.txt"), root.join("C_").join("_NUL.txt"));
        // U+8868 '表' is encoded 0x95 0x5C: the trail byte must not become a separator.
        assert_eq!(windows_out_path(root, &[0x95, 0x5c, b'.', b'w', b'a', b'v']), root.join("表.wav"));
    }
}
