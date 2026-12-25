use crate::jmap::AttachmentData;
use crate::models::EmailAddress;
use std::path::Path;

pub fn parse_addresses(input: &str) -> Vec<EmailAddress> {
    input
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| {
            if let Some(start) = s.find('<')
                && let Some(end) = s.find('>')
            {
                let name = s[..start].trim();
                let email = s[start + 1..end].trim();
                return EmailAddress {
                    name: if name.is_empty() {
                        None
                    } else {
                        Some(name.to_string())
                    },
                    email: email.to_string(),
                };
            }
            EmailAddress {
                name: None,
                email: s.to_string(),
            }
        })
        .collect()
}

// ============ Text Extraction ============

/// Extract text from attachment data using kreuzberg
/// Supports: PDF, DOC, DOCX, ODT, XLSX, XLS, ODS, PPTX, PPT, EPUB, RTF,
/// HTML, XML, JSON, YAML, CSV, TSV, TXT, MD, EML, MSG, and more
/// NOTE: Returns None for images - use existing image pipeline instead
pub async fn extract_text(bytes: &[u8], filename: &str) -> anyhow::Result<Option<String>> {
    use kreuzberg::{ExtractionConfig, extract_bytes};

    // Skip images - we have our own pipeline for those (resize + send to Claude)
    if is_image_extension(filename) {
        return Ok(None);
    }

    let mime_type = mime_from_filename(filename);
    let config = ExtractionConfig::default();

    match extract_bytes(bytes, &mime_type, &config).await {
        Ok(result) => {
            let content = result.content.trim();
            if content.is_empty() {
                Ok(None)
            } else {
                Ok(Some(content.to_string()))
            }
        }
        Err(e) => {
            tracing::debug!("kreuzberg extraction failed for {}: {}", filename, e);
            Ok(None)
        }
    }
}

/// Check if filename has an image extension (used to skip kreuzberg for images)
fn is_image_extension(filename: &str) -> bool {
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tiff" | "tif" | "ico" | "svg" | "heic"
    )
}

/// Infer MIME type from filename extension for documents
pub fn mime_from_filename(filename: &str) -> String {
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();

    match ext.as_str() {
        // Documents
        "pdf" => "application/pdf",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "odt" => "application/vnd.oasis.opendocument.text",
        "rtf" => "application/rtf",
        // Spreadsheets
        "xls" | "xla" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xlsm" => "application/vnd.ms-excel.sheet.macroEnabled.12",
        "xlsb" => "application/vnd.ms-excel.sheet.binary.macroEnabled.12",
        "xlam" => "application/vnd.ms-excel.addin.macroEnabled.12",
        "xltm" => "application/vnd.ms-excel.template.macroEnabled.12",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "csv" => "text/csv",
        "tsv" => "text/tab-separated-values",
        // Presentations
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "ppsx" => "application/vnd.openxmlformats-officedocument.presentationml.slideshow",
        // eBooks
        "epub" => "application/epub+zip",
        "fb2" => "application/x-fictionbook+xml",
        // Text & markup
        "txt" => "text/plain",
        "md" | "markdown" => "text/markdown",
        "html" | "htm" | "xhtml" => "text/html",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "json" => "application/json",
        "yaml" | "yml" => "application/yaml",
        "toml" => "application/toml",
        "rst" => "text/x-rst",
        "org" => "text/x-org",
        // Email
        "eml" => "message/rfc822",
        "msg" => "application/vnd.ms-outlook",
        // Archives
        "zip" => "application/zip",
        "tar" => "application/x-tar",
        "tgz" | "gz" => "application/gzip",
        "7z" => "application/x-7z-compressed",
        // Scientific & academic
        "bib" | "biblatex" => "application/x-bibtex",
        "ris" => "application/x-research-info-systems",
        "enw" => "application/x-endnote-refer",
        "csl" => "application/vnd.citationstyles.style+xml",
        "tex" | "latex" => "application/x-tex",
        "typst" => "application/x-typst",
        "jats" => "application/jats+xml",
        "ipynb" => "application/x-ipynb+json",
        "docbook" => "application/docbook+xml",
        // Documentation
        "opml" => "text/x-opml",
        "pod" => "text/x-pod",
        "mdoc" => "text/troff",
        "troff" => "text/troff",
        // Default - let kreuzberg figure it out
        _ => "application/octet-stream",
    }
    .to_string()
}

