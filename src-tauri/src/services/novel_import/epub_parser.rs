//! 本地零 Token EPUB 解析引擎（含防 Zip Bomb / 路径穿越硬护栏、OPF/Spine/TOC 对齐与 `quick-xml` 流式纯文本提取）。
//!
//! 设计依据：`docs/四维演进架构设计：自由检定、可插拔模块、幕后导演与小说世界包.md` 第 6.1.2 节。
//! 安全硬护栏：
//! 1. 单条目解压字节数硬上限 `32 MB`（以真实读取字节 `.take(limit + 1)` 校验，不轻信 ZIP 头声明的 `size()`）；
//! 2. 整包累计解压字节数硬上限 `200 MB`；
//! 3. 严禁任何条目路径或 OPF/TOC 相对 href 含 `..` 穿越、绝对路径 `/`、`\` 或 Windows 盘符。

use std::collections::BTreeMap;
use std::io::{Cursor, Read};

use quick_xml::events::Event as XmlEvent;
use quick_xml::Reader;
use zip::ZipArchive;

use super::{ChapterSlice, ParsedNovel};

pub(crate) const MAX_EPUB_ENTRY_BYTES: u64 = 32 * 1024 * 1024;
pub(crate) const MAX_EPUB_TOTAL_BYTES: u64 = 200 * 1024 * 1024;

fn sanitize_zip_path(raw: &str) -> Result<String, String> {
    if raw.contains('\0') || raw.contains('\\') || raw.starts_with('/') {
        return Err(format!("EPUB 包含非法路径条目：{raw}"));
    }
    if raw.len() >= 2 && raw.as_bytes()[1] == b':' {
        return Err(format!("EPUB 包含非法绝对盘符路径：{raw}"));
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in raw.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(format!("EPUB 检测到路径穿越攻击条目：{raw}"));
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return Err("EPUB 条目路径为空".into());
    }
    Ok(parts.join("/"))
}

fn resolve_relative_href(base_dir: &str, href: &str) -> Result<String, String> {
    let no_frag = href.split('#').next().unwrap_or(href).trim();
    let decoded = percent_decode(no_frag);
    if decoded.contains('\0') || decoded.contains('\\') || decoded.starts_with('/') {
        return Err(format!("EPUB 引用了非法绝对路径：{href}"));
    }
    if decoded.len() >= 2 && decoded.as_bytes()[1] == b':' {
        return Err(format!("EPUB 引用了非法盘符路径：{href}"));
    }
    let mut stack: Vec<String> = base_dir
        .split('/')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    for seg in decoded.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if stack.pop().is_none() {
                return Err(format!("EPUB 相对路径越界穿越根目录：{href}"));
            }
        } else {
            stack.push(seg.to_string());
        }
    }
    if stack.is_empty() {
        return Err(format!("EPUB 相对路径无效：{href}"));
    }
    Ok(stack.join("/"))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_string())
}

fn read_zip_entry_guarded(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    path: &str,
    total_read: &mut u64,
) -> Result<Vec<u8>, String> {
    let safe_path = sanitize_zip_path(path)?;
    let entry = archive
        .by_name(&safe_path)
        .map_err(|_| format!("EPUB 缺少内部文件：{safe_path}"))?;
    if entry.size() > MAX_EPUB_ENTRY_BYTES {
        return Err(format!(
            "EPUB 条目「{safe_path}」声明大小超出 32MB 安全上限（防 Zip Bomb 拦截）"
        ));
    }
    let remaining_total = MAX_EPUB_TOTAL_BYTES.saturating_sub(*total_read);
    let cap = MAX_EPUB_ENTRY_BYTES.min(remaining_total);
    let mut buf = Vec::new();
    let mut limited = entry.take(cap.saturating_add(1));
    limited
        .read_to_end(&mut buf)
        .map_err(|e| format!("读取 EPUB 条目「{safe_path}」失败：{e}"))?;
    if (buf.len() as u64) > MAX_EPUB_ENTRY_BYTES {
        return Err(format!(
            "EPUB 条目「{safe_path}」实际解压大小超出 32MB 安全上限（防 Zip Bomb 拦截）"
        ));
    }
    *total_read = total_read.saturating_add(buf.len() as u64);
    if *total_read > MAX_EPUB_TOTAL_BYTES {
        return Err("EPUB 累计解压体积超出 200MB 安全上限（防 Zip Bomb 拦截）".into());
    }
    Ok(buf)
}

