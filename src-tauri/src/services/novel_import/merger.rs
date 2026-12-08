//! 多别名实体归并、秘密马甲防剧透物理分流与 6 张结构化暂存表模型（`merger.rs`）。
//!
//! 设计依据：`docs/四维演进架构设计：自由检定、可插拔模块、幕后导演与小说世界包.md` 第 6.3 节。
//! - 两阶段归并（Union-Find）：按规范化名称与 `publicAliases` 将跨分块的人物、地点、物品、功法、暗线归并去重；
//! - **秘密马甲防剧透铁律**：按玩家所选切入章 `entryChapterIndex` 截断——凡在 `entryChapterIndex` 之后揭晓或
//!   明确标记为隐秘伪装的身份，一律物理隔离到 `secretIdentities`（绝不混入 `publicAliases` 与公开简介）；
//! - **6 张可勾选/编辑/初始锁定的结构化暂存表**：
//!   1. `characters`（人物表）
//!   2. `locations`（地点拓扑表）
//!   3. `powerSystem`（境界与模块表）
//!   4. `items`（物品法宝表）
//!   5. `plotArcs`（主线暗线表）
//!   6. `customSheets`（自定义扩展表）

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::services::world_model::modules::EnabledModulesMask;

fn default_true() -> bool {
    true
}

/// 单块 LLM 抽取产出的秘密马甲记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SecretIdentityMention {
    pub alias: String,
    #[serde(default)]
    pub reveal_chapter_index: Option<usize>,
    #[serde(default)]
    pub evidence_quote: String,
    #[serde(default)]
    pub is_covert_disguise: bool,
}

