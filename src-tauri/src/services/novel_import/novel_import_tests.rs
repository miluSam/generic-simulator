use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use encoding_rs::GB18030;
use rusqlite::Connection;
use serde_json::json;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::commands::world_modeling::novel_import::{
    clear_cache_with_conn, get_job_detail_with_conn, parse_and_register_job,
    prepare_chunks_for_extraction, raise_budget_with_conn, StartExtractionInput,
};
use crate::db::{bootstrap_database, open_ephemeral_database};
use crate::llm::ResolvedModelConfig;
use crate::services::novel_import::budget::{
    estimate_budget, validate_confirmed_budget, RangeRiskTier,
};
use crate::services::novel_import::epub_parser::parse_epub;
use crate::services::novel_import::extractor::run_extraction_job;
use crate::services::novel_import::merger::{
    collect_forbidden_secret_aliases, merge_chunk_extractions, ChunkExtraction,
    RawCharacterExtract, RawItemExtract, RawLocationExtract, RawPlotEventExtract,
    RawPowerSystemExtract, SecretIdentityMention,
};
use crate::services::novel_import::synthesizer::{audit_secret_identity_leaks, derive_initial_locks};
use crate::services::novel_import::txt_parser::parse_txt;
use crate::services::novel_import::sanitize_file_basename;
use crate::services::world_model::modules::LockTarget;

fn sample_chinese_novel(chapter_count: usize, body_repeat: usize) -> String {
    let mut text = String::new();
    text.push_str("第一卷 初入江湖\n\n");
    let para = "山间晨雾缭绕，青石小路蜿蜒通向七玄门山腰。韩立背着药篓，默默运转体内微弱的长春功真气，警惕地打量着四周密林深处。";
    for i in 1..=chapter_count {
        text.push_str(&format!("第{i}章 山门风云{i}\n"));
        for _ in 0..body_repeat {
            text.push_str(para);
            text.push('\n');
        }
        text.push('\n');
    }
    text
}

#[test]
fn txt_parser_handles_five_chinese_encodings_and_20mb_fast_index() {
    let novel = sample_chinese_novel(12, 4);

    // 1. UTF-8
    let p_utf8 = parse_txt("fanren.txt", novel.as_bytes()).unwrap();
    assert_eq!(p_utf8.source_encoding, "UTF-8");
    assert_eq!(p_utf8.chapters.len(), 12);
    assert!(p_utf8.chapters[0].title.contains("第1章"));
    assert_eq!(p_utf8.chapters[0].volume.as_deref(), Some("第一卷 初入江湖"));

    // 2. UTF-8 BOM
    let mut bom_bytes = vec![0xEF, 0xBB, 0xBF];
    bom_bytes.extend_from_slice(novel.as_bytes());
    let p_bom = parse_txt("fanren.txt", &bom_bytes).unwrap();
    assert_eq!(p_bom.source_encoding, "UTF-8-BOM");
    assert_eq!(p_bom.chapters.len(), 12);

    // 3. UTF-16LE with BOM
    let mut u16le = vec![0xFF, 0xFE];
    for unit in novel.encode_utf16() {
        u16le.extend_from_slice(&unit.to_le_bytes());
    }
    let p_le = parse_txt("fanren.txt", &u16le).unwrap();
    assert_eq!(p_le.source_encoding, "UTF-16LE");
    assert_eq!(p_le.chapters.len(), 12);
    assert!(p_le.chapters[0].text.contains("韩立背着药篓"));

    // 4. UTF-16BE with BOM
    let mut u16be = vec![0xFE, 0xFF];
    for unit in novel.encode_utf16() {
        u16be.extend_from_slice(&unit.to_be_bytes());
    }
    let p_be = parse_txt("fanren.txt", &u16be).unwrap();
    assert_eq!(p_be.source_encoding, "UTF-16BE");
    assert_eq!(p_be.chapters.len(), 12);
    assert!(p_be.chapters[11].text.contains("长春功"));

    // 5. GBK / GB18030
    let (gb_cow, _, had_unmappable) = GB18030.encode(&novel);
    assert!(!had_unmappable);
    let p_gb = parse_txt("fanren.txt", gb_cow.as_ref()).unwrap();
    assert_eq!(p_gb.source_encoding, "GB18030");
    assert_eq!(p_gb.chapters.len(), 12);
    assert!(p_gb.chapters[0].text.contains("七玄门山腰"));

    // 6. 文件名清洗（严禁落库本机绝对路径）
    assert_eq!(sanitize_file_basename(r"C:\Users\alice\Books\诡秘之主.epub"), "诡秘之主.epub");

    // 7. 20MB 超长中文 TXT 本地索引性能验证
    let base_chunk = sample_chinese_novel(5, 25);
    let repeat_times = (20 * 1024 * 1024) / base_chunk.len() + 1;
    let mut big_novel = String::with_capacity(21 * 1024 * 1024);
    for _ in 0..repeat_times {
        big_novel.push_str(&base_chunk);
    }
    assert!(big_novel.len() >= 20 * 1024 * 1024);
    let started = Instant::now();
    let parsed_big = parse_txt("giant.txt", big_novel.as_bytes()).unwrap();
    let elapsed_ms = started.elapsed().as_millis();
    assert!(parsed_big.chapters.len() >= 100);
    assert!(
        elapsed_ms < 2_500,
        "20MB TXT 本地索引应在短时间内完成（debug 模式预算 <2500ms），实际 {elapsed_ms}ms"
    );
}