// ============ Image Processing ============

/// Parse a human-readable size string like "500K", "1M", "1.5MB" into bytes
pub fn parse_size(s: &str) -> Option<usize> {
    let s = s.trim().to_uppercase();
    let s = s.trim_end_matches('B'); // "1MB" -> "1M"

    if let Some(num_str) = s.strip_suffix('K') {
        num_str.parse::<f64>().ok().map(|n| (n * 1024.0) as usize)
    } else if let Some(num_str) = s.strip_suffix('M') {
        num_str
            .parse::<f64>()
            .ok()
            .map(|n| (n * 1024.0 * 1024.0) as usize)
    } else if let Some(num_str) = s.strip_suffix('G') {
        num_str
            .parse::<f64>()
            .ok()
            .map(|n| (n * 1024.0 * 1024.0 * 1024.0) as usize)
    } else {
        s.parse::<usize>().ok()
    }
}

/// Check if content is an image based on MIME type or file extension
pub fn is_image(content_type: &str, filename: &str) -> bool {
    if content_type.starts_with("image/") {
        return true;
    }
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tiff" | "tif" | "ico" | "heic"
    )
}

/// Infer MIME type from filename extension (JMAP often returns application/octet-stream)
pub fn infer_image_mime(filename: &str) -> Option<&'static str> {
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())?
        .to_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "tiff" | "tif" => Some("image/tiff"),
        _ => None,
    }
}

/// Default max size for MCP (Claude's ~1MB base64 limit means raw < 700KB)
pub const MCP_IMAGE_MAX_BYTES: usize = 700 * 1024;

/// Resize image if needed to stay under a size limit
/// Returns (processed_bytes, mime_type)
pub fn resize_image(
    data: &[u8],
    content_type: &str,
    max_bytes: usize,
) -> Result<(Vec<u8>, String), String> {
    use image::ImageFormat;
    use std::io::Cursor;

    // If already small enough, return as-is
    if data.len() <= max_bytes {
        return Ok((data.to_vec(), content_type.to_string()));
    }

    // Determine format
    let format = match content_type {
        "image/png" => ImageFormat::Png,
        "image/jpeg" | "image/jpg" => ImageFormat::Jpeg,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => ImageFormat::WebP,
        _ => return Err(format!("Unsupported image format: {}", content_type)),
    };

    // Load image
    let img = image::load_from_memory_with_format(data, format)
        .map_err(|e| format!("Failed to load image: {}", e))?;

    // Resize to fit - scale down proportionally
    let (width, height) = (img.width(), img.height());
    let scale = (max_bytes as f64 / data.len() as f64).sqrt();
    let new_width = ((width as f64 * scale) as u32).max(1);
    let new_height = ((height as f64 * scale) as u32).max(1);

    let resized = img.resize(new_width, new_height, image::imageops::FilterType::Lanczos3);

    // Encode as JPEG for better compression
    let mut output = Vec::new();
    resized
        .write_to(&mut Cursor::new(&mut output), ImageFormat::Jpeg)
        .map_err(|e| format!("Failed to encode image: {}", e))?;

    Ok((output, "image/jpeg".to_string()))
}

