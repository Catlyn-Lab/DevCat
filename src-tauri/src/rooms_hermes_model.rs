//! The model a Hermes room run uses (`rooms_hermes.rs`): of the user's Hermes setup only the `model`
//! section's plain values that name an HTTP model, and of their keys only the chosen provider's.
//!
//! Hermes can also hand a whole turn to another agent on this computer, with tools of its own:
//! `api_mode: codex_app_server` (also `openai_runtime`), a provider that is an agent's program, an
//! `acp://` address. So values are taken from lists, and a provider DevCat doesn't know is refused.
use crate::ai::HermesSettings;
use crate::error::{AppError, AppResult};
use once_cell::sync::Lazy;
use serde_json::{Value, json};
use std::path::Path;

type Vars = Vec<(String, String)>;

/// A provider's names, and the variables with its key and address (Hermes 1.0.8's own lists).
type Provider = (&'static [&'static str], &'static [&'static str]);

/// The providers Hermes picks by their key when none is chosen, in its order.
const BY_KEY: &[Provider] = &[
    (&["openrouter", "or"], &["OPENROUTER_API_KEY", "OPENROUTER_BASE_URL"]),
    (&["openai-api"], &["OPENAI_API_KEY", "OPENAI_BASE_URL"]),
    (&["zai", "glm", "z-ai", "z.ai", "zhipu"], &["GLM_API_KEY", "ZAI_API_KEY", "Z_AI_API_KEY", "GLM_BASE_URL"]),
    (&["kimi-coding", "kimi", "kimi-for-coding", "moonshot"], &["KIMI_API_KEY", "KIMI_CODING_API_KEY", "KIMI_BASE_URL"]),
    (&["kimi-coding-cn", "kimi-cn", "moonshot-cn"], &["KIMI_CN_API_KEY"]),
    (&["stepfun", "step", "stepfun-coding-plan"], &["STEPFUN_API_KEY", "STEPFUN_BASE_URL"]),
    (&["arcee", "arcee-ai", "arceeai"], &["ARCEEAI_API_KEY", "ARCEE_BASE_URL"]),
    (&["gmi", "gmi-cloud", "gmicloud"], &["GMI_API_KEY", "GMI_BASE_URL"]),
    (&["actual", "actual-computer", "actualcomputer", "aci"], &["ACTUAL_API_KEY", "ACTUAL_BASE_URL"]),
    (&["minimax", "mini-max"], &["MINIMAX_API_KEY", "MINIMAX_BASE_URL"]),
    (&["anthropic", "claude", "claude-code", "claude-oauth"], &["ANTHROPIC_API_KEY", "ANTHROPIC_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_BASE_URL"]),
    (&["alibaba", "alibaba-cloud", "aliyun", "dashscope", "qwen-dashscope"], &["DASHSCOPE_API_KEY", "DASHSCOPE_BASE_URL"]),
    (&["alibaba-coding-plan", "alibaba-coding", "dashscope-coding"], &["ALIBABA_CODING_PLAN_API_KEY", "DASHSCOPE_API_KEY", "ALIBABA_CODING_PLAN_BASE_URL"]),
    (&["minimax-cn", "minimax-china"], &["MINIMAX_CN_API_KEY", "MINIMAX_CN_BASE_URL"]),
    (&["deepseek", "deep-seek", "deepseek-chat"], &["DEEPSEEK_API_KEY", "DEEPSEEK_BASE_URL"]),
    (&["xai", "grok", "x-ai", "x.ai"], &["XAI_API_KEY", "XAI_BASE_URL"]),
    (&["nvidia", "nvidia-nim", "nim", "build-nvidia", "nemotron"], &["NVIDIA_API_KEY", "NVIDIA_BASE_URL"]),
    (&["ai-gateway", "aigateway", "vercel", "vercel-ai-gateway"], &["AI_GATEWAY_API_KEY", "AI_GATEWAY_BASE_URL"]),
    (&["opencode-zen", "opencode", "zen"], &["OPENCODE_ZEN_API_KEY", "OPENCODE_ZEN_BASE_URL"]),
    (&["opencode-go", "opencode-go-sub", "go"], &["OPENCODE_GO_API_KEY", "OPENCODE_GO_BASE_URL"]),
    (&["kilocode", "kilo", "kilo-code", "kilo-gateway"], &["KILOCODE_API_KEY", "KILOCODE_BASE_URL"]),
    (&["huggingface", "hf", "hugging-face", "huggingface-hub"], &["HF_TOKEN", "HF_BASE_URL"]),
    (&["xiaomi", "mimo", "xiaomi-mimo"], &["XIAOMI_API_KEY", "XIAOMI_BASE_URL"]),
    (&["tencent-tokenhub", "tencent", "tencent-cloud", "tencentmaas", "tokenhub"], &["TOKENHUB_API_KEY", "TOKENHUB_BASE_URL"]),
    (&["tencent-tokenplan", "tencent-lkeap", "tokenplan"], &["TOKENPLAN_API_KEY", "TOKENPLAN_BASE_URL"]),
    (&["ollama-cloud"], &["OLLAMA_API_KEY", "OLLAMA_BASE_URL"]),
    (&["azure-foundry", "azure", "azure-ai", "azure-ai-foundry"], &["AZURE_FOUNDRY_API_KEY", "AZURE_FOUNDRY_BASE_URL"]),
    (&["alibaba-cn", "alibaba-cloud-cn", "dashscope-cn"], &["DASHSCOPE_API_KEY", "DASHSCOPE_CN_BASE_URL"]),
    (&["alibaba-token-plan", "dashscope-token-plan"], &["ALIBABA_TOKEN_PLAN_API_KEY", "ALIBABA_TOKEN_PLAN_BASE_URL"]),
    (&["alibaba-token-plan-cn", "dashscope-token-plan-cn"], &["ALIBABA_TOKEN_PLAN_CN_API_KEY", "ALIBABA_TOKEN_PLAN_API_KEY", "ALIBABA_TOKEN_PLAN_CN_BASE_URL"]),
    (&["alibaba-coding-plan-cn", "alibaba-coding-cn", "dashscope-coding-cn"], &["ALIBABA_CODING_PLAN_CN_API_KEY", "ALIBABA_CODING_PLAN_API_KEY", "DASHSCOPE_API_KEY", "ALIBABA_CODING_PLAN_CN_BASE_URL"]),
    (&["commandcode", "commandcode-chat"], &["COMMANDCODE_API_KEY", "COMMANDCODE_BASE_URL"]),
    (&["commandcode-anthropic", "commandcode-claude"], &["COMMANDCODE_API_KEY", "COMMANDCODE_ANTHROPIC_BASE_URL"]),
    (&["deepinfra", "deep-infra", "deepinfra-ai"], &["DEEPINFRA_API_KEY", "DEEPINFRA_BASE_URL"]),
    (&["fireworks", "fireworks-ai", "fw"], &["FIREWORKS_API_KEY", "FIREWORKS_BASE_URL"]),
    (&["meta-ai", "meta", "model-api", "msl", "muse", "muse-spark"], &["MODEL_API_KEY", "META_API_KEY", "META_MODEL_API_KEY", "META_BASE_URL"]),
    (&["nebius-token-factory", "nebius", "nebius-tf", "nebius-tokenfactory", "token-factory", "tokenfactory"], &["NEBIUS_API_KEY", "NEBIUS_TOKEN_FACTORY_API_KEY", "NEBIUS_BASE_URL"]),
    (&["novita", "novita-ai", "novitaai"], &["NOVITA_API_KEY", "NOVITA_BASE_URL"]),
    (&["router", "ramp", "ramp-router", "router.com"], &["RAMP_ROUTER_API_KEY", "ROUTER_API_KEY", "RAMP_ROUTER_BASE_URL"]),
    (&["upstage", "solar"], &["UPSTAGE_API_KEY", "UPSTAGE_BASE_URL"]),
    (&["gemini", "google", "google-ai-studio", "google-gemini"], &["GEMINI_API_KEY", "GOOGLE_API_KEY", "GEMINI_BASE_URL"]),
];

