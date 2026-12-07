//! 知识可见性
//!
//! `spec/05-知识可见性与防全知.md` 的 Rust 实现。
//!
//! 核心原则（抄自 Omni-plane 的 memoryVisibility）：
//! **这是信息边界，与检索分数、置信度无关。**
//! 检索到了不等于可以看；置信度高不等于可以说。

use std::collections::{HashMap, HashSet};

/// 事实种类
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FactKind {
    /// 到过某地
    Visited,
    /// 知道某个状态槽的取值
    Slot,
    /// 知道某物在哪
    ItemPlace,
    /// 取得了某段材料
    Material,
    /// 听到了某句话
    Statement,
    /// 见过某个人
    PersonMet,
}

impl FactKind {
    pub fn as_str(self) -> &'static str {
        match self {
            FactKind::Visited => "VISITED",
            FactKind::Slot => "SLOT",
            FactKind::ItemPlace => "ITEM_PLACE",
            FactKind::Material => "MATERIAL",
            FactKind::Statement => "STATEMENT",
            FactKind::PersonMet => "PERSON_MET",
        }
    }
}

/// 知识获得的途径
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LearnedVia {
    Arrived,
    Observed,
    ContentsSeen,
    ItemMoved,
    Revealed,
    Heard,
    Initial,
    Witness,
}

/// 授权途径
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantVia {
    /// 动作效果（Reveal）
    Action,
    /// 在场看到
    Witness,
    /// 别人告诉
    Tell,
    /// 到达即知
    Passive,
    /// 作者初始给
    Author,
}

/// 一条玩家已知的事实
#[derive(Clone, Debug)]
pub struct KnownFact {
    pub fact_kind: FactKind,
    pub fact_key: String,
    pub fact_value: Option<String>,
    pub learned_revision: i64,
    pub learned_turn: i64,
    pub learned_via: LearnedVia,
    pub learned_at_location: Option<String>,
}

/// 授权凭据
#[derive(Clone, Debug)]
pub struct KnowledgeGrant {
    pub subject: String,
    pub target_kind: String,
    pub target_key: String,
    pub grant_via: GrantVia,
    pub source_actor_key: Option<String>,
    pub source_action_id: Option<String>,
    /// ★ 转述时的原文片段，强制非空
    pub evidence_text: Option<String>,
    pub revision: i64,
}

/// 一次知识获得请求
pub struct Claim<'a> {
    pub subject: &'a str,
    pub fact_kind: FactKind,
    pub fact_key: &'a str,
    pub fact_value: Option<&'a str>,
    pub via: LearnedVia,
    pub revision: i64,
    pub turn: i64,
    pub at_location: Option<&'a str>,
    pub grant: Option<GrantInput<'a>>,
}

/// 授权的输入形式
pub struct GrantInput<'a> {
    pub target_kind: &'a str,
    pub target_key: &'a str,
    pub grant_via: GrantVia,
    pub source_actor_key: Option<&'a str>,
    pub source_action_id: Option<&'a str>,
    pub evidence_text: Option<&'a str>,
}

/// 视角
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Audience {
    Narrator,
    Npc(String),
    Player,
    Author,
}

/// 投影结果
#[derive(Clone, Debug, Default)]
pub struct KnowledgeProjection {
    pub visited: Vec<String>,
    pub slots: HashMap<String, String>,
    pub item_places: HashMap<String, String>,
    pub materials: HashSet<String>,
    pub statements: HashSet<String>,
    pub persons_met: HashSet<String>,
}

/// 泄露检测结果
#[derive(Clone, Debug)]
pub struct LeakReport {
    pub kind: LeakKind,
    pub fact_key: String,
    pub detail: String,
}

/// 泄露类型
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeakKind {
    NoGrant,
    UnvisitedState,
    TellWithoutEvidence,
    HiddenSlotLeak,
}

/// 知识库
#[derive(Debug, Default)]
pub struct KnowledgeStore {
    facts: HashMap<(FactKind, String), KnownFact>,
    grants: Vec<KnowledgeGrant>,
}