/// Sanitize an attachment filename so it's safe to use as a path component.
///
/// Email senders control `attachment.name`, so an unsanitized value can contain
/// `../` segments, absolute paths, NUL bytes, or Windows-reserved names. This
/// returns only the final path component, stripped of separators and control
/// characters, with Windows-reserved stems replaced. Returns `fallback` if the
/// input is empty or entirely composed of unsafe characters.
pub fn sanitize_filename(raw: &str, fallback: &str) -> String {
    // Split on both forward and backslash — Windows-style names from
    // cross-platform clients show up on Unix where only `/` is a separator.
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");

    let filtered: String = base
        .chars()
        .filter(|c| !c.is_control() && *c != '/' && *c != '\\')
        .collect();

    let trimmed = filtered.trim_matches(|c: char| c.is_whitespace() || c == '.');

    if trimmed.is_empty() || is_windows_reserved_stem(trimmed) {
        return fallback.to_string();
    }

    // Cap at 200 chars so we leave headroom below the 255-byte filename limit
    // present on most filesystems, while preserving the extension.
    const MAX_LEN: usize = 200;
    if trimmed.len() <= MAX_LEN {
        return trimmed.to_string();
    }
    match Path::new(trimmed).extension().and_then(|e| e.to_str()) {
        Some(ext) if ext.len() < 15 => {
            let stem_len = MAX_LEN - ext.len() - 1;
            let stem: String = trimmed.chars().take(stem_len).collect();
            format!("{}.{}", stem, ext)
        }
        _ => trimmed.chars().take(MAX_LEN).collect(),
    }
}

fn is_windows_reserved_stem(name: &str) -> bool {
    let stem = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.to_uppercase());
    matches!(
        stem.as_deref(),
        Some(
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
    )
}

/// Load a file from disk as an attachment, inferring MIME type from extension.
pub fn load_attachment(path: &str) -> anyhow::Result<AttachmentData> {
    let p = Path::new(path);
    let filename = p
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("attachment")
        .to_string();
    let content_type = mime_from_filename(&filename);
    let data = std::fs::read(p)
        .map_err(|e| anyhow::anyhow!("Failed to read attachment '{}': {}", path, e))?;
    Ok(AttachmentData {
        filename,
        content_type,
        data,
    })
}

/// Resolve HTML body from either inline string or file path.
pub fn resolve_html(
    html_body: Option<String>,
    html_file: Option<String>,
) -> anyhow::Result<Option<String>> {
    if let Some(html) = html_body {
        return Ok(Some(html));
    }
    if let Some(path) = html_file {
        let content = std::fs::read_to_string(&path)
            .map_err(|e| anyhow::anyhow!("Failed to read HTML file '{}': {}", path, e))?;
        return Ok(Some(content));
    }
    Ok(None)
}

// ============ Markdown & HTML conversion ============

/// Render Markdown source to an HTML fragment.
///
/// Used by `send --markdown` to produce an HTML body from a Markdown `--body`.
pub fn markdown_to_html(md: &str) -> String {
    use pulldown_cmark::{Options, Parser, html};

    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_TASKLISTS);

    let parser = Parser::new_ext(md, options);
    let mut out = String::new();
    html::push_html(&mut out, parser);
    out
}