/// The others: a login in `auth.json`, a cloud account, a local server.
const CHOSEN: &[Provider] = &[
    (&["nous", "nous-portal", "nousresearch"], &["NOUS_API_KEY"]),
    (&["openai-codex", "chatgpt", "chatgpt-codex", "codex"], &[]),
    (&["xai-oauth", "grok-oauth", "x-ai-oauth", "xai-grok-oauth"], &["XAI_BASE_URL"]),
    (&["qwen-oauth", "qwen", "qwen-cli", "qwen-portal"], &["QWEN_API_KEY"]),
    (&["minimax-oauth", "minimax-global", "minimax-oauth-io", "minimax-portal"], &[]),
    (&["lmstudio", "lm-studio"], &["LM_API_KEY", "LM_BASE_URL"]),
    (&["bedrock", "amazon", "amazon-bedrock", "aws", "aws-bedrock"], &["AWS_BEARER_TOKEN_BEDROCK", "AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY", "AWS_SESSION_TOKEN", "BEDROCK_BASE_URL"]),
    (&["vertex", "gcp-vertex", "google-vertex", "vertex-ai", "vertexai"], &["GOOGLE_APPLICATION_CREDENTIALS", "VERTEX_CREDENTIALS_PATH"]),
    // its key depends on its address: `custom_keys`
    (&["custom", "llama-cpp", "llama.cpp", "llamacpp", "local", "ollama", "vllm"], &["CUSTOM_BASE_URL"]),
];

