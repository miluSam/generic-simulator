use super::*;
use serde_json::json;

fn plan(value: &str) -> Value {
    json!({"version":1,"questions":[{"id":"receipt","question":"完整编号是什么？",
        "values":[{"key":"number","label":"接收编号","value":value}],
        "materials":[{"id":"receipt-row","title":"接收记录",
            "content":format!("该栏编号为{value}。"),"locationName":"收件柜"}]}]})
}

fn database() -> Connection {
    let db = crate::db::open_ephemeral_database().unwrap();
    db.execute_batch("INSERT INTO Worldbook(id,name,sourceType,rawDefinition) VALUES(1,'本世界','TEMPLATE_JSON','{}'),(2,'另一世界','TEMPLATE_JSON','{}');
        INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,rawDefinition) VALUES
        (11,1,1,'固定旧版','TEMPLATE_JSON','{}'),(12,1,2,'新版','TEMPLATE_JSON','{}'),(22,2,1,'另一版本','TEMPLATE_JSON','{}');").unwrap();
    for (version, value) in [(11, "七月-0712"), (12, "新版-9999"), (22, "异界-2222")] {
        db.execute(
            "UPDATE WorldbookVersion SET rawDefinition=?1 WHERE id=?2",
            params![
                json!({"locations":[{"name":"收件柜"}],"world":{"answerPlan":plan(value)}})
                    .to_string(),
                version
            ],
        )
        .unwrap();
    }
    db.execute(
        "UPDATE Worldbook SET rawDefinition=?1 WHERE id=1",
        [json!({"world":{"answerPlan":plan("主表-0000")}}).to_string()],
    )
    .unwrap();
    db
}

#[test]
fn pinned_answer_source_never_borrows_current_world_other_version_or_foreign_world() {
    let db = database();
    let changes = db.total_changes();
    let source = load(&db, 1, Some(11)).unwrap().unwrap();
    assert_eq!(source.plan(), Some(&plan("七月-0712")));
    assert!(load(&db, 1, None).unwrap().is_none());
    assert!(load(&db, 1, Some(22)).is_err());
    assert!(load(&db, 1, Some(999)).is_err());
    assert!(load(&db, 1, Some(0)).is_err());
    assert_eq!(
        db.total_changes(),
        changes,
        "loading and rejected scopes are read-only"
    );
}

#[test]
fn answer_source_cas_covers_complete_pinned_raw_and_no_plan_addition() {
    let db = database();
    let source = load(&db, 1, Some(11)).unwrap().unwrap();
    db.execute("UPDATE Worldbook SET rawDefinition='{}' WHERE id=1", [])
        .unwrap();
    db.execute(
        "UPDATE WorldbookVersion SET rawDefinition='{}' WHERE id=12",
        [],
    )
    .unwrap();
    source.validate_baseline(&db).unwrap();
    db.execute("UPDATE WorldbookVersion SET rawDefinition=json_set(rawDefinition,'$.otherAuthorField','changed') WHERE id=11", []).unwrap();
    assert!(source.validate_baseline(&db).is_err());
    let absent = load(&db, 1, Some(12)).unwrap().unwrap();
    assert!(absent.plan().is_none());
    db.execute(
        "UPDATE WorldbookVersion SET rawDefinition=?1 WHERE id=12",
        [json!({"world":{"answerPlan":plan("新增-123")}}).to_string()],
    )
    .unwrap();
    assert!(absent.validate_baseline(&db).is_err());
    db.execute(
        "UPDATE WorldbookVersion SET rawDefinition='broken' WHERE id=12",
        [],
    )
    .unwrap();
    assert!(load(&db, 1, Some(12)).is_err());
    for invalid in [
        "null",
        "[]",
        r#"{"world":null}"#,
        r#"{"world":{"answerPlan":null}}"#,
    ] {
        db.execute(
            "UPDATE WorldbookVersion SET rawDefinition=?1 WHERE id=12",
            [invalid],
        )
        .unwrap();
        assert!(load(&db, 1, Some(12)).is_err());
    }
}

#[test]
fn private_projection_is_exact_when_present_and_absent_keeps_old_source_value() {
    let mut sources = json!({"origin":{"worldbookId":1,"worldbookVersionId":11,"branchId":3},"known":"unchanged"});
    let old = sources.clone();
    append_private_plan(&mut sources, None).unwrap();
    assert_eq!(sources, old);
    let private = plan("七月-0712");
    append_private_plan(&mut sources, Some(&private)).unwrap();
    assert_eq!(sources["authorPrivateAnswerPlan"], private);
    sources
        .as_object_mut()
        .unwrap()
        .remove("authorPrivateAnswerPlan");
    assert_eq!(sources, old);
}

#[test]
fn a_question_whose_fixed_content_review_rejected_on_this_branch_is_no_longer_given_to_the_author() {
    let db = database();
    let reject = |branch: i64, path: &str, quote: &str| {
        let response = json!({"approved":false,"issues":[{"path":path,"code":"IDENTITY_UNSUPPORTED","quote":quote,"reason":"示例"}]});
        db.execute("INSERT INTO LlmCallLog(worldbookId,worldbookVersionId,branchId,worldSkillModuleKey,skillKey,modelName,skill,response,errorType)
            VALUES(1,11,?1,'AUTHORING_REVIEW','story.authoring_evidence_review','m','p',?2,'AUTHORING_REVIEW_REJECTED')",
            params![branch, response.to_string()]).unwrap();
    };
    let filtered = |branch: i64| load(&db, 1, Some(11)).unwrap().unwrap().without_rejected_questions(&db, branch).unwrap();
    // 只指结局措辞、或在别的分支被拒，都不动计划
    reject(5, "/plan/chapter/resolution", "该栏编号为七月-0712");
    reject(6, "/plan/objectives/1/authoredFinding/content", "该栏编号为七月-0712");
    assert_eq!(filtered(5).plan(), Some(&plan("七月-0712")));
    // 本分支核验指材料原文越界：这个问题不再交给作者
    reject(5, "/plan/objectives/1/authoredFinding/content", "编号为七月-0712");
    let source = filtered(5);
    assert_eq!(source.plan(), None);
    assert!(source.validate_baseline(&db).is_ok(), "作者版本本身不变");
    // 固定答案值被指越界也一样
    reject(7, "/plan/chapter/answer/values/0/value", "七月-0712");
    assert_eq!(filtered(7).plan(), None);
}