impl KnowledgeStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// 记录一条知识
    ///
    /// 授权不合法时返回 `Err`，不写入。
    pub fn record(&mut self, claim: Claim) -> Result<(), String> {
        if let Some(grant) = &claim.grant {
            require_grant_valid(grant)?;
        }

        self.facts
            .entry((claim.fact_kind, claim.fact_key.to_string()))
            .or_insert(KnownFact {
                fact_kind: claim.fact_kind,
                fact_key: claim.fact_key.to_string(),
                fact_value: claim.fact_value.map(str::to_string),
                learned_revision: claim.revision,
                learned_turn: claim.turn,
                learned_via: claim.via,
                learned_at_location: claim.at_location.map(str::to_string),
            });

        if let Some(grant) = claim.grant {
            self.grants.push(KnowledgeGrant {
                subject: claim.subject.to_string(),
                target_kind: grant.target_kind.to_string(),
                target_key: grant.target_key.to_string(),
                grant_via: grant.grant_via,
                source_actor_key: grant.source_actor_key.map(str::to_string),
                source_action_id: grant.source_action_id.map(str::to_string),
                evidence_text: grant.evidence_text.map(str::to_string),
                revision: claim.revision,
            });
        }

        Ok(())
    }

    /// 是否存在某条已知
    pub fn has(&self, kind: FactKind, key: &str) -> bool {
        self.facts.contains_key(&(kind, key.to_string()))
    }

    /// 取一条已知
    pub fn get(&self, kind: FactKind, key: &str) -> Option<&KnownFact> {
        self.facts.get(&(kind, key.to_string()))
    }

    /// 按种类列出
    pub fn list_by_kind(&self, kind: FactKind) -> Vec<&KnownFact> {
        let mut list: Vec<&KnownFact> = self
            .facts
            .values()
            .filter(|fact| fact.fact_kind == kind)
            .collect();
        list.sort_by_key(|fact| fact.learned_revision);
        list
    }

    /// 条目数
    pub fn size(&self) -> usize {
        self.facts.len()
    }

    /// 全部授权
    pub fn grants(&self) -> &[KnowledgeGrant] {
        &self.grants
    }

    /// 按视角投影
    ///
    /// NPC 视角需要调用方提供该 NPC 自己的已知事实——
    /// 不传则返回空（不假设他什么都知道）。
    pub fn project(&self, audience: &Audience, npc_facts: &[KnownFact]) -> KnowledgeProjection {
        let facts: Vec<&KnownFact> = match audience {
            Audience::Author => self.facts.values().collect(),
            Audience::Npc(_) => npc_facts.iter().collect(),
            _ => self.facts.values().collect(),
        };

        let mut projection = KnowledgeProjection::default();

        for fact in facts {
            match fact.fact_kind {
                FactKind::Visited => projection.visited.push(fact.fact_key.clone()),
                FactKind::Slot => {
                    if let Some(value) = &fact.fact_value {
                        projection
                            .slots
                            .insert(fact.fact_key.clone(), value.clone());
                    }
                }
                FactKind::ItemPlace => {
                    if let Some(value) = &fact.fact_value {
                        projection
                            .item_places
                            .insert(fact.fact_key.clone(), value.clone());
                    }
                }
                FactKind::Material => {
                    projection.materials.insert(fact.fact_key.clone());
                }
                FactKind::Statement => {
                    projection.statements.insert(fact.fact_key.clone());
                }
                FactKind::PersonMet => {
                    projection.persons_met.insert(fact.fact_key.clone());
                }
            }
        }

        projection
    }

    /// 泄露检测
    ///
    /// `location_keys` 用于区分"地点"与"物件"——
    /// 只有地点才需要"到过"才能知道状态，物件不需要。
    pub fn audit(
        &self,
        hidden_slots: &HashSet<String>,
        location_keys: &HashSet<String>,
    ) -> Vec<LeakReport> {
        let mut reports = Vec::new();

        // ① 无授权
        let granted: HashSet<String> = self
            .grants
            .iter()
            .map(|grant| format!("{}:{}", grant.target_kind, grant.target_key))
            .collect();

        for fact in self.facts.values() {
            let mapped = match fact.fact_kind {
                FactKind::Material => Some("MATERIAL"),
                FactKind::Statement => Some("STATEMENT"),
                FactKind::Slot => Some("SLOT"),
                _ => None,
            };
            if let Some(kind) = mapped {
                if !granted.contains(&format!("{}:{}", kind, fact.fact_key)) {
                    reports.push(LeakReport {
                        kind: LeakKind::NoGrant,
                        fact_key: fact.fact_key.clone(),
                        detail: format!("{} 没有对应的授权记录", fact.fact_kind.as_str()),
                    });
                }
            }
        }

        // ② 未到过某地却知状态
        let visited: HashSet<&String> = self
            .list_by_kind(FactKind::Visited)
            .iter()
            .map(|fact| &fact.fact_key)
            .collect();

        for fact in self.list_by_kind(FactKind::Slot) {
            if let Some((entity, _)) = parse_slot_key(&fact.fact_key) {
                // 只对地点检查"到过没有"；物件没有"到过"的概念
                if !location_keys.contains(entity) {
                    continue;
                }
                if !visited.contains(&entity.to_string()) {
                    reports.push(LeakReport {
                        kind: LeakKind::UnvisitedState,
                        fact_key: fact.fact_key.clone(),
                        detail: format!("知道 {} 的状态，但从没到过那里", entity),
                    });
                }
            }
        }

        // ③ TELL 缺凭据
        for grant in &self.grants {
            if grant.grant_via == GrantVia::Tell {
                if grant
                    .evidence_text
                    .as_ref()
                    .map(|text| text.trim().is_empty())
                    .unwrap_or(true)
                {
                    reports.push(LeakReport {
                        kind: LeakKind::TellWithoutEvidence,
                        fact_key: grant.target_key.clone(),
                        detail: "转述缺少原文片段".to_string(),
                    });
                }
                if grant.source_actor_key.is_none() {
                    reports.push(LeakReport {
                        kind: LeakKind::TellWithoutEvidence,
                        fact_key: grant.target_key.clone(),
                        detail: "转述缺少说话人".to_string(),
                    });
                }
            }
        }

        // ④ HIDDEN 槽泄露
        for fact in self.list_by_kind(FactKind::Slot) {
            if hidden_slots.contains(&fact.fact_key) {
                reports.push(LeakReport {
                    kind: LeakKind::HiddenSlotLeak,
                    fact_key: fact.fact_key.clone(),
                    detail: "HIDDEN 槽出现在可见知识里".to_string(),
                });
            }
        }

        reports
    }
}