/// 预先扫描全部 ZIP 目录条目名称，第一时间拦截含 `../` 或绝对路径的恶意压缩包。
fn audit_zip_entries(archive: &mut ZipArchive<Cursor<&[u8]>>) -> Result<(), String> {
    let mut declared_total = 0u64;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| format!("读取 EPUB 目录条目失败：{e}"))?;
        let name = entry.name().to_string();
        if !name.ends_with('/') {
            sanitize_zip_path(&name)?;
        } else {
            let trimmed = name.trim_end_matches('/');
            if !trimmed.is_empty() {
                sanitize_zip_path(trimmed)?;
            }
        }
        if entry.size() > MAX_EPUB_ENTRY_BYTES {
            return Err(format!(
                "EPUB 条目「{name}」超出单文件 32MB 解压上限（防 Zip Bomb 拦截）"
            ));
        }
        declared_total = declared_total.saturating_add(entry.size());
        if declared_total > MAX_EPUB_TOTAL_BYTES {
            return Err("EPUB 声明累计解压体积超出 200MB 安全上限（防 Zip Bomb 拦截）".into());
        }
    }
    Ok(())
}

fn find_opf_path(container_xml: &str) -> Result<String, String> {
    let mut reader = Reader::from_str(container_xml);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(XmlEvent::Empty(e)) | Ok(XmlEvent::Start(e)) => {
                let local = local_name(e.name().as_ref());
                if local.eq_ignore_ascii_case("rootfile") {
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref().eq_ignore_ascii_case(b"full-path") {
                            let val = attr
                                .unescape_value()
                                .map_err(|err| format!("解析 container.xml 失败：{err}"))?;
                            return sanitize_zip_path(val.trim());
                        }
                    }
                }
            }
            Ok(XmlEvent::Eof) => break,
            Err(e) => return Err(format!("解析 META-INF/container.xml 失败：{e}")),
            _ => {}
        }
        buf.clear();
    }
    Err("EPUB 缺少 rootfile full-path 声明".into())
}

struct OpfData {
    title: Option<String>,
    author: Option<String>,
    summary: Option<String>,
    manifest: BTreeMap<String, (String, String)>, // id -> (resolved_path, media_type)
    spine_ids: Vec<String>,
    ncx_id: Option<String>,
    nav_path: Option<String>,
}

fn parse_opf(opf_xml: &str, opf_dir: &str) -> Result<OpfData, String> {
    let mut data = OpfData {
        title: None,
        author: None,
        summary: None,
        manifest: BTreeMap::new(),
        spine_ids: Vec::new(),
        ncx_id: None,
        nav_path: None,
    };
    let mut reader = Reader::from_str(opf_xml);
    let mut buf = Vec::new();
    let mut active_meta: Option<&'static str> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(XmlEvent::Start(e)) => {
                let name = local_name(e.name().as_ref());
                match name.to_ascii_lowercase().as_str() {
                    "title" => active_meta = Some("title"),
                    "creator" => active_meta = Some("author"),
                    "description" => active_meta = Some("summary"),
                    "spine" => {
                        for attr in e.attributes().flatten() {
                            if attr.key.as_ref().eq_ignore_ascii_case(b"toc") {
                                if let Ok(v) = attr.unescape_value() {
                                    data.ncx_id = Some(v.into_owned());
                                }
                            }
                        }
                    }
                    "item" => parse_manifest_item(&e, opf_dir, &mut data)?,
                    "itemref" => parse_spine_itemref(&e, &mut data),
                    _ => {}
                }
            }
            Ok(XmlEvent::Empty(e)) => {
                let name = local_name(e.name().as_ref());
                match name.to_ascii_lowercase().as_str() {
                    "item" => parse_manifest_item(&e, opf_dir, &mut data)?,
                    "itemref" => parse_spine_itemref(&e, &mut data),
                    _ => {}
                }
            }
            Ok(XmlEvent::Text(e)) => {
                if let Some(field) = active_meta {
                    let txt = decode_xml_text(&e);
                    let trimmed = txt.trim();
                    if !trimmed.is_empty() {
                        match field {
                            "title" if data.title.is_none() => data.title = Some(trimmed.to_string()),
                            "author" if data.author.is_none() => data.author = Some(trimmed.to_string()),
                            "summary" if data.summary.is_none() => data.summary = Some(trimmed.to_string()),
                            _ => {}
                        }
                    }
                }
            }
            Ok(XmlEvent::End(_)) => active_meta = None,
            Ok(XmlEvent::Eof) => break,
            Err(e) => return Err(format!("解析 OPF 文件失败：{e}")),
            _ => {}
        }
        buf.clear();
    }
    Ok(data)
}

