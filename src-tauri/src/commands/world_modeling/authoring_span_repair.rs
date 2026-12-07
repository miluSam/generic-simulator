//! 作者核验指出的具体原文，只改这些片段，不让作者整份重写。
//!
//! 风脊站共创三十多轮：核验每次都给出「哪个字段、哪段原文、为什么」，作者却整章重写，改掉一处又在
//! 别处写回，或把后面章节的线索挪到前面。这里把核验的发现交给一次小调用，只返回逐句替换；宿主把
//! 替换应用到草案里所有逐字出现该原文的地方（调查材料与解答计划的材料、答案的值与引用须保持一致），
//! 再走完整的本地检查与核验。替换不了（原文不在草案里、替换为空）的条目原样跳过，不猜。
use super::*;

pub(super) const SKILL_KEY: &str = "story.authoring_span_repair";

const SYSTEM: &str = r#"你是世界草案的措辞修订员。作者核验已经逐条指出草案里不合规的原文（quote）和理由（reason）。
只修改这些原文片段本身：给出替换后的句子，保留原意与上下文衔接，只去掉超出材料的部分——把身份、成因、确定性、时间判断改回可见特征、待核实或人物说法的归属；把旧观察写成现在仍然如此的，改成「先前看到」；把未证实的事写成事实的，改成「看样子」「还说不准」或注明是谁说的。
不新增事实、人物、物品、地点或线索，不删掉线索本身，不改其它句子。若材料里的某句话被改，答案里引用它的 quote 与 value 也要一致：分别为它们各写一条替换。
只输出一个 JSON 对象：{"edits":[{"quote":"草案中逐字出现的原文","replacement":"替换后的文字"}]}。quote 必须是草案里逐字存在的连续原文，可以比核验给的片段稍长以便语句通顺。开场或公开文字提前写出了玩家此刻还不知道的事（还没听到的话、还没取得的材料、还没发生的安排），改写仍会留下这件事时，只有当该字段至少有两句完整句子、且被删那句不含玩家此刻所在地点与场景锚点、删后仍留有完整句子时，才可把整句删掉（quote 写含句末。！？的整句，replacement 写空字符串）；单句字段或含当前地点锚点的句子禁止整句删空，必须改写为只保留此刻所在地点、可见景物与待办意图。其它情况 replacement 不能为空。"#;

/// 一次替换：草案里所有逐字出现 `quote` 的字符串都换成 `replacement`（规则字段除外）。
fn replace_everywhere(value: &mut Value, quote: &str, replacement: &str) -> usize {
    replace_everywhere_at(value, None, quote, replacement)
}

fn replace_everywhere_at(value: &mut Value, path_hint: Option<&str>, quote: &str, replacement: &str) -> usize {
    match value {
        Value::String(text) if text.contains(quote) => {
            let candidate = crate::services::world_model::draft::replace_without_echo(text, quote, replacement);
            if crate::services::world_model::draft::can_apply_span_replacement(path_hint, text, &candidate, replacement, &[])
                && candidate != *text
            {
                *text = candidate;
                1
            } else {
                0
            }
        }
        Value::Array(items) => items.iter_mut().map(|item| replace_everywhere_at(item, path_hint, quote, replacement)).sum(),
        Value::Object(map) => map
            .iter_mut()
            .filter(|(key, _)| !["worldSkillBlueprint", "actionTemplates", "payloadSchema"].contains(&key.as_str()))
            .map(|(key, item)| {
                let next_hint = match key.as_str() {
                    "opening" | "taskContext" | "prose" => Some("/opening"),
                    _ => path_hint,
                };
                replace_everywhere_at(item, next_hint, quote, replacement)
            })
            .sum(),
        _ => 0,
    }
}

/// 应用模型给出的替换，返回改动的条数。只接受草案里逐字存在、替换非空且确有变化的条目。
pub(super) fn apply_span_edits(draft: &mut Value, edits: &Value) -> usize {
    apply_span_edits_with(draft, edits, &replace_everywhere)
}