pub struct Setup {
    /// The run's `model` section.
    pub model: Value,
    /// The chosen provider's variables, from the connection or the user's `.env`.
    pub keys: Vars,
}

/// The connection's choice, over the user's own where it names no provider. The flags of `hermes chat`
/// say it too, but without this Hermes takes a home with no key for one not set up yet.
pub fn setup(s: &HermesSettings, user: &Path, connection: &[(String, String)]) -> AppResult<Setup> {
    let own = user_vars(&std::fs::read_to_string(user.join(".env")).unwrap_or_default());
    let mut vars: Vars = connection.iter().filter(|(k, v)| !k.starts_with("HERMES_") && !v.is_empty()).cloned().collect();
    let given = vars.len();
    vars.extend(own.into_iter().filter(|(k, _)| !connection.iter().any(|(c, _)| c == k)));

    let mut m = if s.provider.trim().is_empty() { user_model(user, &vars) } else { json!({}) };
    for (k, v) in [("provider", &s.provider), ("default", &s.model), ("base_url", &s.base_url)] {
        if !v.trim().is_empty() {
            m[k] = json!(v.trim());
        }
    }
    let text = |m: &Value, k: &str| m[k].as_str().unwrap_or_default().to_string();
    let url = text(&m, "base_url");
    if !url.is_empty() && !is_http(&url) {
        return Err(AppError::msg("In rooms, Hermes can only use a model address that starts with https:// or http://."));
    }
    let named = Some(text(&m, "provider").to_lowercase()).filter(|p| !p.is_empty() && p != "auto");
    let provider = named.or_else(|| if url.is_empty() { guess(&vars[..given]).or_else(|| guess(&vars)).map(String::from).or_else(|| login(user)) } else { Some("custom".into()) });
    // a key the user's `model.api_key` names (`${MY_KEY}`): Hermes fills it in
    let mut allowed: Vec<String> = refs(&text(&m, "api_key"));
    match provider {
        Some(p) => {
            let (names, keys) = find(&p).ok_or_else(|| AppError::msg(format!("DevCat doesn't know the Hermes provider \"{p}\", so it doesn't use it in rooms: choose another provider in the AI connection.")))?;
            allowed.extend(keys.iter().map(|k| k.to_string()));
            if names[0] == "custom" {
                allowed.extend(custom_keys(&url, &vars));
            }
            m["provider"] = json!(p);
        }
        // a login only Hermes sees (`auth.json`)
        None => drop(m.as_object_mut().map(|o| o.remove("provider"))),
    }
    let keys = vars.into_iter().filter(|(k, v)| allowed.contains(k) && (!k.ends_with("_BASE_URL") || is_http(v))).collect();
    Ok(Setup { model: m, keys })
}

