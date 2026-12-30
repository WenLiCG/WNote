//! Modified by QiNote 2026-12-30. Only local, relative raster images.

use std::path::{Path, PathBuf};

/// Stay purely lexical on the UI thread. The decoder checks the actual file.
pub fn image_path(doc: Option<&Path>, url: &str) -> Option<PathBuf> {
    let path = url.split(['#', '?']).next()?;
    if path.is_empty() || path.len() > 4096 {
        return None;
    }
    let path = percent_decode(path)?;
    let mut found = doc?.parent()?.to_owned();
    for part in path.split(['/', '\\']) {
        if part == "." {
            continue;
        }
        if part.is_empty()
            || part.ends_with([' ', '.'])
            || part.contains([':', '?', '*', '"', '<', '>', '|'])
            || part.chars().any(char::is_control)
        {
            return None;
        }
        // Windows still recognizes e.g. "NUL.png" as a device name.
        let name = part.split('.').next()?.trim_end().to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "con" | "prn" | "aux" | "nul" | "conin$" | "conout$"
        ) || ["com", "lpt"].iter().any(|&prefix| {
            name.strip_prefix(prefix).is_some_and(|n| {
                matches!(
                    n,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        }) {
            return None;
        }
        found.push(part);
    }
    let extension = found.extension()?.to_str()?.to_ascii_lowercase();
    matches!(
        extension.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
    )
    .then_some(found)
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            )
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn relative_raster_only_after_percent_decoding() {
        let root = std::env::temp_dir();
        let doc = root.join("笔记.md");
        let resolve = |url| image_path(Some(&doc), url);
        assert_eq!(
            resolve("./assets/图%20片.PNG#x"),
            Some(root.join("assets").join("图 片.PNG"))
        );
        for url in [
            "https://example.com/a.png",
            "file:///C:/a.png",
            "C:/a.png",
            "/absolute.jpg",
            "//host/a.png",
            r"\\host\a.png",
            "%5c%5chost/a.png",
            "%2E%2E/x.gif",
            "a/.. /b.jpg",
            "a/../b.jpg",
            "a%3Ab.png",
            "lpt3.png",
            "CON .png",
            "bad%00.png",
            "a.txt",
            "x.svg",
            "data:image/png;base64,...",
        ] {
            assert_eq!(resolve(url), None, "{url}");
        }
        assert_eq!(image_path(None, "relative.png"), None);
    }
}