/// Convert an HTML document/fragment to clean plain text.
///
/// Used by `get --format text` when an email only has an HTML body.
pub fn html_to_text(html: &str) -> String {
    // A generous wrap width keeps lines from being aggressively re-wrapped,
    // which matters when piping into other tools.
    html2text::from_read(html.as_bytes(), 100)
        .unwrap_or_default()
        .trim_end()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn test_markdown_to_html_heading() {
        let html = markdown_to_html("# Hello");
        assert!(html.contains("<h1>Hello</h1>"), "got: {html}");
    }

    #[test]
    fn test_markdown_to_html_bold() {
        let html = markdown_to_html("This is **bold** text");
        assert!(html.contains("<strong>bold</strong>"), "got: {html}");
    }

    #[test]
    fn test_markdown_to_html_link() {
        let html = markdown_to_html("[Example](https://example.com)");
        assert!(
            html.contains("<a href=\"https://example.com\">Example</a>"),
            "got: {html}"
        );
    }

    #[test]
    fn test_markdown_to_html_unordered_list() {
        let html = markdown_to_html("- one\n- two\n- three");
        assert!(html.contains("<ul>"), "got: {html}");
        assert!(html.contains("<li>one</li>"), "got: {html}");
        assert!(html.contains("<li>three</li>"), "got: {html}");
    }

    #[test]
    fn test_markdown_to_html_ordered_list() {
        let html = markdown_to_html("1. first\n2. second");
        assert!(html.contains("<ol>"), "got: {html}");
        assert!(html.contains("<li>first</li>"), "got: {html}");
    }

    #[test]
    fn test_markdown_to_html_inline_code() {
        let html = markdown_to_html("Use `cargo build` to compile");
        assert!(html.contains("<code>cargo build</code>"), "got: {html}");
    }

    #[test]
    fn test_markdown_to_html_code_block() {
        let html = markdown_to_html("```\nlet x = 1;\n```");
        assert!(html.contains("<pre><code>"), "got: {html}");
        assert!(html.contains("let x = 1;"), "got: {html}");
    }

    #[test]
    fn test_html_to_text_basic() {
        let text = html_to_text("<h1>Title</h1><p>Hello <b>world</b></p>");
        assert!(text.contains("Title"), "got: {text:?}");
        assert!(text.contains("Hello"), "got: {text:?}");
        assert!(text.contains("world"), "got: {text:?}");
        // No HTML tags should survive.
        assert!(!text.contains('<'), "got: {text:?}");
    }

    #[test]
    fn test_html_to_text_links_inlined() {
        let text = html_to_text("<p>See <a href=\"https://example.com\">site</a></p>");
        assert!(text.contains("site"), "got: {text:?}");
        assert!(!text.contains('<'), "got: {text:?}");
    }

    #[test]
    fn test_html_to_text_empty() {
        assert_eq!(html_to_text(""), "");
    }

    #[test]
    fn test_resolve_html_inline() {
        let result = resolve_html(Some("<h1>Hi</h1>".into()), None).unwrap();
        assert_eq!(result, Some("<h1>Hi</h1>".into()));
    }

    #[test]
    fn test_resolve_html_file() {
        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        write!(tmp, "<p>from file</p>").unwrap();
        let result = resolve_html(None, Some(tmp.path().to_str().unwrap().into())).unwrap();
        assert_eq!(result, Some("<p>from file</p>".into()));
    }

    #[test]
    fn test_resolve_html_none() {
        let result = resolve_html(None, None).unwrap();
        assert_eq!(result, None);
    }

    #[test]
    fn test_resolve_html_missing_file() {
        let result = resolve_html(None, Some("/nonexistent/file.html".into()));
        assert!(result.is_err());
    }

    #[test]
    fn test_load_attachment_success() {
        let mut tmp = tempfile::Builder::new().suffix(".pdf").tempfile().unwrap();
        write!(tmp, "fake pdf").unwrap();
        let att = load_attachment(tmp.path().to_str().unwrap()).unwrap();
        assert_eq!(
            att.filename,
            tmp.path().file_name().unwrap().to_str().unwrap()
        );
        assert_eq!(att.content_type, "application/pdf");
        assert_eq!(att.data, b"fake pdf");
    }

    #[test]
    fn test_load_attachment_missing_file() {
        let result = load_attachment("/nonexistent/file.txt");
        assert!(result.is_err());
    }

    #[test]
    fn test_load_attachment_mime_inference() {
        let mut tmp = tempfile::Builder::new().suffix(".xlsx").tempfile().unwrap();
        write!(tmp, "data").unwrap();
        let att = load_attachment(tmp.path().to_str().unwrap()).unwrap();
        assert_eq!(
            att.content_type,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        );
    }

    #[test]
    fn test_parse_single_email() {
        let result = parse_addresses("test@example.com");
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].email, "test@example.com");
        assert!(result[0].name.is_none());
    }

    #[test]
    fn test_parse_multiple_emails() {
        let result = parse_addresses("a@example.com, b@example.com");
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].email, "a@example.com");
        assert_eq!(result[1].email, "b@example.com");
    }

    #[test]
    fn test_parse_email_with_name() {
        let result = parse_addresses("John Doe <john@example.com>");
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].email, "john@example.com");
        assert_eq!(result[0].name, Some("John Doe".to_string()));
    }

    #[test]
    fn test_parse_mixed_formats() {
        let result = parse_addresses("plain@example.com, Named User <named@example.com>");
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].email, "plain@example.com");
        assert!(result[0].name.is_none());
        assert_eq!(result[1].email, "named@example.com");
        assert_eq!(result[1].name, Some("Named User".to_string()));
    }

    #[test]
    fn test_parse_empty_string() {
        let result = parse_addresses("");
        assert!(result.is_empty());
    }

    #[test]
    fn test_parse_whitespace_handling() {
        let result = parse_addresses("  spaced@example.com  ,  other@example.com  ");
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].email, "spaced@example.com");
        assert_eq!(result[1].email, "other@example.com");
    }

    #[test]
    fn test_parse_angle_brackets_no_name() {
        let result = parse_addresses("<bare@example.com>");
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].email, "bare@example.com");
        assert!(result[0].name.is_none());
    }

    #[test]
    fn test_sanitize_filename_strips_path_traversal() {
        assert_eq!(sanitize_filename("../../etc/passwd", "fb"), "passwd");
        assert_eq!(sanitize_filename("../../../../foo.txt", "fb"), "foo.txt");
    }

    #[test]
    fn test_sanitize_filename_strips_absolute_path() {
        assert_eq!(sanitize_filename("/etc/passwd", "fb"), "passwd");
        assert_eq!(sanitize_filename("/tmp/evil.sh", "fb"), "evil.sh");
    }

    #[test]
    fn test_sanitize_filename_rejects_nul_bytes() {
        assert_eq!(sanitize_filename("foo\0bar.txt", "fb"), "foobar.txt");
    }

    #[test]
    fn test_sanitize_filename_rejects_windows_reserved() {
        assert_eq!(sanitize_filename("CON", "fb"), "fb");
        assert_eq!(sanitize_filename("nul.txt", "fb"), "fb");
        assert_eq!(sanitize_filename("com1", "fb"), "fb");
        assert_eq!(sanitize_filename("LPT9.log", "fb"), "fb");
    }

    #[test]
    fn test_sanitize_filename_trims_dots_and_whitespace() {
        assert_eq!(sanitize_filename("   .hidden.txt  ", "fb"), "hidden.txt");
        assert_eq!(sanitize_filename("file.", "fb"), "file");
        assert_eq!(sanitize_filename("...", "fb"), "fb");
    }

    #[test]
    fn test_sanitize_filename_empty_returns_fallback() {
        assert_eq!(sanitize_filename("", "fallback.bin"), "fallback.bin");
        assert_eq!(sanitize_filename("   ", "fallback.bin"), "fallback.bin");
    }

    #[test]
    fn test_sanitize_filename_preserves_normal_names() {
        assert_eq!(sanitize_filename("report.pdf", "fb"), "report.pdf");
        assert_eq!(sanitize_filename("My Photo.jpg", "fb"), "My Photo.jpg");
    }

    #[test]
    fn test_sanitize_filename_strips_backslash_path() {
        // Windows-style separators in attachment names from cross-platform clients
        assert_eq!(sanitize_filename("foo\\bar\\baz.txt", "fb"), "baz.txt");
    }

    #[test]
    fn test_sanitize_filename_truncates_long_names_with_extension() {
        let long = format!("{}.pdf", "a".repeat(300));
        let result = sanitize_filename(&long, "fb");
        assert!(result.len() <= 200);
        assert!(result.ends_with(".pdf"));
    }

    /// A one-page PDF that says `text`, with a correct cross-reference table.
    fn pdf_saying(text: &str) -> Vec<u8> {
        let content = format!("BT /F1 18 Tf 20 100 Td ({text}) Tj ET");
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 144] /Contents 4 0 R \
             /Resources << /Font << /F1 5 0 R >> >> >>"
                .to_string(),
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            ),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];

        let mut pdf = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
        }
        let xref = pdf.len();
        let size = objects.len() + 1;
        pdf.extend_from_slice(format!("xref\n0 {size}\n0000000000 65535 f \n").as_bytes());
        for offset in offsets {
            pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n")
                .as_bytes(),
        );
        pdf
    }

    // extract_text turns every failure into None, so a build whose PDFium
    // cannot be loaded would otherwise go unnoticed.
    #[tokio::test]
    async fn test_extract_text_reads_a_pdf() {
        let pdf = pdf_saying("Hello from a PDF");
        let text = extract_text(&pdf, "hello.pdf").await.unwrap();
        assert_eq!(text.as_deref(), Some("Hello from a PDF"));
    }
}
