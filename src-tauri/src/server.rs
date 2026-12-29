use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use tauri::{AppHandle, Emitter};

use crate::gguf::parse_gguf;
use crate::models::scan_models;
use crate::paths::{ensure_layout, read_config, write_config};
use crate::runtimes::{chmod_executable, ensure_runtime, http_agent, server_exe_name};
use crate::types::{ModelInfo, SharedInner};

/// System-prompt injection is done exclusively by wrapping the model's
/// chat template (below) — never via a `--system-prompt` server flag,
/// which current llama.cpp builds don't accept.
///
/// Wrap a model's Jinja chat template so a system message is prepended
/// when the client didn't send one. Server-side injection that works
/// for every client (WebUI and API alike). Reasoning effort is *not*
/// forced here: the chat GUI's per-request value stays authoritative.
fn wrap_chat_template(template: &str, prompt: &str) -> String {
    let mut out = String::with_capacity(template.len() + 256);
    out.push_str("{%- if not messages or messages[0].get(\"role\") != \"system\" -%}\n");
    out.push_str("{%- set messages = [{\"role\": \"system\", \"content\": ");
    out.push_str(&serde_json::to_string(prompt).unwrap_or_else(|_| "\"\"".to_string()));
    out.push_str("}] + (messages or []) -%}\n{%- endif -%}\n");
    out.push_str(template);
    out
}

fn wrapped_template_path(root: &Path, model: &ModelInfo, prompt: &str) -> Result<String, String> {
    let meta = parse_gguf(Path::new(&model.path));
    let template = meta
        .chat_template
        .ok_or_else(|| "model GGUF has no chat template".to_string())?;
    let wrapped = wrap_chat_template(&template, prompt);
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in wrapped.bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let dir = root.join("cache").join("chat-templates");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!(
        "{}-{:016x}.jinja",
        sanitize_name(&model.name),
        hash
    ));
    fs::write(&path, wrapped.as_bytes()).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

pub fn healthy(port: u16) -> bool {
    let url = format!("http://127.0.0.1:{port}/health");
    http_agent(2)
        .get(&url)
        .call()
        .map(|r| r.status() == 200)
        .unwrap_or(false)
}

pub fn stop_child(inner: &SharedInner) -> bool {
    let child = inner.lock().ok().and_then(|mut g| g.child.take());
    let had_child = child.is_some();
    if let Some(mut c) = child {
        let _ = c.kill();
        let _ = c.wait();
    }
    had_child
}

pub fn sanitize_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches(['.', '-']).to_string();
    if trimmed.is_empty() {
        "model".to_string()
    } else {
        trimmed
    }
}