/// 校验授权是否合法
pub fn require_grant_valid(grant: &GrantInput) -> Result<(), String> {
    if grant.grant_via == GrantVia::Tell {
        let has_evidence = grant
            .evidence_text
            .map(|text| !text.trim().is_empty())
            .unwrap_or(false);
        if !has_evidence {
            return Err(format!(
                "转述「{}」缺少原文凭据：必须记录说话人原话的片段",
                grant.target_key
            ));
        }
        if grant.source_actor_key.is_none() {
            return Err(format!("转述「{}」必须记录说话人", grant.target_key));
        }
    }

    if grant.grant_via == GrantVia::Action && grant.source_action_id.is_none() {
        return Err(format!("动作取得的「{}」必须记录动作 id", grant.target_key));
    }

    if grant.target_key.trim().is_empty() {
        return Err("授权目标不能为空".to_string());
    }

    Ok(())
}

/// 判断某个字段在某视角下是否可见
///
/// 默认拒绝：没登记的字段一律不可见，避免"忘了配就泄露"。
pub fn is_field_visible(table: &str, column: &str, audience: &Audience) -> bool {
    let allowed: Option<&[&str]> = match (table, column) {
        ("WorldEntityDef", "name") => Some(&["NARRATOR", "NPC", "PLAYER", "AUTHOR"]),
        ("WorldEntityDef", "description") => Some(&["NARRATOR", "NPC", "PLAYER", "AUTHOR"]),
        ("WorldEntityDef", "privateNote") => Some(&["AUTHOR"]),
        ("ActorProfile", "role") => Some(&["NARRATOR", "NPC", "PLAYER", "AUTHOR"]),
        ("ActorProfile", "biography") => Some(&["NARRATOR", "NPC", "PLAYER", "AUTHOR"]),
        ("ActorProfile", "agenda") => Some(&["AUTHOR"]),
        ("ActorProfile", "motivation") => Some(&["PLAYER", "AUTHOR"]),
        ("NpcMoodCurrent", "trust") => Some(&["AUTHOR"]),
        ("NpcMoodCurrent", "moodWord") => Some(&["NARRATOR", "NPC", "PLAYER", "AUTHOR"]),
        _ => None,
    };

    let Some(allowed) = allowed else {
        return false;
    };

    let audience_name = match audience {
        Audience::Narrator => "NARRATOR",
        Audience::Npc(_) => "NPC",
        Audience::Player => "PLAYER",
        Audience::Author => "AUTHOR",
    };

    allowed.contains(&audience_name)
}

/// 构造 slot 的复合键
pub fn slot_fact_key(entity_key: &str, slot_key: &str) -> String {
    format!("{}|{}", entity_key, slot_key)
}