fn build_zip_bytes(entries: &[(&str, &[u8], CompressionMethod)]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        for (name, data, method) in entries {
            let opts = SimpleFileOptions::default().compression_method(*method);
            writer.start_file(*name, opts).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }
    cursor.into_inner()
}

#[test]
fn epub_parser_extracts_toc_and_blocks_zip_slip_and_zip_bomb() {
    // 1. 合法 EPUB 解析（含相对路径、HTML 实体与 toc.ncx 标题对齐）
    let container = br#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;
    let opf = r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>诡秘之主节选</dc:title>
    <dc:creator>爱潜水的乌贼</dc:creator>
  </metadata>
  <manifest>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="c1" href="Text/ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine toc="ncx"><itemref idref="c1"/></spine>
</package>"#
        .as_bytes();
    let ncx = r#"<?xml version="1.0" encoding="utf-8"?>
<ncx><navMap><navPoint id="n1"><navLabel><text>第一章 绯红</text></navLabel><content src="Text/ch1.xhtml"/></navPoint></navMap></ncx>"#
        .as_bytes();
    let ch1 = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><style>.a{color:red}</style></head>
<body><h1>绯红</h1><p>&ldquo;痛！&rdquo;克莱恩&nbsp;莫雷蒂捂着额头坐起&#x3000;看见窗外绯红的满月。</p></body></html>"#
        .as_bytes();

    let good_epub = build_zip_bytes(&[
        ("META-INF/container.xml", container, CompressionMethod::Deflated),
        ("OEBPS/content.opf", opf, CompressionMethod::Deflated),
        ("OEBPS/toc.ncx", ncx, CompressionMethod::Deflated),
        ("OEBPS/Text/ch1.xhtml", ch1, CompressionMethod::Deflated),
    ]);
    let parsed = parse_epub("lotm.epub", &good_epub).unwrap();
    assert_eq!(parsed.title, "诡秘之主节选");
    assert_eq!(parsed.author.as_deref(), Some("爱潜水的乌贼"));
    assert_eq!(parsed.chapters.len(), 1);
    assert_eq!(parsed.chapters[0].title, "第一章 绯红");
    assert!(parsed.chapters[0].text.contains("“痛！”克莱恩 莫雷蒂"));
    assert!(!parsed.chapters[0].text.contains("color:red"));

    // 2. 路径穿越 ../../evil 100% 拦截
    let evil_slip = build_zip_bytes(&[
        ("META-INF/container.xml", container, CompressionMethod::Deflated),
        ("../../evil.txt", b"pwned", CompressionMethod::Deflated),
    ]);
    let slip_err = parse_epub("evil.epub", &evil_slip).unwrap_err();
    assert!(slip_err.contains("路径穿越"), "应拦截 ../../ 路径穿越，实际：{slip_err}");

    // 3. Zip Bomb（单个条目解压超过 32MB，用高压缩全零字节极小体积触发）100% 拦截
    let bomb_payload = vec![b'0'; 33 * 1024 * 1024];
    let evil_bomb = build_zip_bytes(&[
        ("META-INF/container.xml", container, CompressionMethod::Deflated),
        ("OEBPS/bomb.xhtml", &bomb_payload, CompressionMethod::Deflated),
    ]);
    let bomb_err = parse_epub("bomb.epub", &evil_bomb).unwrap_err();
    assert!(bomb_err.contains("32MB"), "应拦截超 32MB Zip Bomb，实际：{bomb_err}");
}