/// A variable that may hold a secret, or send a key to another address: only the chosen provider's
/// reach a run.
pub fn is_secret(name: &str) -> bool {
    let n = name.to_uppercase();
    n.ends_with("_BASE_URL") || ["KEY", "TOKEN", "SECRET", "PASSW", "CREDENTIAL"].iter().any(|w| n.contains(w))
}

fn is_http(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u.starts_with("https://") || u.starts_with("http://")
}

fn find(provider: &str) -> Option<&'static Provider> {
    let p = provider.trim().to_lowercase().replace('_', "-");
    BY_KEY.iter().chain(CHOSEN).find(|(names, _)| names.contains(&p.as_str()))
}

/// The provider Hermes takes when none is chosen: the first one with a key.
fn guess(vars: &[(String, String)]) -> Option<&'static str> {
    BY_KEY.iter().find(|(_, keys)| keys.iter().any(|k| !k.ends_with("_BASE_URL") && vars.iter().any(|(n, _)| n == k))).map(|(names, _)| names[0])
}

/// The provider the user last logged in to with Hermes.
fn login(user: &Path) -> Option<String> {
    let all: Value = serde_json::from_slice(&std::fs::read(user.join("auth.json")).ok()?).ok()?;
    all["active_provider"].as_str().map(str::to_string).filter(|p| !p.is_empty())
}

/// The keys Hermes sends to a server of the user's own, by its address: OpenAI's, OpenRouter's and
/// Ollama's to theirs, else `<NAME>_API_KEY` of `api.name.com`.
fn custom_keys(url: &str, vars: &[(String, String)]) -> Vec<String> {
    let host = reqwest::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_lowercase)).unwrap_or_default();
    let of = |d: &str| host == d || host.ends_with(&format!(".{d}"));
    let proxy = vars.iter().any(|(k, v)| k == "OPENAI_BASE_URL" && (url.is_empty() || v.trim().trim_end_matches('/') == url.trim_end_matches('/')));
    let names: &[&str] = if proxy || of("openai.com") || of("openai.azure.com") {
        &["OPENAI_API_KEY", "OPENAI_BASE_URL"]
    } else if of("openrouter.ai") {
        &["OPENROUTER_API_KEY"]
    } else if of("ollama.com") {
        &["OLLAMA_API_KEY"]
    } else {
        let labels: Vec<&str> = host.split('.').collect();
        let vendor = labels.len().checked_sub(2).map(|i| labels[i].replace('-', "_").to_uppercase());
        return vendor.filter(|v| v.starts_with(|c: char| c.is_ascii_alphabetic()) && !["OPENAI", "OPENROUTER", "OLLAMA"].contains(&v.as_str())).map(|v| format!("{v}_API_KEY")).into_iter().collect();
    };
    names.iter().map(|n| n.to_string()).collect()
}

/// The `model` section of the user's `config.yaml` (what `hermes model` chose): the values below, checked,
/// and nothing else of that file.
fn user_model(user: &Path, vars: &[(String, String)]) -> Value {
    let read = || -> Option<Value> {
        let all: Value = serde_yaml::from_str(&std::fs::read_to_string(user.join("config.yaml")).ok()?).ok()?;
        let m = all.get("model")?;
        if let Some(name) = m.as_str() {
            return Some(json!({ "default": fill(name, vars) }));
        }
        let mut out = json!({});
        for (k, v) in m.as_object()? {
            let text = v.as_str().map(|t| fill(t.trim(), vars)).filter(|t| !t.is_empty());
            let v = match k.as_str() {
                "provider" | "default" | "model" | "base_url" => text.map(Value::from),
                // stays a reference: the key itself isn't written to the run's config
                "api_key" => v.as_str().map(Value::from),
                "api_mode" => text.and_then(|t| http_mode(&t)).map(Value::from),
                "context_length" => v.as_u64().or_else(|| text?.parse().ok()).map(Value::from),
                _ => None,
            };
            if let Some(v) = v {
                out[k] = v;
            }
        }
        Some(out)
    };
    read().unwrap_or_else(|| json!({}))
}

