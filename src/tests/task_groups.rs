use super::*;

// Real batch IDs and progress, with creation order independent of wall-clock resolution.
fn seed(app: &App, tmp: &TempDir, rows: &[(Option<&str>, usize, usize, &str)]) -> Vec<String> {
    app.db
        .write("0", |tx| {
            let mut ids = Vec::new();
            let mut files = (1..).map(|i| media(i, 10));
            for &(rule, count, saved, state) in rows {
                let request = create(tmp, files.by_ref().take(count).collect());
                let t = crate::tasks::create(tx, &request, rule, vec![])?;
                let mut b: Batch = tx.need("batch", &t.id)?;
                b.task.created = ids.len() as i64;
                b.task.dir = format!("folder-{}", ids.len());
                for f in &mut b.files[..saved] {
                    f.state = "completed".into();
                    f.bytes = f.size;
                    tx.del("queue", &f.id)?;
                }
                if saved < count {
                    b.files[saved].state = state.into();
                }
                b.save(tx)?;
                ids.push(t.id);
            }
            Ok(ids)
        })
        .unwrap()
}

#[tokio::test]
async fn aggregate_before_search_filter_and_paging_but_preserve_real_batch_ids() {
    let (tmp, _, app) = setup();
    let r = Some("r1");
    let ids = seed(
        &app,
        &tmp,
        &[
            (r, 30, 30, "completed"),
            (r, 28, 0, "queued"),
            (r, 30, 9, "running"),
            (r, 18, 0, "queued"),
            (r, 9, 0, "queued"),
            (None, 5, 5, "completed"),
            (None, 1, 1, "completed"),
        ],
    );
    let mut req = json!({"action":"tasks","groupByRule":true,"limit":1});
    let page = call(&app, req.clone()).await;
    assert_eq!(page["total"], 3);
    assert_eq!(
        page["counts"],
        json!({"all":3,"active":1,"waiting":0,"attention":0,"paused":0,"completed":2})
    );
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    let group = &page["items"][0];
    assert_eq!(group["id"], "rule:r1");
    assert_eq!(group["batches"]["total"], 5);
    assert_eq!(group["batches"]["waiting"], 3);
    assert!(group["batches"].get("items").is_none());
    assert_eq!(group["saved"], 39);
    assert_eq!(group["count"], 115);
    assert_eq!(group["bytes"], 390);
    assert_eq!(group["totalBytes"], 1150);

    // Only a completed batch matches this search; the whole group is still active.
    req["q"] = json!("folder-0");
    req["state"] = json!("active");
    req["expandRuleId"] = json!("r1");
    req["batchLimit"] = json!(2);
    let filtered = call(&app, req).await;
    assert_eq!(filtered["total"], 1);
    assert_eq!(filtered["items"][0]["count"], 115);
    let items = filtered["items"][0]["batches"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["batchNumber"], 3);
    assert_eq!(items[0]["id"], ids[2]);
    let scoped = call(
        &app,
        json!({"action":"tasks","ruleId":"r1","groupByRule":true}),
    )
    .await;
    assert_eq!(scoped["total"], 5);
    assert_eq!(scoped["items"][0]["id"], ids[2]);
    assert_eq!(call(&app, json!({"action":"tasks"})).await["total"], 7);
}

#[tokio::test]
async fn grouped_poll_validator_tracks_expansion_paging_and_state_changes() {
    let (tmp, _, app) = setup();
    let ids = seed(&app, &tmp, &[(Some("r"), 1, 1, "completed"); 3]);
    let mut req = json!({"action":"tasks","groupByRule":true,"batchLimit":2});
    let closed = call(&app, req.clone()).await;
    req["ifUnchanged"] = closed["validator"].clone();
    assert_eq!(call(&app, req.clone()).await["unchanged"], true);
    req["expandRuleId"] = json!("r");
    let open = call(&app, req.clone()).await;
    assert_eq!(open["items"][0]["batches"]["items"][0]["id"], ids[2]);
    req["ifUnchanged"] = open["validator"].clone();
    req["batchOffset"] = json!(2);
    let last = call(&app, req.clone()).await;
    let page = &last["items"][0]["batches"];
    assert_eq!(page["offset"], 2);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["id"], ids[0]);
    req["ifUnchanged"] = last["validator"].clone();
    call(&app, create(&tmp, vec![media(42, 1)])).await;
    assert_eq!(call(&app, req).await["total"], 2);
}

#[tokio::test]
async fn attention_takes_priority_and_same_named_rules_and_manual_batches_stay_separate() {
    let (tmp, _, app) = setup();
    let ids = seed(
        &app,
        &tmp,
        &[
            (Some("a"), 1, 0, "attention"),
            (Some("a"), 1, 0, "running"),
            (Some("b"), 1, 0, "queued"),
        ],
    );
    let req = json!({"action":"tasks","groupByRule":true});
    let page = call(&app, req.clone()).await;
    assert_eq!(page["total"], 2);
    assert_eq!(page["items"][0]["state"], "attention");
    assert_eq!(page["items"][0]["batches"]["active"], 1);
    assert_eq!(page["items"][1]["id"], "rule:b");
    call(
        &app,
        json!({"action":"taskAction","op":"manual","id":ids[0]}),
    )
    .await;
    let page = call(&app, req).await;
    assert_eq!(page["total"], 3);
    assert_eq!(page["items"][0]["id"], "rule:a");
    assert_eq!(page["items"][0]["count"], 1);
    assert_eq!(page["items"][2]["id"], ids[0]);
    assert_eq!(page["items"][2]["manual"], true);
}