#[test]
fn budget_gate_blocks_unconfirmed_and_over_500k_and_resumes_chunks_with_zero_rework() {
    // 1. 门控一：超 50 万字红色硬拦截；门控二：无确认预算 100% 拒止
    let huge_novel = sample_chinese_novel(60, 175); // ~56 万字 > 50 万字硬上限
    let parsed_huge = parse_txt("huge.txt", huge_novel.as_bytes()).unwrap();
    let all_idx: Vec<usize> = parsed_huge.chapters.iter().map(|c| c.index).collect();
    let huge_est = estimate_budget(&parsed_huge.chapters, &all_idx).unwrap();
    assert!(huge_est.blocked);
    assert_eq!(huge_est.risk_tier, RangeRiskTier::RedBlocked);
    assert!(validate_confirmed_budget(&huge_est, Some(999_999_999)).is_err());

    let small_est = estimate_budget(&parsed_huge.chapters, &[1, 2]).unwrap();
    assert!(!small_est.blocked);
    assert!(validate_confirmed_budget(&small_est, None).is_err(), "未确认预算必须 100% 拒止");
    assert!(validate_confirmed_budget(&small_est, Some(0)).is_err());

    // 2. 断点续跑 + 115% 熔断测试（本地回环 Mock LLM）
    let tmp = std::env::temp_dir().join(format!("yidian-novel-resume-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    bootstrap_database(&tmp).unwrap();

    // 构造 3 个分块量级的小说（~28,000 字）
    let mid_novel = sample_chinese_novel(6, 75);
    let job_id = {
        let mut conn = Connection::open(&tmp).unwrap();
        let reg = parse_and_register_job(&conn, "fanren.txt", mid_novel.as_bytes()).unwrap();
        let selected: Vec<usize> = reg.toc.iter().map(|c| c.index).collect();
        let input = StartExtractionInput {
            job_id: reg.job_id,
            selected_chapters: selected,
            entry_chapter_index: Some(6),
            confirmed_budget_tokens: Some(reg.default_budget.recommended_budget_tokens),
        };
        prepare_chunks_for_extraction(&mut conn, &input).unwrap();
        reg.job_id
    };

    let call_counter = Arc::new(AtomicUsize::new(0));
    let counter_clone = call_counter.clone();
    // Mock 服务：第 1 次正常返回，第 2 次故意返回 HTTP 500 模拟断网，第 3+ 次正常返回
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for _ in 0..6 {
            let Ok((mut stream, _)) = listener.accept() else { break };
            let _ = stream.set_read_timeout(Some(Duration::from_millis(1500)));
            let mut req_bytes = Vec::new();
            let mut buf = [0u8; 8192];
            let mut header_end: Option<usize> = None;
            let mut content_len: usize = 0;
            while let Ok(read_n) = stream.read(&mut buf) {
                if read_n == 0 {
                    break;
                }
                req_bytes.extend_from_slice(&buf[..read_n]);
                if header_end.is_none() {
                    if let Some(pos) = req_bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                        let end = pos + 4;
                        header_end = Some(end);
                        let headers = String::from_utf8_lossy(&req_bytes[..pos]);
                        for line in headers.lines() {
                            if let Some((k, v)) = line.split_once(':') {
                                if k.trim().eq_ignore_ascii_case("content-length") {
                                    content_len = v.trim().parse::<usize>().unwrap_or(0);
                                }
                            }
                        }
                    }
                }
                if let Some(end) = header_end {
                    if req_bytes.len() >= end + content_len {
                        break;
                    }
                }
            }
            let n = counter_clone.fetch_add(1, Ordering::SeqCst) + 1;
            if n == 2 {
                let err_resp = "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\nConnection: close\r\n\r\nfail";
                let _ = stream.write_all(err_resp.as_bytes());
                let _ = stream.flush();
                continue;
            }
            let payload = json!({
                "choices": [{
                    "message": {
                        "content": json!({
                            "summary": "韩立在七玄门修炼长春功。",
                            "characters": [{
                                "name": "韩立",
                                "role": "七玄门弟子",
                                "description": "皮肤黝黑的少年。",
                                "publicAliases": ["二愣子"],
                                "secretIdentities": [{
                                    "alias": "厉飞雨假名",
                                    "revealChapterIndex": 15,
                                    "evidenceQuote": "后世行走修仙界借用好友之名",
                                    "isCovertDisguise": true
                                }],
                                "agenda": "稳健修炼保命",
                                "firstLocation": "七玄门",
                                "isProtagonistCandidate": true
                            }],
                            "locations": [{"name": "七玄门", "description": "山中宗门", "connectedTo": ["神手谷"]}],
                            "items": [{"name": "神秘小瓶", "description": "墨绿色小瓶", "holderOrLocation": "韩立", "category": "法宝"}],
                            "plotEvents": [{"title": "墨大夫图谋", "chapterIndex": 10, "summary": "暗中布局夺舍", "isCrisisOrSecret": true, "involvedActors": ["韩立"]}],
                            "powerSystem": {"genreHint": "凡人修仙", "tiers": ["炼气一层", "炼气二层"], "abilities": ["长春功"], "currencies": ["下品灵石"], "vitals": ["灵力", "气血"]}
                        }).to_string()
                    }
                }],
                "usage": {"prompt_tokens": 1200, "completion_tokens": 400}
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                payload.len(),
                payload
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    });

    let model = ResolvedModelConfig {
        name: "mock-extractor".into(),
        provider: Some("loopback".into()),
        api_url: format!("http://127.0.0.1:{}/v1", addr.port()),
        api_key: None,
        protocol: Some("openai-chat".into()),
        network_mode: Some("DIRECT".into()),
        max_tokens: None,
        thinking_mode: None,
    };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();

    // 第一次运行：第 1 块成功落库 DONE，第 2 块因 500 失败中断
    let run1 = rt
        .block_on(run_extraction_job(&tmp, job_id, 6, &model, Path::new("unused.key"), &mut |_| {}))
        .unwrap();
    assert_eq!(run1.status, "FAILED");
    assert_eq!(run1.completed_chunks, 1);

    // 断点续跑：已完成的第 1 块调用次数为 0，仅跑剩余分块！
    let before_resume_calls = call_counter.load(Ordering::SeqCst);
    let run2 = rt
        .block_on(run_extraction_job(&tmp, job_id, 6, &model, Path::new("unused.key"), &mut |_| {}))
        .unwrap();
    let resume_calls = call_counter.load(Ordering::SeqCst) - before_resume_calls;
    assert_eq!(run2.status, "READY_PREVIEW");
    assert_eq!(resume_calls, run1.total_chunks - 1, "断点续跑绝不可重复调用已 DONE 分块");
    let merged = run2.merged_knowledge.expect("归并结果必须持久化");
    assert_eq!(merged.power_system.genre_preset, "XIANXIA_CULTIVATION");

    // 3. 验证 115% 熔断：人为调低预算并用新未完成分块触发 PAUSED_BUDGET，再上调预算恢复
    {
        let conn = Connection::open(&tmp).unwrap();
        conn.execute("UPDATE NovelImportChunk SET status='PENDING' WHERE jobId=?1 AND chunkIndex=0", [job_id]).unwrap();
        conn.execute("UPDATE NovelImportJob SET maxTokenBudget=1000, usedInputTokens=1000, usedOutputTokens=200, status='PARSED' WHERE id=?1", [job_id]).unwrap();
    }
    let paused = rt
        .block_on(run_extraction_job(&tmp, job_id, 6, &model, Path::new("unused.key"), &mut |_| {}))
        .unwrap();
    assert_eq!(paused.status, "PAUSED_BUDGET");
    assert!(paused.paused_for_budget);
    assert_eq!(paused.llm_calls_made, 0, "触发 115% 熔断前不得继续发 LLM 请求");

    {
        let conn = Connection::open(&tmp).unwrap();
        let raised = raise_budget_with_conn(&conn, job_id, 50_000).unwrap();
        assert_eq!(raised.max_token_budget, 50_000);
    }

    drop(server);
    let _ = std::fs::remove_file(&tmp);
}

#[test]
fn secret_identity_isolation_merger_and_independent_cache_cleanup() {
    // 构造《诡秘之主》分块抽取样本：克莱恩·莫雷蒂（公开别名「小克」，秘密马甲「愚者」「周明瑞」）
    let ext = ChunkExtraction {
        summary: "克莱恩在廷根市醒来，加入值夜者小队。".into(),
        characters: vec![RawCharacterExtract {
            name: "克莱恩·莫雷蒂".into(),
            role: "值夜者文职".into(),
            description: "瘦削的年轻历史系毕业生，暗藏愚者身份。".into(),
            public_aliases: vec!["小克".into(), "愚者".into()], // 模拟 LLM 误把秘密马甲写进 publicAliases！
            secret_identities: vec![
                SecretIdentityMention {
                    alias: "愚者".into(),
                    reveal_chapter_index: Some(25),
                    evidence_quote: "灰雾之上的塔罗会主导者".into(),
                    is_covert_disguise: true,
                },
                SecretIdentityMention {
                    alias: "周明瑞".into(),
                    reveal_chapter_index: None,
                    evidence_quote: "地球穿越者原名".into(),
                    is_covert_disguise: true,
                },
            ],
            agenda: "寻找回家的方法".into(),
            first_location: Some("佐特兰街".into()),
            is_protagonist_candidate: true,
        }],
        locations: vec![RawLocationExtract {
            name: "佐特兰街".into(),
            description: "黑荆棘安保公司所在地。".into(),
            connected_to: vec!["水仙花街".into()],
        }],
        items: vec![RawItemExtract {
            name: "封印物2-049".into(),
            description: "木偶状危险封印物。".into(),
            holder_or_location: Some("佐特兰街".into()),
            category: "封印物".into(),
        }],
        plot_events: vec![
            RawPlotEventExtract {
                title: "入职黑荆棘".into(),
                chapter_index: 5,
                summary: "成为值夜者文职。".into(),
                is_crisis_or_secret: false,
                involved_actors: vec!["克莱恩·莫雷蒂".into()],
            },
            RawPlotEventExtract {
                title: "瑞尔·比伯笔记本危机".into(),
                chapter_index: 18,
                summary: "安提哥努斯家族笔记引发失控。".into(),
                is_crisis_or_secret: true,
                involved_actors: vec!["克莱恩·莫雷蒂".into()],
            },
        ],
        power_system: RawPowerSystemExtract {
            genre_hint: "诡秘悬疑".into(),
            tiers: vec!["序列9·占卜家".into(), "序列8·小丑".into()],
            abilities: vec!["灵视".into()],
            currencies: vec!["金镑".into(), "苏勒".into(), "便士".into()],
            vitals: vec!["理智".into(), "灵性".into()],
        },
    };

    let merged = merge_chunk_extractions("诡秘之主", 10, &[ext]);
    assert_eq!(merged.power_system.genre_preset, "ELDRITCH_HORROR");
    assert!(merged.power_system.recommended_modules.dice);
    assert!(merged.power_system.recommended_modules.sheets);

    let klein = &merged.characters[0];
    assert!(klein.public_aliases.contains(&"小克".to_string()));
    assert!(!klein.public_aliases.contains(&"愚者".to_string()), "秘密马甲绝不可混入公开 aliases");
    assert!(!klein.description.contains("愚者"), "秘密马甲绝不可残留在公开 description");
    assert_eq!(klein.secret_identities.len(), 2);

    // 验证切入章分水岭：第 5 章 -> BACKGROUND，第 18 章 -> DIRECTOR_ARC
    assert_eq!(merged.plot_arcs[0].phase, "BACKGROUND");
    assert_eq!(merged.plot_arcs[1].phase, "DIRECTOR_ARC");

    // 验证后置防剧透审计器：公开字段泄露 -> 100% 拦下；仅放在 secrets & agenda -> 0 告警
    let forbidden = collect_forbidden_secret_aliases(&merged);
    let leaky_draft = json!({
        "world": {"name": "廷根夜巡", "summary": "关于愚者的调查", "secrets": ["周明瑞穿越而来"]},
        "model": {"entities": [{"key": "klein", "name": "克莱恩", "aliases": ["小克", "愚者"], "description": "历史系毕业生", "profile": {"role": "文职", "biography": "来自地球的周明瑞", "agenda": "隐瞒愚者身份"}}]},
        "chapter": {"opening": "晨雾中愚者醒来。"}
    });
    let leaks = audit_secret_identity_leaks(&leaky_draft, &forbidden);
    assert!(leaks.len() >= 4, "应捕获全部公开泄露位置，实际: {:?}", leaks);

    let clean_draft = json!({
        "world": {"name": "廷根夜巡", "summary": "蒸汽与机械时代的非凡调查", "secrets": ["克莱恩真实身份为穿越者周明瑞，亦是灰雾之上的愚者"]},
        "model": {
            "entities": [{"key": "klein", "name": "克莱恩", "aliases": ["小克"], "description": "年轻的历史系毕业生", "profile": {"role": "文职", "biography": "来自霍伊大学", "agenda": "隐瞒愚者与周明瑞身份"}}],
            "modules": {
                "attributes": {"defs": [{"key": "inspiration"}]},
                "sheets": {"defs": [{"key": "world_dossier", "initialRows": [{"id": "sheet_row_1"}]}]}
            }
        },
        "chapter": {"opening": "晨雾漫过水仙花街。"}
    });
    assert!(audit_secret_identity_leaks(&clean_draft, &forbidden).is_empty());

    // 验证初始锁定推导
    let mut locked_merged = merged.clone();
    locked_merged.power_system.locked = true;
    if let Some(r) = locked_merged.custom_sheets.first_mut() {
        r.locked = true;
    }
    let derived_locks = derive_initial_locks(&clean_draft, &locked_merged);
    assert!(derived_locks.contains(&LockTarget::Attribute { key: "inspiration".into() }));
    assert!(derived_locks.contains(&LockTarget::SheetRow { sheet: "world_dossier".into(), row_id: "sheet_row_1".into() }));

    // 验证独立清理语义：清缓存不删已建世界，删世界不清导入缓存
    let mut conn = open_ephemeral_database().unwrap();
    conn.execute(
        "INSERT INTO Worldbook (name, sourceType, rawDefinition) VALUES ('廷根夜巡', 'WORLD_MODEL', '{}')",
        [],
    )
    .unwrap();
    let wb_id = conn.last_insert_rowid();
    let reg = parse_and_register_job(&conn, "lotm.txt", sample_chinese_novel(2, 4).as_bytes()).unwrap();
    conn.execute("UPDATE NovelImportJob SET createdWorldbookId=?2 WHERE id=?1", [reg.job_id, wb_id]).unwrap();

    // 删除世界仅置空 createdWorldbookId，不删 NovelImportJob
    crate::commands::world_modeling::worldbook::delete_worldbook_with_conn(&conn, wb_id).unwrap();
    let detail = get_job_detail_with_conn(&conn, reg.job_id).unwrap();
    assert!(detail.summary.created_worldbook_id.is_none());

    // 清理缓存仅删 NovelImportJob，不影响其他世界
    conn.execute("INSERT INTO Worldbook (name, sourceType, rawDefinition) VALUES ('另一个世界', 'WORLD_MODEL', '{}')", []).unwrap();
    let other_wb = conn.last_insert_rowid();
    assert_eq!(clear_cache_with_conn(&mut conn, Some(reg.job_id)).unwrap(), 1);
    let still_exists: i64 = conn.query_row("SELECT COUNT(*) FROM Worldbook WHERE id=?1", [other_wb], |r| r.get(0)).unwrap();
    assert_eq!(still_exists, 1);
}