/// 同上，替换落在哪些位置由草案结构决定（新模型只改文字字段）
pub(crate) fn apply_span_edits_with(draft: &mut Value, edits: &Value, replace: &dyn Fn(&mut Value, &str, &str) -> usize) -> usize {
    let Some(edits) = edits["edits"].as_array() else { return 0 };
    let mut applied = 0;
    for edit in edits {
        let (Some(quote), Some(replacement)) = (edit["quote"].as_str(), edit["replacement"].as_str()) else { continue };
        let (quote, replacement) = (quote.trim(), replacement.trim());
        // 空替换只用来删掉完整的一句（开场提前写了玩家还不知道的事）
        let whole_sentence = quote.chars().count() >= 6 && quote.ends_with(['。', '！', '？']);
        if quote.chars().count() < 2 || (replacement.is_empty() && !whole_sentence) || quote == replacement {
            continue;
        }
        if replace(draft, quote, replacement) > 0 {
            applied += 1;
        }
    }
    applied
}

/// 只把与发现相关的部分交给模型：发现本身与草案（草案按原样给出，便于逐字引用）。
pub(super) async fn repair_reviewed_spans(
    connection: &mut Connection,
    model: &ResolvedModelConfig,
    encryption_key_path: &Path,
    draft: &Value,
    findings: &[Value],
) -> Result<(Value, usize), String> {
    repair_reviewed_spans_with(connection, model, encryption_key_path, draft, findings, &apply_span_edits).await
}

/// 同上，修订结果用给定的方式应用到草案
pub(crate) async fn repair_reviewed_spans_with(
    connection: &mut Connection,
    model: &ResolvedModelConfig,
    encryption_key_path: &Path,
    draft: &Value,
    findings: &[Value],
    apply: &(dyn Fn(&mut Value, &Value) -> usize + Sync),
) -> Result<(Value, usize), String> {
    repair_reviewed_spans_scoped(connection, None, model, encryption_key_path, draft, findings, apply).await
}

