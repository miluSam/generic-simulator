//! 自动试玩（架构重设计阶段 0）：试玩脚本通过调试端口驱动真实界面，这里替它调用默认文字模型扮演玩家。
//! 只在调试构建可用；玩家只看到脚本传来的界面文字，不读任何存档或作者资料。密钥只经应用自身使用。
use std::time::Instant;

use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::State;

use crate::{
    app_state::AppState,
    llm::{call_openai_compatible_model, extract_json_payload, interactive_json_params},
    services::world_runtime::load_default_chat_model,
};

const PLAYER_PROMPT: &str = r#"你在玩一款中文文字冒险游戏，扮演主角。你只能看到下面给出的界面文字。
像一个普通玩家那样，用自然口语写下你接下来要做的事或要说的话：一句，不超过 40 个字。
- 不要照抄按钮上的字；可以问人、看东西、翻找、走动、试着做事，也可以偶尔随口说点感受。
- 对人说话时直接称呼对方（例如「鲁伯，……？」）。
- 界面说你的话对不上、列出了可以做的动作时，从列出的动作里挑一个，原样写出按钮文字。
- 界面显示「这一段已完成」且有「开启下一段剧情」时，写「开启下一段剧情」。
- 不要提到你在玩游戏、界面或按钮。
只输出一个 JSON 对象：{"say":"你的这一句"}"#;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaytestPlayerInput {
    pub worldbook_id: Option<i64>,
    /// 玩家此刻在界面上能看到的文字（正文、本轮结果、下一步提示、可做的动作）
    pub screen: String,
    /// 玩家最近说过的几句，避免原地打转
    #[serde(default)]
    pub recent: Vec<String>,
}

#[tauri::command]
pub async fn playtest_player_line(
    state: State<'_, AppState>,
    input: PlaytestPlayerInput,
) -> Result<String, String> {
    if !cfg!(debug_assertions) {
        return Err("自动试玩只在调试构建中可用".into());
    }
    let screen: String = input.screen.chars().rev().take(6000).collect::<Vec<_>>().into_iter().rev().collect();
    let recent = input.recent.iter().rev().take(8).rev().cloned().collect::<Vec<_>>();
    let paths = state.current_paths()?;
    let model = {
        let connection = Connection::open(&paths.database_path).map_err(|_| "打开数据库失败")?;
        load_default_chat_model(&connection)?.ok_or("自动试玩需要启用默认文字模型")?
    };
    let messages = vec![
        json!({"role":"system","content":PLAYER_PROMPT}),
        json!({"role":"user","content":json!({"screen":screen,"recentPlayerLines":recent}).to_string()}),
    ];
    let prompt = serde_json::to_string(&messages).map_err(|_| "构造试玩请求失败")?;
    let parameters = interactive_json_params(&model, Some(json!({"temperature":0.8,"max_tokens":400})), 400)?;
    let started = Instant::now();
    let result = call_openai_compatible_model(&model, messages, parameters, &paths.encryption_key_path).await;
    let latency = started.elapsed().as_millis() as i64;
    let connection = Connection::open(&paths.database_path).map_err(|_| "打开数据库失败")?;
    let (response, error, line) = match &result {
        Ok(output) => {
            let line = extract_json_payload(&output.content).ok()
                .and_then(|value: Value| value["say"].as_str().map(|text| text.trim().to_string()))
                .filter(|text| !text.is_empty());
            (Some(output.content.clone()), line.is_none().then_some("PLAYTEST_OUTPUT_INVALID"), line)
        }
        Err(_) => (None, Some("PLAYTEST_PROVIDER_FAILED"), None),
    };
    connection.execute(
        "INSERT INTO LlmCallLog(worldbookId,worldSkillModuleKey,skillKey,skillVersion,modelName,providerName,skill,response,inputTokens,outputTokens,latencyMs,errorType)
         VALUES(?1,'PLAYTEST','playtest.player',1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![input.worldbook_id, model.name, model.provider, prompt, response,
            result.as_ref().ok().and_then(|output| output.prompt_tokens),
            result.as_ref().ok().and_then(|output| output.completion_tokens), latency, error],
    ).map_err(|_| "保存试玩调用记录失败")?;
    line.ok_or_else(|| "试玩玩家没有给出可用的一句".into())
}
