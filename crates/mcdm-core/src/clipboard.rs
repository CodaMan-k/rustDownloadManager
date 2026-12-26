use crate::models::{file_name_from_url, is_valid_http_url, DownloadKind, FileCategory};

const VIDEO_HOSTS: &[&str] = &[
    "youtube.com",
    "youtu.be",
    "vimeo.com",
    "dailymotion.com",
    "twitter.com",
    "x.com",
    "instagram.com",
    "tiktok.com",
    "twitch.tv",
    "facebook.com",
    "reddit.com",
    "bilibili.com",
];

/// Returns deduplicated HTTP(S) URLs if every non-empty line is a single URL (max 50 lines).
pub fn url_only_content(text: &str) -> Option<Vec<String>> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() || lines.len() > 50 {
        return None;
    }
    let mut urls = Vec::new();
    for line in lines {
        if line.contains(char::is_whitespace) || !is_valid_http_url(line) {
            return None;
        }
        if !urls.iter().any(|u: &String| u == line) {
            urls.push(line.to_string());
        }
    }
    Some(urls)
}

pub fn looks_like_video_page(url_str: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url_str) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    let name = file_name_from_url(url_str, DownloadKind::File);
    if FileCategory::detect(&name, DownloadKind::File) != FileCategory::Other {
        return false;
    }
    VIDEO_HOSTS
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_url_only_clipboard_content() {
        let urls = url_only_content("https://a.com/f.zip\n\nhttps://b.com/g.exe\nhttps://a.com/f.zip")
            .unwrap();
        assert_eq!(urls.len(), 2);
        assert!(url_only_content("not a url").is_none());
        assert!(url_only_content("https://a.com/f.zip some text").is_none());
        assert!(url_only_content("ftp://a.com/file.zip").is_none());
        assert!(url_only_content("   \n  ").is_none());
    }

    #[test]
    fn detects_video_pages() {
        assert!(looks_like_video_page("https://www.youtube.com/watch?v=dQw4w9WgXcQ"));
        assert!(looks_like_video_page("https://youtu.be/dQw4w9WgXcQ"));
        assert!(looks_like_video_page("https://x.com/user/status/123"));
        assert!(!looks_like_video_page("https://example.com/archive.zip"));
        assert!(!looks_like_video_page("https://youtube.com/file.mp4"));
    }
}