fn parse_manifest_item(
    e: &quick_xml::events::BytesStart<'_>,
    opf_dir: &str,
    data: &mut OpfData,
) -> Result<(), String> {
    let (mut id, mut href, mut media_type, mut properties) = (None, None, String::new(), String::new());
    for attr in e.attributes().flatten() {
        let key = local_name(attr.key.as_ref()).to_ascii_lowercase();
        let val = attr.unescape_value().unwrap_or_default().into_owned();
        match key.as_str() {
            "id" => id = Some(val),
            "href" => href = Some(val),
            "media-type" => media_type = val,
            "properties" => properties = val,
            _ => {}
        }
    }
    if let (Some(id), Some(href)) = (id, href) {
        if let Ok(resolved) = resolve_relative_href(opf_dir, &href) {
            if properties.split_whitespace().any(|p| p == "nav") {
                data.nav_path = Some(resolved.clone());
            }
            data.manifest.insert(id, (resolved, media_type));
        }
    }
    Ok(())
}

fn parse_spine_itemref(e: &quick_xml::events::BytesStart<'_>, data: &mut OpfData) {
    for attr in e.attributes().flatten() {
        if local_name(attr.key.as_ref()).eq_ignore_ascii_case("idref") {
            if let Ok(v) = attr.unescape_value() {
                data.spine_ids.push(v.into_owned());
            }
        }
    }
}

