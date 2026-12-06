//! Local model through Ollama's HTTP API. Every caller has a no-model fallback.

use serde_json::{json, Value};
use std::time::Duration;

#[derive(Clone)]
pub struct Llm {
    base: String,
    pub model: String,
    http: reqwest::Client,
}

impl Llm {
    pub fn from_env() -> Llm {
        Llm {
            base: std::env::var("OLLAMA_URL").unwrap_or_else(|_| "http://localhost:11434".into()),
            model: std::env::var("OLLAMA_MODEL").unwrap_or_else(|_| "qwen3.5:4b".into()),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(180))
                .build()
                .expect("http client"),
        }
    }

    /// True when Ollama answers and has the configured model pulled.
    pub async fn available(&self) -> bool {
        let Ok(resp) = self
            .http
            .get(format!("{}/api/tags", self.base))
            .timeout(Duration::from_secs(2))
            .send()
            .await
        else {
            return false;
        };
        let Ok(v) = resp.json::<Value>().await else { return false };
        v["models"]
            .as_array()
            .map(|ms| ms.iter().any(|m| m["name"].as_str() == Some(self.model.as_str())))
            .unwrap_or(false)
    }

    /// One chat turn whose reply must match `schema` (Ollama structured outputs).
    pub async fn json(&self, system: &str, user: &str, schema: Value) -> anyhow::Result<Value> {
        let body = json!({
            "model": self.model,
            "stream": false,
            "think": false,
            "format": schema,
            "options": {"temperature": 0.2, "num_ctx": 8192},
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user}
            ]
        });
        let resp: Value = self
            .http
            .post(format!("{}/api/chat", self.base))
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let content = resp["message"]["content"].as_str().unwrap_or("");
        Ok(serde_json::from_str(content)?)
    }
}
