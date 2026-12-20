use super::*;
use crate::rules::Rule;
use std::{cmp::Reverse, collections::HashMap};

// Synthetic keys are for display only. Batch actions always use a real task ID.
pub(super) fn overview_id(t: &Task) -> String {
    match &t.rule_id {
        Some(id) if !t.manual => format!("rule:{id}"),
        _ => t.id.clone(),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    #[serde(flatten)]
    task: Task,
    #[serde(skip_serializing_if = "Option::is_none")]
    batches: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    batch_number: Option<usize>,
}

impl Row {
    fn single(task: Task) -> Self {
        Self {
            task,
            batches: None,
            batch_number: None,
        }
    }

    fn matches(&self, query: &str) -> bool {
        let t = &self.task;
        query.is_empty() || matches(&format!("{} {} {}", t.title, t.source, t.dir), query)
    }

    fn order(&self) -> (u8, Reverse<i64>, &str) {
        let priority = match group(&self.task) {
            "attention" => 0,
            "active" => 1,
            "waiting" => 2,
            "paused" => 3,
            _ => 4,
        };
        (priority, Reverse(self.task.created), &self.task.id)
    }
}

fn number_batches(rows: &mut [Row]) {
    rows.sort_unstable_by(|a, b| (a.task.created, &a.task.id).cmp(&(b.task.created, &b.task.id)));
    for (i, row) in rows.iter_mut().filter(|row| !row.task.manual).enumerate() {
        row.batch_number = Some(i + 1);
    }
}

fn visible(rows: &mut [Row], offset: usize, limit: usize) -> &mut [Row] {
    let cmp = |a: &Row, b: &Row| a.order().cmp(&b.order());
    let total = rows.len();
    // Partition on page boundaries and sort just the visible page.
    if offset > 0 && offset < total {
        rows.select_nth_unstable_by(offset, cmp);
    }
    let rest = &mut rows[offset.min(total)..];
    if limit < rest.len() {
        rest.select_nth_unstable_by(limit, cmp);
    }
    let n = rest.len().min(limit);
    rest[..n].sort_unstable_by(cmp);
    &mut rest[..n]
}

fn counts(rows: &[Row], total_key: &str) -> Value {
    let mut counts = json!({"active":0,"waiting":0,"paused":0,"attention":0,"completed":0});
    counts[total_key] = json!(rows.len());
    for row in rows {
        let k = group(&row.task);
        counts[k] = json!(counts[k].as_u64().unwrap_or(0) + 1);
    }
    counts
}

impl App {
    fn live_fields(&self, tx: &Tx, t: &mut Task) -> Result<()> {
        if t.speed > 0 {
            t.speed = self.current_speed(&t.id);
        }
        if !t.manual
            && t.state == "queued"
            && let Some(id) = &t.rule_id
            && let Some(r) = tx.get::<Rule>("rule", id)?
            && !r.allowed(now())
        {
            t.issue = if r.enabled {
                "等待订阅执行时段"
            } else {
                "订阅已暂停"
            }
            .into();
        }
        Ok(())
    }

    // Aggregate the full subscription before filtering and paging. A search for
    // an old directory must not silently change the progress of the group.
    fn overview(&self, tx: &Tx, rows: Vec<Row>, v: &Value) -> Result<Vec<Row>> {
        let query = text(v, "q");
        let mut output = Vec::new();
        let mut groups: HashMap<String, Vec<Row>> = HashMap::new();
        for row in rows {
            if let Some(id) = &row.task.rule_id
                && !row.task.manual
            {
                groups.entry(id.clone()).or_default().push(row);
            } else if row.matches(query) {
                output.push(row);
            }
        }
        for (id, mut members) in groups {
            let rule = tx.get::<Rule>("rule", &id)?;
            if !query.is_empty()
                && !rule.as_ref().is_some_and(|r| {
                    matches(&format!("{} {} {}", r.name, r.channel_title, r.dir), query)
                })
                && !members.iter().any(|row| row.matches(query))
            {
                continue;
            }
            let lead = members
                .iter()
                .min_by(|a, b| a.order().cmp(&b.order()))
                .unwrap();
            let mut task = lead.task.clone();
            task.id = overview_id(&task);
            // Reasons, timestamps for retries and holds belong to individual batches.
            task.issue.clear();
            task.next_at = 0;
            task.rule_held = false;
            if let Some(rule) = rule {
                task.title = rule.name;
                task.source = rule.channel_title;
            }
            task.created = members.iter().map(|r| r.task.created).max().unwrap();
            task.updated = members.iter().map(|r| r.task.updated).max().unwrap();
            task.count = members.iter().map(|r| r.task.count).sum();
            task.saved = members.iter().map(|r| r.task.saved).sum();
            task.skipped = members.iter().map(|r| r.task.skipped).sum();
            task.bytes = members.iter().map(|r| r.task.bytes).sum();
            task.total_bytes = members.iter().map(|r| r.task.total_bytes).sum();
            task.saved_bytes = members.iter().map(|r| r.task.saved_bytes).sum();
            task.speed = members
                .iter()
                .filter(|r| r.task.state == "running")
                .map(|r| self.current_speed(&r.task.id))
                .sum();

            let mut batches = counts(&members, "total");
            if id == text(v, "expandRuleId") {
                let limit = v["batchLimit"].as_u64().unwrap_or(10).clamp(1, 100) as usize;
                let start = v["batchOffset"].as_u64().unwrap_or(0) as usize;
                let offset = start.min(members.len() - 1) / limit * limit;
                number_batches(&mut members);
                let items = visible(&mut members, offset, limit);
                for row in items.iter_mut() {
                    self.live_fields(tx, &mut row.task)?;
                }
                batches["offset"] = json!(offset);
                batches["items"] = json!(items);
            }
            output.push(Row {
                task,
                batches: Some(batches),
                batch_number: None,
            });
        }
        Ok(output)
    }

    pub(super) fn task_list(&self, tx: &Tx, v: &Value) -> Result<Value> {
        let (offset, limit) = page(v);
        let (rule, query, state) = (text(v, "ruleId"), text(v, "q"), text(v, "state"));
        let grouped = rule.is_empty() && v["groupByRule"] == true;
        let can_restore = tx.get::<Value>("global", "held")?.is_some();
        let version = tx.get::<String>("global", "taskVersion")?;
        let validator = digest(
            json!([
                version,
                rule,
                query,
                state,
                offset,
                limit,
                can_restore,
                grouped,
                v["expandRuleId"],
                v["batchOffset"],
                v["batchLimit"]
            ])
            .to_string(),
        );
        if text(v, "ifUnchanged") == validator {
            return Ok(json!({"unchanged":true}));
        }
        let mut rows: Vec<_> = tx
            .list::<Task>("task")?
            .into_iter()
            .filter(|t| rule.is_empty() || t.rule_id.as_deref() == Some(rule))
            .map(Row::single)
            .collect();
        if grouped {
            rows = self.overview(tx, rows, v)?;
        } else {
            if !rule.is_empty() {
                number_batches(&mut rows);
            }
            rows.retain(|r| r.matches(query));
        }
        let counts = counts(&rows, "all");
        if !state.is_empty() && state != "all" {
            rows.retain(|r| group(&r.task) == state);
        }
        let total = rows.len();
        let items = visible(&mut rows, offset, limit);
        for row in items.iter_mut().filter(|r| r.batches.is_none()) {
            self.live_fields(tx, &mut row.task)?;
        }
        let stationary = items
            .iter()
            .all(|r| matches!(r.task.state.as_str(), "completed" | "paused"));
        Ok(
            json!({"items":items,"total":total,"counts":counts,"canRestore":can_restore,
            "validator":stationary.then_some(validator)}),
        )
    }
}