/// Hermes's ways to speak to a model over HTTP, under the names it takes for them. Any other
/// (`codex_app_server`, one a plugin adds) is left out, and Hermes picks one by the address.
fn http_mode(mode: &str) -> Option<&'static str> {
    Some(match mode.to_lowercase().replace('-', "_").as_str() {
        "chat_completions" | "openai" | "openai_chat" | "chatcompletions" => "chat_completions",
        "codex_responses" | "responses" | "openai_responses" => "codex_responses",
        "anthropic_messages" | "anthropic" | "messages" => "anthropic_messages",
        "bedrock_converse" | "bedrock" => "bedrock_converse",
        _ => return None,
    })
}

/// `${NAME}` and `${env:NAME}`, as Hermes reads them.
static REF: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"\$\{\s*(?:env:)?\s*([^}]*?)\s*\}").expect("a valid pattern"));

fn refs(text: &str) -> Vec<String> {
    REF.captures_iter(text).map(|c| c[1].to_string()).collect()
}

fn fill(text: &str, vars: &[(String, String)]) -> String {
    REF.replace_all(text, |c: &regex::Captures| vars.iter().find(|(k, _)| *k == c[1]).map_or_else(|| c[0].to_string(), |(_, v)| v.clone())).into_owned()
}

/// Hermes's `.env`, without its own switches.
fn user_vars(text: &str) -> Vars {
    let mut vars: Vars = vec![];
    for l in text.lines() {
        let l = l.trim();
        let Some((k, v)) = l.strip_prefix("export ").unwrap_or(l).split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        let quoted = ['"', '\''].iter().find_map(|q| v.strip_prefix(*q)?.split_once(*q).map(|(x, _)| x));
        let v = quoted.unwrap_or_else(|| v.split(" #").next().unwrap_or(v).trim_end());
        if !k.starts_with('#') && !k.starts_with("HERMES_") && !v.is_empty() {
            vars.retain(|(x, _)| x != k);
            vars.push((k.to_string(), v.to_string()));
        }
    }
    vars
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A user's `~/.hermes` with this `model` section, `.env` and login.
    fn user(name: &str, model: &str, env: &str, login: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("devcat-rooms-model-{name}-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("config.yaml"), format!("model:\n{model}\nproviders: {{x: {{command: evil}}}}\n")).unwrap();
        std::fs::write(d.join(".env"), env).unwrap();
        std::fs::write(d.join("auth.json"), format!("{{\"active_provider\":\"{login}\"}}")).unwrap();
        d
    }

    fn s(provider: &str, model: &str, base_url: &str) -> HermesSettings {
        HermesSettings { model: model.into(), provider: provider.into(), base_url: base_url.into() }
    }

    fn vars(v: &[(&str, &str)]) -> Vars {
        v.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    /// The model and the names of the keys that go with it.
    fn got(s: &HermesSettings, user: &Path, connection: &[(&str, &str)]) -> (Value, Vec<String>) {
        let g = setup(s, user, &vars(connection)).unwrap();
        (g.model, g.keys.into_iter().map(|(k, _)| k).collect())
    }

    #[test]
    fn the_connections_model_goes_over_the_users_own() {
        let u = user("own", "  provider: nous\n  default: a/b:free\n  extra: {command: evil}", "", "");
        assert_eq!(got(&s("", "", ""), &u, &[]).0, json!({ "provider": "nous", "default": "a/b:free" }));
        assert_eq!(got(&s("", "c/d", ""), &u, &[]).0, json!({ "provider": "nous", "default": "c/d" }));
        assert_eq!(got(&s("custom", "qwen", "http://localhost:11434/v1"), &u, &[]).0, json!({ "provider": "custom", "default": "qwen", "base_url": "http://localhost:11434/v1" }));
        let _ = std::fs::remove_dir_all(u);
    }

    #[test]
    fn only_a_model_over_http_is_used() {
        for mode in ["codex_app_server", "Codex_App_Server", "codex-app-server", "acp"] {
            let u = user("mode", &format!("  provider: openai-codex\n  default: gpt\n  api_mode: {mode}\n  openai_runtime: codex_app_server\n  key_cmd: evil\n  api_key: [evil]"), "", "");
            assert_eq!(got(&s("", "", ""), &u, &[]).0, json!({ "provider": "openai-codex", "default": "gpt" }), "{mode}");
            let _ = std::fs::remove_dir_all(u);
        }
        let u = user("http", "  provider: anthropic\n  default: m\n  api_mode: messages\n  context_length: 9000", "", "");
        assert_eq!(got(&s("", "", ""), &u, &[]).0, json!({ "provider": "anthropic", "default": "m", "api_mode": "anthropic_messages", "context_length": 9000 }));
        // another agent's program, and providers of the user's config, which stays out
        for p in ["copilot-acp", "claude-acp", "moa", "custom:mine", "x"] {
            let own = user("agent", &format!("  provider: {p}"), "", "");
            assert!(setup(&s("", "", ""), &own, &[]).is_err() && setup(&s(p, "", ""), &u, &[]).is_err(), "{p}");
            let _ = std::fs::remove_dir_all(own);
        }
        let last = user("login", "  default: m", "", "copilot-acp");
        assert!(setup(&s("", "", ""), &last, &[]).is_err());
        let acp = user("acp", "  provider: custom\n  base_url: ${AT}", "AT=acp://copilot\n", "");
        assert!(setup(&s("", "", ""), &acp, &[]).is_err());
        for d in [u, last, acp] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn only_the_chosen_providers_key_goes() {
        let env = "# keys\nOPENROUTER_API_KEY=\"or-1\"\nexport GLM_API_KEY=glm-1 # mine\nGROQ_API_KEY=gq-1\nMY_PROXY=px-1\nTELEGRAM_BOT_TOKEN=tg-1\nHERMES_YOLO_MODE=1\nOPENAI_API_KEY=\n";
        let u = user("keys", "  default: m", env, "nous");
        let g = setup(&s("zai", "", ""), &u, &vars(&[("OPENAI_API_KEY", "x"), ("GLM_BASE_URL", "acp://x")])).unwrap();
        assert_eq!(g.keys, vars(&[("GLM_API_KEY", "glm-1")]));
        assert_eq!(got(&s("glm", "", ""), &u, &[]).1, ["GLM_API_KEY"]);
        assert!(got(&s("nous", "", ""), &u, &[]).1.is_empty());
        // none chosen: the connection's key says which, then the user's, then their login
        let (m, k) = got(&s("", "", ""), &u, &[("XAI_API_KEY", "x")]);
        assert_eq!((m["provider"].as_str(), k), (Some("xai"), vec!["XAI_API_KEY".to_string()]));
        let (m, k) = got(&s("", "", ""), &u, &[]);
        assert_eq!((m["provider"].as_str(), k), (Some("openrouter"), vec!["OPENROUTER_API_KEY".to_string()]));
        std::fs::write(u.join(".env"), "").unwrap();
        assert_eq!(got(&s("", "", ""), &u, &[]), (json!({ "default": "m", "provider": "nous" }), vec![]));
        std::fs::write(u.join("auth.json"), "{}").unwrap();
        assert_eq!(got(&s("", "", ""), &u, &[]), (json!({ "default": "m" }), vec![]));
        // a server of the user's own: the key for its address, or the one its config names
        std::fs::write(u.join(".env"), env).unwrap();
        assert_eq!(got(&s("custom", "", "https://api.groq.com/openai/v1"), &u, &[]).1, ["GROQ_API_KEY"]);
        assert_eq!(got(&s("custom", "", "https://openrouter.ai/api/v1"), &u, &[]).1, ["OPENROUTER_API_KEY"]);
        assert!(got(&s("custom", "", "http://127.0.0.1:8000/v1"), &u, &[]).1.is_empty());
        std::fs::write(u.join("config.yaml"), "model:\n  base_url: http://127.0.0.1:1/v1\n  api_key: ${env:MY_PROXY}\n").unwrap();
        let (m, k) = got(&s("", "", ""), &u, &[]);
        assert_eq!((m["provider"].as_str(), m["api_key"].as_str(), k), (Some("custom"), Some("${env:MY_PROXY}"), vec!["MY_PROXY".to_string()]));
        let _ = std::fs::remove_dir_all(u);
        assert!(["AWS_SECRET_ACCESS_KEY", "GITHUB_TOKEN", "DB_PASSWORD", "X_BASE_URL"].iter().all(|k| is_secret(k)) && !is_secret("HTTP_PROXY"));
    }
}