/// 单块抽取的人物条目。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawCharacterExtract {
    pub name: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub public_aliases: Vec<String>,
    #[serde(default)]
    pub secret_identities: Vec<SecretIdentityMention>,
    #[serde(default)]
    pub agenda: String,
    #[serde(default)]
    pub first_location: Option<String>,
    #[serde(default)]
    pub is_protagonist_candidate: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawLocationExtract {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub connected_to: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawItemExtract {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub holder_or_location: Option<String>,
    #[serde(default)]
    pub category: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawPlotEventExtract {
    pub title: String,
    pub chapter_index: usize,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub is_crisis_or_secret: bool,
    #[serde(default)]
    pub involved_actors: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawPowerSystemExtract {
    #[serde(default)]
    pub genre_hint: String,
    #[serde(default)]
    pub tiers: Vec<String>,
    #[serde(default)]
    pub abilities: Vec<String>,
    #[serde(default)]
    pub currencies: Vec<String>,
    #[serde(default)]
    pub vitals: Vec<String>,
}

/// 单个文本块的抽取结果。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChunkExtraction {
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub characters: Vec<RawCharacterExtract>,
    #[serde(default)]
    pub locations: Vec<RawLocationExtract>,
    #[serde(default)]
    pub items: Vec<RawItemExtract>,
    #[serde(default)]
    pub plot_events: Vec<RawPlotEventExtract>,
    #[serde(default)]
    pub power_system: RawPowerSystemExtract,
}

// ---------- 归并后的 6 张结构化暂存表 ----------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StagedCharacter {
    pub id: String,
    pub name: String,
    pub role: String,
    pub description: String,
    pub public_aliases: Vec<String>,
    /// 严格隔离的秘密马甲（仅可进入 world.secrets 与 ActorProfile.agenda，绝不进入公开别名/简介）
    pub secret_identities: Vec<SecretIdentityMention>,
    pub agenda: String,
    #[serde(default)]
    pub initial_location: Option<String>,
    #[serde(default)]
    pub is_protagonist_candidate: bool,
    #[serde(default = "default_true")]
    pub included: bool,
    #[serde(default)]
    pub locked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StagedLocation {
    pub id: String,
    pub name: String,
    pub description: String,
    pub connected_to: Vec<String>,
    #[serde(default = "default_true")]
    pub included: bool,
    #[serde(default)]
    pub locked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StagedPowerModule {
    pub genre_preset: String,
    pub recommended_modules: EnabledModulesMask,
    pub tiers: Vec<String>,
    pub abilities: Vec<String>,
    pub currencies: Vec<String>,
    pub vitals: Vec<String>,
    #[serde(default = "default_true")]
    pub included: bool,
    #[serde(default)]
    pub locked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StagedItem {
    pub id: String,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub holder_or_location: Option<String>,
    pub category: String,
    #[serde(default = "default_true")]
    pub included: bool,
    #[serde(default)]
    pub locked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StagedPlotArc {
    pub id: String,
    pub title: String,
    pub chapter_index: usize,
    pub summary: String,
    /// `BACKGROUND`（1..=K 已发生背景）| `DIRECTOR_ARC`（K+1 之后的后续危机/暗线）
    pub phase: String,
    pub involved_actors: Vec<String>,
    #[serde(default = "default_true")]
    pub included: bool,
    #[serde(default)]
    pub locked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StagedCustomSheetRow {
    pub id: String,
    pub sheet_key: String,
    pub sheet_title: String,
    pub cells: BTreeMap<String, String>,
    #[serde(default = "default_true")]
    pub included: bool,
    #[serde(default)]
    pub locked: bool,
}

/// 归并持久化在 `NovelImportJob.mergedKnowledgeJson` 的完整 6 表中间态（换主角/换切入点直接复用，0 重抽）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergedNovelKnowledge {
    pub book_title: String,
    pub summary: String,
    pub entry_chapter_index: usize,
    pub characters: Vec<StagedCharacter>,
    pub locations: Vec<StagedLocation>,
    pub power_system: StagedPowerModule,
    pub items: Vec<StagedItem>,
    pub plot_arcs: Vec<StagedPlotArc>,
    pub custom_sheets: Vec<StagedCustomSheetRow>,
}

/// 简洁 Union-Find 用于跨分块多别名实体聚类。
struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
        }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            if ra < rb {
                self.parent[rb] = ra;
            } else {
                self.parent[ra] = rb;
            }
        }
    }
}

fn norm_key(s: &str) -> String {
    s.trim().to_lowercase()
}

/// 合并全部文本块抽取结果，按 `entry_chapter_index` 执行马甲防剧透物理分流，并自动推导题材模块预设。
pub(crate) fn merge_chunk_extractions(
    book_title: &str,
    entry_chapter_index: usize,
    extractions: &[ChunkExtraction],
) -> MergedNovelKnowledge {
    // 1. 收集所有人物并用 Union-Find 按规范名 + publicAliases 聚类（绝不用 secretIdentities 合并公开别名！）
    let mut raw_chars: Vec<&RawCharacterExtract> = Vec::new();
    for ext in extractions {
        for c in &ext.characters {
            if !c.name.trim().is_empty() {
                raw_chars.push(c);
            }
        }
    }
    let mut uf = UnionFind::new(raw_chars.len());
    let mut name_owner: BTreeMap<String, usize> = BTreeMap::new();
    for (idx, c) in raw_chars.iter().enumerate() {
        let mut keys = vec![norm_key(&c.name)];
        for a in &c.public_aliases {
            let k = norm_key(a);
            if !k.is_empty() {
                keys.push(k);
            }
        }
        for k in keys {
            if let Some(&prev) = name_owner.get(&k) {
                uf.union(prev, idx);
            } else {
                name_owner.insert(k, idx);
            }
        }
    }

    let mut char_groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for idx in 0..raw_chars.len() {
        let root = uf.find(idx);
        char_groups.entry(root).or_default().push(idx);
    }

    let mut characters = Vec::new();
    for (group_idx, indices) in char_groups.values().enumerate() {
        let primary = raw_chars[indices[0]];
        let primary_name = primary.name.trim().to_string();
        let mut role = String::new();
        let mut description = String::new();
        let mut agenda = String::new();
        let mut initial_location = None;
        let mut is_protagonist_candidate = false;
        let mut public_aliases_set = BTreeSet::new();
        let mut secret_identities: Vec<SecretIdentityMention> = Vec::new();
        let mut secret_alias_norms = BTreeSet::new();

        // 先收集所有秘密马甲，按 entry_chapter_index 截断物理隔离
        for &i in indices {
            let c = raw_chars[i];
            for sec in &c.secret_identities {
                let alias_trimmed = sec.alias.trim();
                if alias_trimmed.is_empty() {
                    continue;
                }
                let is_secret_at_entry = sec.is_covert_disguise
                    || sec.reveal_chapter_index.is_none_or(|rev| rev > entry_chapter_index);
                if is_secret_at_entry {
                    let norm = norm_key(alias_trimmed);
                    if secret_alias_norms.insert(norm) {
                        secret_identities.push(SecretIdentityMention {
                            alias: alias_trimmed.to_string(),
                            reveal_chapter_index: sec.reveal_chapter_index,
                            evidence_quote: sec.evidence_quote.trim().to_string(),
                            is_covert_disguise: true,
                        });
                    }
                } else if norm_key(alias_trimmed) != norm_key(&primary_name) {
                    // 切入章之前已公之于众的身份才允许入公开别名
                    public_aliases_set.insert(alias_trimmed.to_string());
                }
            }
        }

        for &i in indices {
            let c = raw_chars[i];
            if role.is_empty() && !c.role.trim().is_empty() {
                role = c.role.trim().to_string();
            }
            if c.description.trim().chars().count() > description.chars().count() {
                description = c.description.trim().to_string();
            }
            if !c.agenda.trim().is_empty() {
                if !agenda.is_empty() && !agenda.contains(c.agenda.trim()) {
                    agenda.push('；');
                }
                if !agenda.contains(c.agenda.trim()) {
                    agenda.push_str(c.agenda.trim());
                }
            }
            if initial_location.is_none() {
                initial_location = c
                    .first_location
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
            }
            is_protagonist_candidate |= c.is_protagonist_candidate;

            // 把公开称呼并入 public_aliases，同时强力过滤掉任何命中的秘密马甲（防误混入）
            let cand_name = c.name.trim();
            if !cand_name.is_empty()
                && norm_key(cand_name) != norm_key(&primary_name)
                && !secret_alias_norms.contains(&norm_key(cand_name))
            {
                public_aliases_set.insert(cand_name.to_string());
            }
            for alias in &c.public_aliases {
                let a = alias.trim();
                if !a.is_empty()
                    && norm_key(a) != norm_key(&primary_name)
                    && !secret_alias_norms.contains(&norm_key(a))
                {
                    public_aliases_set.insert(a.to_string());
                }
            }
        }

        // 清洗公开简介，防止秘密马甲意外残留在公开 description 中
        for sec in &secret_identities {
            if !sec.alias.is_empty() && description.contains(&sec.alias) {
                description = description.replace(&sec.alias, "某神秘人物");
            }
        }

        characters.push(StagedCharacter {
            id: format!("char_{}", group_idx + 1),
            name: primary_name,
            role: if role.is_empty() { "登场人物".into() } else { role },
            description,
            public_aliases: public_aliases_set.into_iter().collect(),
            secret_identities,
            agenda,
            initial_location,
            is_protagonist_candidate,
            included: true,
            locked: false,
        });
    }

    // 2. 合并地点拓扑
    let mut loc_map: BTreeMap<String, StagedLocation> = BTreeMap::new();
    for ext in extractions {
        for loc in &ext.locations {
            let trimmed = loc.name.trim();
            if trimmed.is_empty() {
                continue;
            }
            let key = norm_key(trimmed);
            let next_id = format!("loc_{}", loc_map.len() + 1);
            let entry = loc_map.entry(key).or_insert_with(|| StagedLocation {
                id: next_id,
                name: trimmed.to_string(),
                description: String::new(),
                connected_to: Vec::new(),
                included: true,
                locked: false,
            });
            if loc.description.trim().chars().count() > entry.description.chars().count() {
                entry.description = loc.description.trim().to_string();
            }
            for conn in &loc.connected_to {
                let c = conn.trim();
                if !c.is_empty() && c != entry.name && !entry.connected_to.iter().any(|x| x == c) {
                    entry.connected_to.push(c.to_string());
                }
            }
        }
    }
    let locations: Vec<StagedLocation> = loc_map.into_values().collect();

    // 3. 合并物品与法宝
    let mut item_map: BTreeMap<String, StagedItem> = BTreeMap::new();
    for ext in extractions {
        for it in &ext.items {
            let trimmed = it.name.trim();
            if trimmed.is_empty() {
                continue;
            }
            let key = norm_key(trimmed);
            let next_id = format!("item_{}", item_map.len() + 1);
            let entry = item_map.entry(key).or_insert_with(|| StagedItem {
                id: next_id,
                name: trimmed.to_string(),
                description: String::new(),
                holder_or_location: None,
                category: if it.category.trim().is_empty() {
                    "关键物件".into()
                } else {
                    it.category.trim().to_string()
                },
                included: true,
                locked: false,
            });
            if it.description.trim().chars().count() > entry.description.chars().count() {
                entry.description = it.description.trim().to_string();
            }
            if entry.holder_or_location.is_none() {
                entry.holder_or_location = it
                    .holder_or_location
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
            }
        }
    }
    let items: Vec<StagedItem> = item_map.into_values().collect();

    // 4. 合并力量体系并自动匹配可插拔模块预设
    let mut tiers = Vec::new();
    let mut abilities = Vec::new();
    let mut currencies = Vec::new();
    let mut vitals = Vec::new();
    let mut genre_hints = Vec::new();
    for ext in extractions {
        let ps = &ext.power_system;
        if !ps.genre_hint.trim().is_empty() {
            genre_hints.push(ps.genre_hint.trim().to_string());
        }
        for t in &ps.tiers {
            let v = t.trim();
            if !v.is_empty() && !tiers.iter().any(|x| x == v) {
                tiers.push(v.to_string());
            }
        }
        for a in &ps.abilities {
            let v = a.trim();
            if !v.is_empty() && !abilities.iter().any(|x| x == v) {
                abilities.push(v.to_string());
            }
        }
        for c in &ps.currencies {
            let v = c.trim();
            if !v.is_empty() && !currencies.iter().any(|x| x == v) {
                currencies.push(v.to_string());
            }
        }
        for vi in &ps.vitals {
            let v = vi.trim();
            if !v.is_empty() && !vitals.iter().any(|x| x == v) {
                vitals.push(v.to_string());
            }
        }
    }
    let (genre_preset, recommended_modules) =
        detect_genre_and_modules(&genre_hints, &tiers, &abilities, &currencies, &vitals);

    let power_system = StagedPowerModule {
        genre_preset,
        recommended_modules,
        tiers,
        abilities,
        currencies,
        vitals,
        included: recommended_modules.any(),
        locked: false,
    };

    // 5. 合并剧情事件与后续暗线（按 entry_chapter_index 切分为 BACKGROUND vs DIRECTOR_ARC）
    let mut plot_arcs = Vec::new();
    let mut seen_plots = BTreeSet::new();
    for ext in extractions {
        for ev in &ext.plot_events {
            let title = ev.title.trim();
            if title.is_empty() || !seen_plots.insert(norm_key(title)) {
                continue;
            }
            let phase = if ev.chapter_index > entry_chapter_index || ev.is_crisis_or_secret {
                "DIRECTOR_ARC"
            } else {
                "BACKGROUND"
            };
            plot_arcs.push(StagedPlotArc {
                id: format!("arc_{}", plot_arcs.len() + 1),
                title: title.to_string(),
                chapter_index: ev.chapter_index,
                summary: ev.summary.trim().to_string(),
                phase: phase.into(),
                involved_actors: ev.involved_actors.clone(),
                included: true,
                locked: false,
            });
        }
    }

    // 6. 自动生成自定义扩展表暂存行（例如诡秘封印物/组织势力简表，仅当推荐启用 sheets 或有足够实体时生成）
    let mut custom_sheets = Vec::new();
    if power_system.recommended_modules.sheets {
        for (idx, it) in items.iter().take(6).enumerate() {
            let mut cells = BTreeMap::new();
            cells.insert("name".into(), it.name.clone());
            cells.insert("category".into(), it.category.clone());
            cells.insert("notes".into(), it.description.clone());
            custom_sheets.push(StagedCustomSheetRow {
                id: format!("sheet_row_{}", idx + 1),
                sheet_key: "world_dossier".into(),
                sheet_title: "世界档案表".into(),
                cells,
                included: true,
                locked: false,
            });
        }
    }

    let summary = extractions
        .iter()
        .map(|e| e.summary.trim())
        .filter(|s| !s.is_empty())
        .take(4)
        .collect::<Vec<_>>()
        .join(" ");

    MergedNovelKnowledge {
        book_title: book_title.trim().to_string(),
        summary: if summary.is_empty() {
            format!("基于《{book_title}》拆解生成的可玩世界。")
        } else {
            summary
        },
        entry_chapter_index,
        characters,
        locations,
        power_system,
        items,
        plot_arcs,
        custom_sheets,
    }
}

fn detect_genre_and_modules(
    genre_hints: &[String],
    tiers: &[String],
    abilities: &[String],
    currencies: &[String],
    vitals: &[String],
) -> (String, EnabledModulesMask) {
    let corpus = format!(
        "{} {} {} {} {}",
        genre_hints.join(" "),
        tiers.join(" "),
        abilities.join(" "),
        currencies.join(" "),
        vitals.join(" ")
    );
    let is_eldritch = ["序列", "魔药", "灵性", "占卜", "理智", "金镑", "苏勒", "便士", "非凡", "克苏鲁", "封印物"]
        .iter()
        .any(|kw| corpus.contains(kw));
    if is_eldritch {
        return ("ELDRITCH_HORROR".into(), EnabledModulesMask::eldritch_preset());
    }
    let is_xianxia = ["炼气", "练气", "筑基", "金丹", "元婴", "灵石", "灵力", "修仙", "功法", "宗门", "筑基期", "真气"]
        .iter()
        .any(|kw| corpus.contains(kw));
    if is_xianxia {
        return ("XIANXIA_CULTIVATION".into(), EnabledModulesMask::xianxia_preset());
    }
    let has_mystery = ["推理", "悬疑", "侦探", "凶案", "检定", "调查"]
        .iter()
        .any(|kw| corpus.contains(kw));
    if has_mystery {
        return (
            "MYSTERY_INVESTIGATION".into(),
            EnabledModulesMask {
                attributes: !tiers.is_empty() || !abilities.is_empty(),
                vitals: !vitals.is_empty(),
                progression: !tiers.is_empty(),
                abilities: !abilities.is_empty(),
                economy: !currencies.is_empty(),
                dice: true,
                sheets: false,
            },
        );
    }
    if !tiers.is_empty() || !abilities.is_empty() || !currencies.is_empty() || !vitals.is_empty() {
        return (
            "CUSTOM_FANTASY".into(),
            EnabledModulesMask {
                attributes: true,
                vitals: !vitals.is_empty(),
                progression: !tiers.is_empty(),
                abilities: !abilities.is_empty(),
                economy: !currencies.is_empty(),
                dice: true,
                sheets: false,
            },
        );
    }
    ("DAILY_SLICE".into(), EnabledModulesMask::default())
}

/// 收集所有被归类为秘密马甲的禁止泄露词列表（供合成后防剧透硬校验器扫描公开文本）。
pub(crate) fn collect_forbidden_secret_aliases(knowledge: &MergedNovelKnowledge) -> Vec<String> {
    let mut set = BTreeSet::new();
    for ch in &knowledge.characters {
        if !ch.included {
            continue;
        }
        for sec in &ch.secret_identities {
            let trimmed = sec.alias.trim();
            if trimmed.chars().count() >= 2 {
                set.insert(trimmed.to_string());
            }
        }
    }
    set.into_iter().collect()
}
