use std::collections::HashSet;

use crate::models::FileCategory;

pub struct CaptureGroup {
    pub id: &'static str,
    pub category: FileCategory,
    pub extensions: &'static [&'static str],
}

pub const GROUPS: &[CaptureGroup] = &[
    CaptureGroup {
        id: "compressed",
        category: FileCategory::Compressed,
        extensions: &[
            "zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "zst", "iso", "img", "cab",
        ],
    },
    CaptureGroup {
        id: "apps",
        category: FileCategory::Apps,
        extensions: &[
            "dmg", "pkg", "exe", "msi", "apk", "ipa", "deb", "rpm", "appimage", "jar", "bin",
        ],
    },
    CaptureGroup {
        id: "video",
        category: FileCategory::Video,
        extensions: &[
            "mp4", "m4v", "mkv", "webm", "mov", "avi", "flv", "wmv", "mpg", "mpeg", "m3u8", "3gp",
        ],
    },
    CaptureGroup {
        id: "music",
        category: FileCategory::Music,
        extensions: &[
            "mp3", "m4a", "aac", "flac", "wav", "ogg", "opus", "wma", "aiff",
        ],
    },
    CaptureGroup {
        id: "document",
        category: FileCategory::Document,
        extensions: &[
            "pdf", "epub", "mobi", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods",
            "odp", "rtf", "csv",
        ],
    },
    CaptureGroup {
        id: "image",
        category: FileCategory::Image,
        extensions: &[
            "jpg", "jpeg", "png", "gif", "webp", "heic", "bmp", "tiff", "psd", "svg", "raw",
        ],
    },
];

pub fn default_group_ids() -> HashSet<String> {
    ["compressed", "apps", "video", "music", "document"]
        .into_iter()
        .map(String::from)
        .collect()
}

pub fn extensions(group_ids: &HashSet<String>, custom: &str) -> Vec<String> {
    let mut out = Vec::new();
    for g in GROUPS {
        if group_ids.contains(g.id) {
            for ext in g.extensions {
                out.push((*ext).to_string());
            }
        }
    }
    for token in custom
        .to_ascii_lowercase()
        .split(|c: char| c == ',' || c == ' ' || c == ';' || c == '\n' || c == '\r')
    {
        let e = token.trim_matches(|c: char| c == '.' || c.is_whitespace());
        if !e.is_empty() && !out.iter().any(|x| x == e) {
            out.push(e.to_string());
        }
    }
    out
}

pub fn matches_url(url_str: &str, exts: &[String]) -> bool {
    let Ok(parsed) = url::Url::parse(url_str) else {
        return false;
    };
    let Some(last) = parsed.path_segments().and_then(|mut s| s.rfind(|seg| !seg.is_empty())) else {
        return false;
    };
    let Some((_, ext)) = last.rsplit_once('.') else {
        return false;
    };
    let ext = ext.to_ascii_lowercase();
    !ext.is_empty() && exts.iter().any(|e| e == &ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_groups_match_expected_types() {
        let exts = extensions(&default_group_ids(), ".torrent, WHL ; .pak");
        assert!(exts.contains(&"zip".to_string()));
        assert!(exts.contains(&"exe".to_string()));
        assert!(exts.contains(&"pdf".to_string()));
        assert!(!exts.contains(&"png".to_string()));
        assert!(exts.contains(&"torrent".to_string()));
        assert!(exts.contains(&"whl".to_string()));
        assert!(exts.contains(&"pak".to_string()));
    }

    #[test]
    fn matches_url_ignores_query_and_case() {
        let exts = extensions(&default_group_ids(), "");
        assert!(matches_url("https://example.com/files/setup.EXE?token=abc#top", &exts));
        assert!(!matches_url("https://example.com/files/photo.png", &exts));
        assert!(!matches_url("https://example.com/noext", &exts));
    }
}