fn parse_ncx_titles(ncx_xml: &str, ncx_dir: &str) -> BTreeMap<String, String> {
    let mut titles = BTreeMap::new();
    let mut reader = Reader::from_str(ncx_xml);
    let mut buf = Vec::new();
    let mut in_text = false;
    let mut current_label = String::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(XmlEvent::Start(e)) => {
                let name = local_name(e.name().as_ref()).to_ascii_lowercase();
                if name == "text" {
                    in_text = true;
                    current_label.clear();
                } else if name == "content" {
                    record_ncx_src(&e, ncx_dir, &current_label, &mut titles);
                }
            }
            Ok(XmlEvent::Empty(e)) => {
                if local_name(e.name().as_ref()).eq_ignore_ascii_case("content") {
                    record_ncx_src(&e, ncx_dir, &current_label, &mut titles);
                }
            }
            Ok(XmlEvent::Text(e)) if in_text => {
                current_label.push_str(&decode_xml_text(&e));
            }
            Ok(XmlEvent::End(e)) => {
                if local_name(e.name().as_ref()).eq_ignore_ascii_case("text") {
                    in_text = false;
                }
            }
            Ok(XmlEvent::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    titles
}

fn record_ncx_src(
    e: &quick_xml::events::BytesStart<'_>,
    ncx_dir: &str,
    label: &str,
    titles: &mut BTreeMap<String, String>,
) {
    let trimmed_label = label.trim();
    if trimmed_label.is_empty() {
        return;
    }
    for attr in e.attributes().flatten() {
        if local_name(attr.key.as_ref()).eq_ignore_ascii_case("src") {
            if let Ok(v) = attr.unescape_value() {
                if let Ok(resolved) = resolve_relative_href(ncx_dir, &v) {
                    titles.entry(resolved).or_insert_with(|| trimmed_label.to_string());
                }
            }
        }
    }
}

fn parse_nav_titles(nav_xhtml: &str, nav_dir: &str) -> BTreeMap<String, String> {
    let mut titles = BTreeMap::new();
    let mut reader = Reader::from_str(nav_xhtml);
    let mut buf = Vec::new();
    let mut current_href: Option<String> = None;
    let mut current_label = String::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(XmlEvent::Start(e)) => {
                if local_name(e.name().as_ref()).eq_ignore_ascii_case("a") {
                    current_label.clear();
                    current_href = e.attributes().flatten().find_map(|attr| {
                        local_name(attr.key.as_ref())
                            .eq_ignore_ascii_case("href")
                            .then(|| attr.unescape_value().ok().map(|v| v.into_owned()))
                            .flatten()
                    });
                }
            }
            Ok(XmlEvent::Text(e)) if current_href.is_some() => {
                current_label.push_str(&decode_xml_text(&e));
            }
            Ok(XmlEvent::End(e)) => {
                if local_name(e.name().as_ref()).eq_ignore_ascii_case("a") {
                    if let Some(href) = current_href.take() {
                        let label = current_label.trim();
                        if !label.is_empty() {
                            if let Ok(resolved) = resolve_relative_href(nav_dir, &href) {
                                titles.entry(resolved).or_insert_with(|| label.to_string());
                            }
                        }
                    }
                }
            }
            Ok(XmlEvent::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    titles
}

/// 从 XHTML 章节文档流式提取干净正文与首个标题（剥离 `<head>/<script>/<style>` 并还原 HTML 实体）。
pub(crate) fn extract_xhtml_text(xhtml: &str) -> (Option<String>, String) {
    let mut reader = Reader::from_str(xhtml);
    let mut buf = Vec::new();
    let mut skip_depth = 0usize;
    let mut in_heading = false;
    let mut heading_buf = String::new();
    let mut first_heading: Option<String> = None;
    let mut out = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(XmlEvent::Start(e)) => {
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if matches!(tag.as_str(), "head" | "script" | "style" | "svg") {
                    skip_depth += 1;
                } else if skip_depth == 0 && matches!(tag.as_str(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6") {
                    if first_heading.is_none() {
                        in_heading = true;
                        heading_buf.clear();
                    }
                }
            }
            Ok(XmlEvent::Empty(e)) => {
                if skip_depth == 0 && local_name(e.name().as_ref()).eq_ignore_ascii_case("br") {
                    out.push('\n');
                }
            }
            Ok(XmlEvent::End(e)) => {
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if matches!(tag.as_str(), "head" | "script" | "style" | "svg") {
                    skip_depth = skip_depth.saturating_sub(1);
                } else if skip_depth == 0 {
                    if in_heading && matches!(tag.as_str(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6") {
                        in_heading = false;
                        let h = heading_buf.trim();
                        if !h.is_empty() && first_heading.is_none() {
                            first_heading = Some(h.to_string());
                        }
                    }
                    if matches!(tag.as_str(), "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "blockquote" | "section") {
                        if !out.ends_with('\n') {
                            out.push('\n');
                        }
                    }
                }
            }
            Ok(XmlEvent::Text(e)) if skip_depth == 0 => {
                let txt = decode_xml_text(&e);
                if in_heading {
                    heading_buf.push_str(&txt);
                }
                out.push_str(&txt);
            }
            Ok(XmlEvent::CData(e)) if skip_depth == 0 => {
                let txt = String::from_utf8_lossy(e.as_ref());
                if in_heading {
                    heading_buf.push_str(&txt);
                }
                out.push_str(&txt);
            }
            Ok(XmlEvent::GeneralRef(e)) if skip_depth == 0 => {
                let resolved = resolve_entity_ref(e.as_ref());
                if in_heading {
                    heading_buf.push_str(&resolved);
                }
                out.push_str(&resolved);
            }
            Ok(XmlEvent::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    // 整理多余空行
    let cleaned = out
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    (first_heading, cleaned)
}

fn decode_xml_text(e: &quick_xml::events::BytesText<'_>) -> String {
    let raw = String::from_utf8_lossy(e.as_ref());
    quick_xml::escape::unescape(&raw)
        .map(|c| c.into_owned())
        .unwrap_or_else(|_| raw.into_owned())
}

fn resolve_entity_ref(raw_bytes: &[u8]) -> String {
    let name = String::from_utf8_lossy(raw_bytes);
    match name.as_ref() {
        "amp" => "&".into(),
        "lt" => "<".into(),
        "gt" => ">".into(),
        "quot" => "\"".into(),
        "apos" => "'".into(),
        "nbsp" => " ".into(),
        "mdash" => "—".into(),
        "ndash" => "–".into(),
        "hellip" => "…".into(),
        "ldquo" => "“".into(),
        "rdquo" => "”".into(),
        "lsquo" => "‘".into(),
        "rsquo" => "’".into(),
        other => {
            if let Some(hex) = other.strip_prefix("#x").or_else(|| other.strip_prefix("#X")) {
                if let Ok(cp) = u32::from_str_radix(hex, 16) {
                    if let Some(ch) = char::from_u32(cp) {
                        return ch.to_string();
                    }
                }
            } else if let Some(dec) = other.strip_prefix('#') {
                if let Ok(cp) = dec.parse::<u32>() {
                    if let Some(ch) = char::from_u32(cp) {
                        return ch.to_string();
                    }
                }
            }
            String::new()
        }
    }
}

fn local_name(raw: &[u8]) -> String {
    let s = String::from_utf8_lossy(raw);
    s.rsplit(':').next().unwrap_or(&s).to_string()
}

fn parent_dir(path: &str) -> &str {
    path.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("")
}

/// 解析 EPUB 字节流为标准 `ParsedNovel`（0 Token、严格防 Zip Bomb 与路径穿越）。
pub(crate) fn parse_epub(file_name: &str, bytes: &[u8]) -> Result<ParsedNovel, String> {
    if bytes.is_empty() {
        return Err("EPUB 文件内容为空".into());
    }
    let cursor = Cursor::new(bytes);
    let mut archive = ZipArchive::new(cursor).map_err(|e| format!("EPUB 不是有效的 ZIP 归档：{e}"))?;
    audit_zip_entries(&mut archive)?;

    let mut total_read = 0u64;
    let container_bytes = read_zip_entry_guarded(&mut archive, "META-INF/container.xml", &mut total_read)?;
    let container_xml = String::from_utf8_lossy(&container_bytes).into_owned();
    let opf_path = find_opf_path(&container_xml)?;
    let opf_dir = parent_dir(&opf_path).to_string();

    let opf_bytes = read_zip_entry_guarded(&mut archive, &opf_path, &mut total_read)?;
    let opf_xml = String::from_utf8_lossy(&opf_bytes).into_owned();
    let opf = parse_opf(&opf_xml, &opf_dir)?;

    // 对齐 TOC 标题（优先 EPUB3 nav.xhtml，其次 EPUB2 toc.ncx）
    let mut toc_titles = BTreeMap::new();
    if let Some(nav_path) = &opf.nav_path {
        if let Ok(nav_bytes) = read_zip_entry_guarded(&mut archive, nav_path, &mut total_read) {
            let nav_xml = String::from_utf8_lossy(&nav_bytes);
            toc_titles.extend(parse_nav_titles(&nav_xml, parent_dir(nav_path)));
        }
    }
    if let Some(ncx_id) = &opf.ncx_id {
        if let Some((ncx_path, _)) = opf.manifest.get(ncx_id) {
            if let Ok(ncx_bytes) = read_zip_entry_guarded(&mut archive, ncx_path, &mut total_read) {
                let ncx_xml = String::from_utf8_lossy(&ncx_bytes);
                for (k, v) in parse_ncx_titles(&ncx_xml, parent_dir(ncx_path)) {
                    toc_titles.entry(k).or_insert(v);
                }
            }
        }
    }

    let mut chapters = Vec::new();
    let mut total_chars = 0usize;
    for idref in &opf.spine_ids {
        let Some((item_path, media_type)) = opf.manifest.get(idref) else {
            continue;
        };
        if !media_type.contains("html") && !media_type.contains("xml") && !item_path.ends_with(".xhtml") && !item_path.ends_with(".html") {
            continue;
        }
        let html_bytes = read_zip_entry_guarded(&mut archive, item_path, &mut total_read)?;
        let html_str = String::from_utf8_lossy(&html_bytes);
        let (heading, text) = extract_xhtml_text(&html_str);
        let chars = text.chars().count();
        if chars == 0 {
            continue;
        }
        total_chars += chars;
        let idx = chapters.len() + 1;
        let title = toc_titles
            .get(item_path)
            .cloned()
            .or(heading)
            .unwrap_or_else(|| format!("第 {idx} 章"));
        chapters.push(ChapterSlice {
            index: idx,
            title,
            volume: None,
            char_count: chars,
            text,
        });
    }

    if chapters.is_empty() {
        return Err("EPUB 中未提取到任何可读章节正文".into());
    }

    let title = opf.title.unwrap_or_else(|| {
        std::path::Path::new(file_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("未命名小说")
            .to_string()
    });

    Ok(ParsedNovel {
        title,
        author: opf.author,
        summary: opf.summary,
        source_format: "EPUB".into(),
        source_encoding: "UTF-8".into(),
        total_chars,
        chapters,
    })
}
