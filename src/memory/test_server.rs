//! A fake icm server for the memory tests. It answers as icm-v0.11.10 does: a blank query finds
//! nothing, and a recall returns the records of one topic.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use crate::hook_run::mcp_client::McpHttpClient;

/// The time `days` days ago, as icm writes it.
fn days_ago(days: i64) -> String {
    let time = jiff::Timestamp::now() - jiff::SignedDuration::from_hours(days * 24);
    time.to_string()
}

/// A stored memory that nobody used for a long time, last written `days` days ago.
pub(crate) fn record(id: &str, topic: &str, importance: &str, days: i64) -> Value {
    json!({
        "id": id,
        "topic": topic,
        "summary": format!("text of {id}"),
        "importance": importance,
        "weight": 0.05,
        "keywords": ["k"],
        "related_ids": [],
        "created_at": days_ago(days),
        "updated_at": days_ago(days),
    })
}

#[derive(Debug, Default)]
struct Store {
    records: Vec<Value>,
    /// Records that a recall leaves out, as the token budget of icm does.
    hidden: Vec<String>,
    /// Records that every recall adds, as the link expansion of icm does.
    linked: Vec<String>,
    /// Each tool call, in order.
    calls: Vec<(String, Value)>,
    /// Tools that answer with an error.
    failing: Vec<String>,
    /// A line that each store reply ends with.
    store_note: String,
    next_id: usize,
}

fn text(value: &Value, field: &str) -> String {
    value[field].as_str().unwrap_or_default().to_string()
}

impl Store {
    fn call(&mut self, tool: &str, args: &Value) -> Result<String, String> {
        self.calls.push((tool.to_string(), args.clone()));
        if self.failing.iter().any(|t| t == tool) {
            return Err(format!("{tool} failed"));
        }
        match tool {
            "icm_memory_list_topics" => Ok(self.topics()),
            "icm_memory_recall" => Ok(self.recall(args)),
            "icm_memory_forget" => {
                let id = text(args, "id");
                self.records.retain(|r| r["id"] != id.as_str());
                Ok(format!("Deleted memory: {id}"))
            }
            "icm_memory_store" => Ok(self.store(args)),
            "icm_memory_consolidate" => self.consolidate(args),
            _ => Ok(String::new()),
        }
    }

    fn topics(&self) -> String {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for r in &self.records {
            *counts.entry(text(r, "topic")).or_default() += 1;
        }
        if counts.is_empty() {
            return "No topics yet.".to_string();
        }
        let lines: String = counts
            .iter()
            .map(|(topic, n)| format!("  {topic}: {n} memories\n"))
            .collect();
        format!("Topics:\n{lines}")
    }

    fn recall(&self, args: &Value) -> String {
        if text(args, "query").trim().is_empty() {
            return "[]".to_string();
        }
        let topic = text(args, "topic");
        let shown: Vec<&Value> = self
            .records
            .iter()
            .filter(|r| {
                let id = text(r, "id");
                self.linked.contains(&id) || (r["topic"] == topic && !self.hidden.contains(&id))
            })
            .collect();
        json!(shown).to_string()
    }

    fn add(&mut self, topic: &str, summary: &str, importance: &str) -> String {
        self.next_id += 1;
        let id = format!("new-{}", self.next_id);
        let mut new = record(&id, topic, importance, 0);
        new["summary"] = json!(summary);
        self.records.push(new);
        id
    }

    fn store(&mut self, args: &Value) -> String {
        let (topic, content) = (text(args, "topic"), text(args, "content"));
        // icm joins a new memory with one that is almost the same.
        if let Some(same) = self
            .records
            .iter_mut()
            .find(|r| r["topic"] == topic && r["summary"] == content)
        {
            if args["raw_excerpt"].is_string() {
                same["raw_excerpt"] = args["raw_excerpt"].clone();
            }
            return format!(
                "Updated existing memory (similarity 0.99): {}",
                text(same, "id")
            );
        }
        let id = self.add(&topic, &content, &text(args, "importance"));
        format!("Stored memory: {id}{}", self.store_note)
    }

    fn consolidate(&mut self, args: &Value) -> Result<String, String> {
        let ids: Vec<String> = args["ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        let known = ids
            .iter()
            .all(|id| self.records.iter().any(|r| r["id"] == id.as_str()));
        if ids.is_empty() || !known {
            return Err("nothing was replaced".to_string());
        }
        self.records.retain(|r| !ids.contains(&text(r, "id")));
        let topic = text(args, "topic");
        let id = self.add(&topic, &text(args, "summary"), "high");
        Ok(format!(
            "Consolidated topic: {topic} ({} memories replaced, summary id {id})",
            ids.len()
        ))
    }
}

#[derive(Clone)]
struct Responder(Arc<Mutex<Store>>);

fn lock(store: &Mutex<Store>) -> MutexGuard<'_, Store> {
    store.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Respond for Responder {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
        let (answer, is_error) = if body["method"] == "tools/call" {
            let params = &body["params"];
            match lock(&self.0).call(&text(params, "name"), &params["arguments"]) {
                Ok(answer) => (answer, false),
                Err(answer) => (answer, true),
            }
        } else {
            (String::new(), false)
        };
        ResponseTemplate::new(200).set_body_json(json!({
            "jsonrpc": "2.0",
            "id": body["id"],
            "result": {"content": [{"type": "text", "text": answer}], "isError": is_error},
        }))
    }
}

/// The running fake server.
pub(crate) struct FakeIcm {
    server: MockServer,
    store: Arc<Mutex<Store>>,
}

impl FakeIcm {
    pub(crate) async fn start(records: Vec<Value>) -> Self {
        let store = Arc::new(Mutex::new(Store {
            records,
            ..Store::default()
        }));
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(Responder(Arc::clone(&store)))
            .mount(&server)
            .await;
        Self { server, store }
    }

    #[expect(clippy::expect_used, reason = "test code")]
    pub(crate) fn client(&self) -> McpHttpClient {
        McpHttpClient::test_new(self.server.uri(), Duration::from_secs(5)).expect("client")
    }

    pub(crate) fn hide(&self, id: &str) {
        lock(&self.store).hidden.push(id.to_string());
    }

    pub(crate) fn link(&self, id: &str) {
        lock(&self.store).linked.push(id.to_string());
    }

    /// Make each call of `tool` answer with an error.
    pub(crate) fn fail(&self, tool: &str) {
        lock(&self.store).failing.push(tool.to_string());
    }

    /// End each store reply with `note`.
    pub(crate) fn note_each_store(&self, note: &str) {
        lock(&self.store).store_note = format!("\n{note}");
    }

    /// Change one field of a stored record.
    pub(crate) fn set(&self, id: &str, field: &str, value: Value) {
        for r in &mut lock(&self.store).records {
            if r["id"] == id {
                r[field] = value.clone();
            }
        }
    }

    /// The ids of the stored records, in store order.
    pub(crate) fn ids(&self) -> Vec<String> {
        let store = lock(&self.store);
        store.records.iter().map(|r| text(r, "id")).collect()
    }

    /// The text of the stored records, in store order.
    pub(crate) fn summaries(&self) -> Vec<String> {
        let store = lock(&self.store);
        store.records.iter().map(|r| text(r, "summary")).collect()
    }

    /// The arguments of each call of `tool`, in order.
    pub(crate) fn calls(&self, tool: &str) -> Vec<Value> {
        let store = lock(&self.store);
        store
            .calls
            .iter()
            .filter(|(name, _)| name == tool)
            .map(|(_, args)| args.clone())
            .collect()
    }
}