pub fn start_server_blocking(
    app: AppHandle,
    inner: SharedInner,
    model_id: String,
    ctx: u32,
    ngl: u32,
    port: u16,
    effort: String,
    runtime_name: Option<String>,
    system_prompt: String,
) -> Result<String, String> {
    let root = ensure_layout()?;
    let models = scan_models(&root);
    let model = models
        .iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| {
            "model not found (the library may have changed — refresh and retry)".to_string()
        })?
        .clone();

    stop_child(&inner);
    if healthy(port) {
        inner
            .lock()
            .map(|mut g| {
                g.port = port;
                g.effort = Some(effort.clone());
            })
            .ok();
        return Ok("attached".to_string());
    }

    let channel = if model.needs_fork { "fork" } else { "upstream" };
    let runtime_dir = ensure_runtime(&app, &root, channel, runtime_name.as_deref(), &inner)?;
    let server_bin = runtime_dir.join(server_exe_name());
    chmod_executable(&server_bin);

    // GUI effort labels (Off/Low/Medium/High/Max) mapped onto what the
    // Bonsai template accepts (xhigh/medium/low, or enable_thinking=false
    // for Off). Passing "high"/"max" through would make the template raise.
    // These kwargs are only the server *default*: the chat GUI sends its
    // own per-request reasoning_effort (seeded from the launcher choice
    // by open_chat) and stays authoritative in GUI sessions.
    let template_kwargs = match effort.as_str() {
        "off" => "{\"enable_thinking\":false}".to_string(),
        "low" => "{\"reasoning_effort\":\"low\"}".to_string(),
        "high" | "max" | "xhigh" => "{\"reasoning_effort\":\"xhigh\"}".to_string(),
        _ => "{\"reasoning_effort\":\"medium\"}".to_string(),
    };
    let alias = sanitize_name(&model.name);
    let mut args: Vec<String> = vec![
        "--model".into(),
        model.path.clone(),
        "--alias".into(),
        alias,
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string(),
        "-c".into(),
        ctx.to_string(),
        "-ngl".into(),
        ngl.to_string(),
    ];
    if model.is_bonsai {
        args.extend([
            "-fa".into(),
            "on".into(),
            "--temp".into(),
            "1.0".into(),
            "--top-p".into(),
            "0.95".into(),
            "--top-k".into(),
            "20".into(),
            "--jinja".into(),
            "--chat-template-kwargs".into(),
            template_kwargs,
        ]);
    }
    if let Some(mmproj) = &model.mmproj_path {
        args.push("--mmproj".into());
        args.push(mmproj.clone());
    }
    let mut prompt_dropped = false;
    if !system_prompt.is_empty() {
        // Template-wrap injection only (no --system-prompt flag):
        // serve a wrapped copy of the model's own chat template that
        // prepends our system message (see wrap_chat_template).
        match wrapped_template_path(&root, &model, &system_prompt) {
            Ok(path) => {
                if !model.is_bonsai {
                    args.push("--jinja".into());
                }
                args.push("--chat-template-file".into());
                args.push(path);
            }
            Err(_) => prompt_dropped = true,
        }
    }

    let log_path = root.join("logs").join("server.log");
    let log_out = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|e| e.to_string())?;
    let log_err = log_out.try_clone().map_err(|e| e.to_string())?;
    let mut child = Command::new(&server_bin)
        .args(&args)
        .current_dir(&runtime_dir)
        .stdout(Stdio::from(log_out))
        .stderr(Stdio::from(log_err))
        .spawn()
        .map_err(|e| format!("failed to start llama-server: {e}"))?;

    // Remember settings + last model for next launch.
    {
        let mut cfg = read_config(&root);
        if let Some(obj) = cfg.as_object_mut() {
            obj.insert("last_model_id".into(), serde_json::json!(model.id));
            obj.insert("port".into(), serde_json::json!(port));
            obj.insert("ctx".into(), serde_json::json!(ctx));
            obj.insert("ngl".into(), serde_json::json!(ngl));
            obj.insert("effort".into(), serde_json::json!(effort));
            obj.insert("system_prompt".into(), serde_json::json!(system_prompt));
            match &runtime_name {
                Some(name) => {
                    obj.insert("runtime_name".into(), serde_json::json!(name));
                }
                None => {
                    obj.remove("runtime_name");
                }
            }
        }
        let _ = write_config(&root, &cfg);
    }

    let exited_early = {
        let mut guard = inner
            .lock()
            .map_err(|_| "internal state lock poisoned".to_string())?;
        guard.port = port;
        guard.effort = Some(effort.clone());
        match child.try_wait() {
            Ok(Some(status)) => Some(status),
            _ => {
                guard.child = Some(child);
                None
            }
        }
    };
    if let Some(status) = exited_early {
        return Err(format!(
            "llama-server exited immediately ({status}); see ~/.blitzlm/logs/server.log"
        ));
    }

    for _ in 0..240 {
        if healthy(port) {
            let _ = app.emit(
                "server-ready",
                serde_json::json!({ "port": port, "model": model.id }),
            );
            return Ok(if prompt_dropped {
                "started-without-system-prompt"
            } else {
                "started"
            }
            .to_string());
        }
        {
            let mut guard = inner
                .lock()
                .map_err(|_| "internal state lock poisoned".to_string())?;
            if let Some(c) = guard.child.as_mut() {
                if let Ok(Some(status)) = c.try_wait() {
                    guard.child = None;
                    return Err(format!(
                        "llama-server exited ({status}) before becoming ready; see ~/.blitzlm/logs/server.log"
                    ));
                }
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Err("timed out waiting for llama-server to become ready; see ~/.blitzlm/logs/server.log".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_prepends_guarded_system_message_and_keeps_template() {
        let template = "{{- bos_token }}{% for m in messages %}{{ m.content }}{% endfor %}";
        let wrapped = wrap_chat_template(template, "Always say \"BANANA\"\nsecond line");
        assert!(wrapped.starts_with("{%- if not messages"));
        assert!(wrapped.contains("messages[0].get(\"role\") != \"system\""));
        // Prompt is JSON-escaped inside the Jinja string literal.
        assert!(wrapped.contains("Always say \\\"BANANA\\\"\\nsecond line"));
        assert!(wrapped.ends_with(template));
    }
}
