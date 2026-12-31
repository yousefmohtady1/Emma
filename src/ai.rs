//! Streaming chat with a local Ollama model or with Gemini, Anthropic or an OpenAI-compatible API.

use crate::config::Ai;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};

/// (role, text), role being "user" or "assistant".
pub type History = Vec<(String, String)>;

pub fn chat(cfg: &Ai, system: &str, history: &History, mut on_text: impl FnMut(&str)) -> Result<(), String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(10))
        .timeout_read(std::time::Duration::from_secs(300))
        .build();
    let plain: Vec<Value> = history.iter().map(|(r, t)| json!({"role": r, "content": t})).collect();
    let mut with_system = vec![json!({"role": "system", "content": system})];
    with_system.extend(plain.clone());

    let response = match cfg.provider.as_str() {
        "gemini" => {
            let key = crate::win::unprotect(&cfg.gemini_key).ok_or("Add your Gemini API key in Settings > AI.")?;
            let contents: Vec<Value> = history
                .iter()
                .map(|(r, t)| json!({"role": if r == "assistant" { "model" } else { "user" }, "parts": [{"text": t}]}))
                .collect();
            let url = format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{}:streamGenerateContent?alt=sse",
                cfg.gemini_model
            );
            agent
                .post(&url)
                .set("x-goog-api-key", &key)
                .send_json(json!({"systemInstruction": {"parts": [{"text": system}]}, "contents": contents}))
        }
        "anthropic" => {
            let key = crate::win::unprotect(&cfg.anthropic_key).ok_or("Add your Anthropic API key in Settings > AI.")?;
            agent
                .post("https://api.anthropic.com/v1/messages")
                .set("x-api-key", &key)
                .set("anthropic-version", "2023-06-01")
                .send_json(json!({"model": cfg.anthropic_model, "max_tokens": 4096, "stream": true, "system": system, "messages": plain}))
        }
        "openai" => {
            let url = format!("{}/chat/completions", cfg.openai_url.trim_end_matches('/'));
            let mut req = agent.post(&url);
            if let Some(key) = crate::win::unprotect(&cfg.openai_key) {
                req = req.set("Authorization", &format!("Bearer {key}"));
            }
            req.send_json(json!({"model": cfg.openai_model, "stream": true, "messages": with_system}))
        }
        _ => agent
            .post(&format!("{}/api/chat", cfg.ollama_url.trim_end_matches('/')))
            .send_json(json!({"model": cfg.ollama_model, "stream": true, "think": false, "messages": with_system})),
    };

    let response = response.map_err(|e| match e {
        ureq::Error::Status(code, r) => {
            let body = r.into_string().unwrap_or_default();
            format!("Error {code}: {}", body.chars().take(400).collect::<String>())
        }
        ureq::Error::Transport(t) if cfg.provider == "ollama" => format!("Cannot reach Ollama. Is it running? ({t})"),
        ureq::Error::Transport(t) => format!("Network error: {t}"),
    })?;

    for line in BufReader::new(response.into_reader()).lines() {
        let line = line.map_err(|e| e.to_string())?;
        let data = line.strip_prefix("data:").map(str::trim).unwrap_or(&line);
        let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
        if let Some(err) = v.get("error") {
            return Err(err.to_string());
        }
        if let Some(t) = delta(&cfg.provider, &v) {
            on_text(&t);
        }
    }
    Ok(())
}

fn delta(provider: &str, v: &Value) -> Option<String> {
    let text = match provider {
        "gemini" => {
            let parts = v.pointer("/candidates/0/content/parts")?.as_array()?;
            return Some(parts.iter().filter_map(|p| p["text"].as_str()).collect());
        }
        "anthropic" => v.pointer("/delta/text"),
        "openai" => v.pointer("/choices/0/delta/content"),
        _ => v.pointer("/message/content"),
    };
    text?.as_str().map(str::to_string)
}

pub fn ollama_models(url: &str) -> Vec<String> {
    let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(6)).build();
    let Ok(r) = agent.get(&format!("{}/api/tags", url.trim_end_matches('/'))).call() else { return Vec::new() };
    let Ok(v) = r.into_json::<Value>() else { return Vec::new() };
    v["models"]
        .as_array()
        .map(|a| a.iter().filter_map(|m| m["name"].as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_each_stream_shape() {
        let cases = [
            ("ollama", json!({"message": {"content": "a"}})),
            ("openai", json!({"choices": [{"delta": {"content": "a"}}]})),
            ("anthropic", json!({"type": "content_block_delta", "delta": {"type": "text_delta", "text": "a"}})),
            ("gemini", json!({"candidates": [{"content": {"parts": [{"text": "a"}]}}]})),
        ];
        for (p, v) in cases {
            assert_eq!(delta(p, &v).as_deref(), Some("a"), "{p}");
        }
    }

    #[test]
    #[ignore = "needs Ollama running locally"]
    fn streams_from_local_model() {
        let mut out = String::new();
        let history = vec![("user".to_string(), "Reply with the single word: ready".to_string())];
        chat(&Ai::default(), "Be brief.", &history, |t| out.push_str(t)).unwrap();
        println!("models: {:?}", ollama_models(&Ai::default().ollama_url));
        assert!(!ollama_models(&Ai::default().ollama_url).is_empty());
        println!("reply: {out}");
        assert!(!out.trim().is_empty());
    }
}