/// 拆解 slot 复合键
pub fn parse_slot_key(fact_key: &str) -> Option<(&str, &str)> {
    let index = fact_key.find('|')?;
    if index == 0 || index >= fact_key.len() - 1 {
        return None;
    }
    Some((&fact_key[..index], &fact_key[index + 1..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试里的"地点"集合
    fn locations() -> HashSet<String> {
        let mut set = HashSet::new();
        set.insert("millroom".to_string());
        set.insert("sluice".to_string());
        set
    }

    fn store_with_player_facts() -> KnowledgeStore {
        let mut store = KnowledgeStore::new();

        store
            .record(Claim {
                subject: "PLAYER",
                fact_kind: FactKind::Visited,
                fact_key: "millroom",
                fact_value: None,
                via: LearnedVia::Arrived,
                revision: 1,
                turn: 1,
                at_location: Some("yard"),
                grant: Some(GrantInput {
                    target_kind: "FACT",
                    target_key: "millroom",
                    grant_via: GrantVia::Witness,
                    source_actor_key: None,
                    source_action_id: None,
                    evidence_text: None,
                }),
            })
            .expect("应成功");

        store
            .record(Claim {
                subject: "PLAYER",
                fact_kind: FactKind::Slot,
                fact_key: "gate|channel",
                fact_value: Some("堵着"),
                via: LearnedVia::Observed,
                revision: 2,
                turn: 2,
                at_location: Some("sluice"),
                grant: Some(GrantInput {
                    target_kind: "SLOT",
                    target_key: "gate|channel",
                    grant_via: GrantVia::Witness,
                    source_actor_key: None,
                    source_action_id: None,
                    evidence_text: None,
                }),
            })
            .expect("应成功");

        store
    }

    #[test]
    fn slot_key_roundtrip() {
        let key = slot_fact_key("gate", "channel");
        assert_eq!(key, "gate|channel");
        let (entity, slot) = parse_slot_key(&key).expect("应能拆解");
        assert_eq!(entity, "gate");
        assert_eq!(slot, "channel");
    }

    #[test]
    fn parse_rejects_bad_keys() {
        assert!(parse_slot_key("no-separator").is_none());
        assert!(parse_slot_key("|channel").is_none());
        assert!(parse_slot_key("gate|").is_none());
    }

    #[test]
    fn record_and_query() {
        let store = store_with_player_facts();
        assert!(store.has(FactKind::Visited, "millroom"));
        assert!(store.has(FactKind::Slot, "gate|channel"));
        assert!(!store.has(FactKind::Visited, "forest"));
        assert_eq!(store.size(), 2);
    }

    #[test]
    fn duplicate_record_keeps_first() {
        let mut store = store_with_player_facts();
        store
            .record(Claim {
                subject: "PLAYER",
                fact_kind: FactKind::Visited,
                fact_key: "millroom",
                fact_value: None,
                via: LearnedVia::Arrived,
                revision: 9,
                turn: 9,
                at_location: Some("millroom"),
                grant: None,
            })
            .expect("应成功");

        let fact = store.get(FactKind::Visited, "millroom").expect("应存在");
        assert_eq!(fact.learned_revision, 1, "重复记录不覆盖");
    }

    #[test]
    fn tell_without_evidence_rejected() {
        let result = require_grant_valid(&GrantInput {
            target_kind: "STATEMENT",
            target_key: "zhoubo-sluice",
            grant_via: GrantVia::Tell,
            source_actor_key: Some("zhoubo"),
            source_action_id: None,
            evidence_text: None,
        });
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("原文凭据"));
    }

    #[test]
    fn tell_without_speaker_rejected() {
        let result = require_grant_valid(&GrantInput {
            target_kind: "STATEMENT",
            target_key: "zhoubo-sluice",
            grant_via: GrantVia::Tell,
            source_actor_key: None,
            source_action_id: None,
            evidence_text: Some("上游那边不干净"),
        });
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("说话人"));
    }

    #[test]
    fn tell_with_full_evidence_passes() {
        assert!(require_grant_valid(&GrantInput {
            target_kind: "STATEMENT",
            target_key: "zhoubo-sluice",
            grant_via: GrantVia::Tell,
            source_actor_key: Some("zhoubo"),
            source_action_id: None,
            evidence_text: Some("上游那边不干净"),
        })
        .is_ok());
    }

    #[test]
    fn action_without_id_rejected() {
        let result = require_grant_valid(&GrantInput {
            target_kind: "MATERIAL",
            target_key: "ledger",
            grant_via: GrantVia::Action,
            source_actor_key: None,
            source_action_id: None,
            evidence_text: None,
        });
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("动作 id"));
    }

    #[test]
    fn empty_target_rejected() {
        let result = require_grant_valid(&GrantInput {
            target_kind: "MATERIAL",
            target_key: "  ",
            grant_via: GrantVia::Witness,
            source_actor_key: None,
            source_action_id: None,
            evidence_text: None,
        });
        assert!(result.is_err());
    }

    #[test]
    fn illegal_grant_blocks_write() {
        let mut store = KnowledgeStore::new();
        let size_before = store.size();

        let result = store.record(Claim {
            subject: "PLAYER",
            fact_kind: FactKind::Statement,
            fact_key: "bad",
            fact_value: None,
            via: LearnedVia::Heard,
            revision: 1,
            turn: 1,
            at_location: None,
            grant: Some(GrantInput {
                target_kind: "STATEMENT",
                target_key: "bad",
                grant_via: GrantVia::Tell,
                source_actor_key: None,
                source_action_id: None,
                evidence_text: None,
            }),
        });

        assert!(result.is_err());
        assert_eq!(store.size(), size_before, "非法授权不该写入");
    }

    #[test]
    fn project_player_view() {
        let store = store_with_player_facts();
        let view = store.project(&Audience::Player, &[]);
        assert!(view.visited.contains(&"millroom".to_string()));
        assert_eq!(
            view.slots.get("gate|channel").map(String::as_str),
            Some("堵着")
        );
    }

    #[test]
    fn project_npc_view_uses_provided_facts() {
        let store = store_with_player_facts();
        let npc_facts = vec![KnownFact {
            fact_kind: FactKind::Visited,
            fact_key: "yard".to_string(),
            fact_value: None,
            learned_revision: 1,
            learned_turn: 1,
            learned_via: LearnedVia::Arrived,
            learned_at_location: Some("yard".to_string()),
        }];

        let view = store.project(&Audience::Npc("zhoubo".to_string()), &npc_facts);
        assert!(view.visited.contains(&"yard".to_string()));
        assert!(
            !view.visited.contains(&"millroom".to_string()),
            "看不到玩家的事实"
        );
    }

    #[test]
    fn project_npc_without_facts_is_empty() {
        let store = store_with_player_facts();
        let view = store.project(&Audience::Npc("zhoubo".to_string()), &[]);
        assert!(view.visited.is_empty(), "不传事实时返回空，不假设全知");
    }

    #[test]
    fn audit_clean_store() {
        let store = store_with_player_facts();
        let reports = store.audit(&HashSet::new(), &locations());
        assert!(reports.is_empty(), "干净的知识库不该有泄露: {:?}", reports);
    }

    #[test]
    fn audit_detects_no_grant() {
        let mut store = KnowledgeStore::new();
        store
            .record(Claim {
                subject: "PLAYER",
                fact_kind: FactKind::Material,
                fact_key: "secret-doc",
                fact_value: None,
                via: LearnedVia::Revealed,
                revision: 1,
                turn: 1,
                at_location: None,
                grant: None,
            })
            .expect("应成功");

        let reports = store.audit(&HashSet::new(), &locations());
        assert!(reports
            .iter()
            .any(|report| report.kind == LeakKind::NoGrant));
    }

    #[test]
    fn audit_detects_unvisited_state() {
        let mut store = KnowledgeStore::new();
        store
            .record(Claim {
                subject: "PLAYER",
                fact_kind: FactKind::Slot,
                fact_key: "millroom|light",
                fact_value: Some("昏暗"),
                via: LearnedVia::Observed,
                revision: 1,
                turn: 1,
                at_location: Some("yard"),
                grant: Some(GrantInput {
                    target_kind: "SLOT",
                    target_key: "millroom|light",
                    grant_via: GrantVia::Witness,
                    source_actor_key: None,
                    source_action_id: None,
                    evidence_text: None,
                }),
            })
            .expect("应成功");

        let reports = store.audit(&HashSet::new(), &locations());
        assert!(reports
            .iter()
            .any(|report| report.kind == LeakKind::UnvisitedState));
    }

    #[test]
    fn audit_detects_hidden_slot() {
        let store = store_with_player_facts();
        let mut hidden = HashSet::new();
        hidden.insert("gate|channel".to_string());

        let reports = store.audit(&hidden, &locations());
        assert!(reports
            .iter()
            .any(|report| report.kind == LeakKind::HiddenSlotLeak));
    }

    #[test]
    fn field_visibility() {
        assert!(is_field_visible(
            "WorldEntityDef",
            "name",
            &Audience::Player
        ));
        assert!(!is_field_visible(
            "WorldEntityDef",
            "privateNote",
            &Audience::Player
        ));
        assert!(is_field_visible(
            "WorldEntityDef",
            "privateNote",
            &Audience::Author
        ));
        assert!(!is_field_visible(
            "ActorProfile",
            "agenda",
            &Audience::Player
        ));
        assert!(is_field_visible(
            "ActorProfile",
            "agenda",
            &Audience::Author
        ));
        assert!(!is_field_visible("Unknown", "unknown", &Audience::Author));
    }
}