pub(crate) async fn repair_reviewed_spans_scoped(
    connection: &mut Connection,
    scope: Option<(i64, i64)>,
    model: &ResolvedModelConfig,
    encryption_key_path: &Path,
    draft: &Value,
    findings: &[Value],
    apply: &(dyn Fn(&mut Value, &Value) -> usize + Sync),
) -> Result<(Value, usize), String> {
    let mut plan = draft.clone();
    for key in ["worldSkillBlueprint", "actionTemplates", "payloadSchema"] {
        if let Some(map) = plan.as_object_mut() {
            map.remove(key);
        }
    }
    let input = json!({"findings": findings, "draft": plan});
    let messages = vec![
        json!({"role":"system","content":SYSTEM}),
        json!({"role":"user","content":input.to_string()}),
    ];
    let params = worldbuilding_json_params(model, None)?;
    let mut receipt = WorldbuildingCallReceipt {
        prompt: serde_json::to_string(&messages).map_err(|_| "序列化措辞修订请求失败")?,
        response: None,
        input_tokens: None,
        output_tokens: None,
        failure: None,
    };
    let started = Instant::now();
    let called = call_openai_compatible_model_observed(model, messages, params, encryption_key_path).await;
    let result = match called {
        Err(error) => {
            if let Some(response) = error.response {
                receipt.response = Some(response.content);
                receipt.input_tokens = response.prompt_tokens;
                receipt.output_tokens = response.completion_tokens;
            }
            let message = safe_worldbuilding_provider_error(&error.message);
            receipt.failure = Some(WorldbuildingCallFailure::Provider(message.clone()));
            Err(format!("措辞修订未完成：{message}"))
        }
        Ok(response) => {
            receipt.response = Some(response.content.clone());
            receipt.input_tokens = response.prompt_tokens;
            receipt.output_tokens = response.completion_tokens;
            match extract_json_payload(&response.content) {
                Ok(edits) => {
                    let mut repaired = draft.clone();
                    let applied = apply(&mut repaired, &edits);
                    if applied == 0 {
                        receipt.failure = Some(WorldbuildingCallFailure::Output);
                    }
                    Ok((repaired, applied))
                }
                Err(_) => {
                    receipt.failure = Some(WorldbuildingCallFailure::Json);
                    Err("措辞修订返回的格式无效".into())
                }
            }
        }
    };
    receipt.save_scoped(connection, scope, model, started.elapsed().as_millis() as i64, SKILL_KEY, 1, Some("AUTHORING_REVIEW"))?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_apply_everywhere_the_exact_text_appears_and_never_touch_rules() {
        let mut draft = json!({
            "initialQuest":{"objectives":[{"authoredFinding":{"content":"字迹和前一页明显不同，换了个人写，没有署名。"}}],
                "chapter":{"resolution":"空白后换了个人写。","answer":{"values":[{"value":"换了个人写","quote":"换了个人写"}]}}},
            "world":{"answerPlan":{"questions":[{"materials":[{"content":"字迹和前一页明显不同，换了个人写，没有署名。"}]}]}},
            "actionTemplates":[{"labelTemplate":"换了个人写"}]
        });
        let edits = json!({"edits":[
            {"quote":"换了个人写","replacement":"笔画写法也不一样"},
            {"quote":"草案里没有的话","replacement":"随便"},
            {"quote":"没有署名","replacement":""},
            {"quote":" ","replacement":"x"}
        ]});
        assert_eq!(apply_span_edits(&mut draft, &edits), 1);
        let text = draft.to_string();
        assert!(!text.contains("换了个人写，没有署名") && text.matches("笔画写法也不一样").count() == 5, "{text}");
        assert_eq!(draft["initialQuest"]["objectives"][0]["authoredFinding"]["content"],
            draft["world"]["answerPlan"]["questions"][0]["materials"][0]["content"]);
        assert_eq!(draft["actionTemplates"][0]["labelTemplate"], "换了个人写");
        assert_eq!(apply_span_edits(&mut draft, &json!({"edits":"nope"})), 0);
    }

    #[test]
    fn sentence_deletion_floor_blocks_emptying_single_sentence_or_stripping_scene_anchor() {
        // 单句开场禁止整句删空
        let mut single = json!({
            "chapter": {"opening": "林舟站在物理办公室里，陈老师嘱咐他先去拿手电筒。"}
        });
        assert_eq!(
            apply_span_edits(
                &mut single,
                &json!({"edits": [{"quote": "林舟站在物理办公室里，陈老师嘱咐他先去拿手电筒。", "replacement": ""}]})
            ),
            0
        );
        assert_eq!(single["chapter"]["opening"], "林舟站在物理办公室里，陈老师嘱咐他先去拿手电筒。");

        // 新模型草案：第一句含唯一初始地点「物理办公室」时，禁止整句删除丢失场景锚点；但第二句剧透可整句删除
        let mut model_draft = json!({
            "model": {
                "initial": {"location": "office"},
                "entities": [{"key": "office", "kind": "LOCATION", "name": "物理办公室"}]
            },
            "chapter": {
                "opening": "林舟站在物理办公室里，陈老师嘱咐他先核对清单。屋角的器材柜半掩着，桌上摊着登记本。"
            }
        });
        assert_eq!(
            apply_span_edits_with(
                &mut model_draft,
                &json!({"edits": [{"quote": "林舟站在物理办公室里，陈老师嘱咐他先核对清单。", "replacement": ""}]}),
                &crate::services::world_model::draft::replace_in_texts
            ),
            0
        );
        // 保留当前地点锚点的改写正常生效
        assert_eq!(
            apply_span_edits_with(
                &mut model_draft,
                &json!({"edits": [{"quote": "林舟站在物理办公室里，陈老师嘱咐他先核对清单。", "replacement": "林舟站在物理办公室里。"}]}),
                &crate::services::world_model::draft::replace_in_texts
            ),
            1
        );
        assert_eq!(
            model_draft["chapter"]["opening"],
            "林舟站在物理办公室里。屋角的器材柜半掩着，桌上摊着登记本。"
        );
        // 删除不含地点锚点的多余剧透句正常生效
        let mut spoiler_tail = json!({
            "model": {
                "initial": {"location": "office"},
                "entities": [{"key": "office", "kind": "LOCATION", "name": "物理办公室"}]
            },
            "chapter": {
                "opening": "林舟站在物理办公室里，屋角器材柜半掩着。苏晚刚才说手电筒借给了王悦。"
            }
        });
        assert_eq!(
            apply_span_edits_with(
                &mut spoiler_tail,
                &json!({"edits": [{"quote": "苏晚刚才说手电筒借给了王悦。", "replacement": ""}]}),
                &crate::services::world_model::draft::replace_in_texts
            ),
            1
        );
        assert_eq!(spoiler_tail["chapter"]["opening"], "林舟站在物理办公室里，屋角器材柜半掩着。");
    }
}
