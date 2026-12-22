//! Both adapters over real HTTP against a tiny local server that streams canned SSE responses:
//! request shape, auth headers, streaming, retries.
use devcat_harness::llm::{Delta, Request};
use devcat_harness::message::ToolSpec;
use devcat_harness::{Block, Llm, LlmConfig, Message, Protocol};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct Seen {
    path: String,
    headers: String,
    body: Value,
}

/// Serve `responses` in order (status, body) and record each request.
async fn server(responses: Vec<(u16, String)>) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    tokio::spawn(async move {
        for (status, body) in responses {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            // read headers, then the body by Content-Length
            let (head, body_start) = loop {
                let n = sock.read(&mut chunk).await.unwrap();
                buf.extend_from_slice(&chunk[..n]);
                if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break (String::from_utf8_lossy(&buf[..i]).to_string(), i + 4);
                }
            };
            let len: usize = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap())).unwrap_or(0);
            while buf.len() < body_start + len {
                let n = sock.read(&mut chunk).await.unwrap();
                buf.extend_from_slice(&chunk[..n]);
            }
            let req_body: Value = serde_json::from_slice(&buf[body_start..body_start + len]).unwrap_or(Value::Null);
            let path = head.lines().next().unwrap_or_default().split(' ').nth(1).unwrap_or_default().to_string();
            seen2.lock().unwrap().push(Seen { path, headers: head.to_lowercase(), body: req_body });
            let ctype = if status == 200 { "text/event-stream" } else { "application/json" };
            let resp = format!("HTTP/1.1 {status} X\r\ncontent-type: {ctype}\r\nretry-after: 0\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}", body.len());
            sock.write_all(resp.as_bytes()).await.unwrap();
            let _ = sock.shutdown().await;
        }
    });
    (format!("http://{addr}"), seen)
}

fn sse(events: &[Value]) -> String {
    events.iter().map(|e| format!("data: {e}\n\n")).collect()
}

fn tools() -> Vec<ToolSpec> {
    vec![ToolSpec { name: "read".into(), description: "Read a file".into(), input_schema: json!({ "type": "object", "properties": { "path": { "type": "string" } } }) }]
}

#[tokio::test]
async fn openai_compatible_streams_a_tool_call_after_a_retry() {
    let stream = sse(&[
        json!({ "choices": [{ "delta": { "role": "assistant", "content": "Reading " } }] }),
        json!({ "choices": [{ "delta": { "content": "the file." } }] }),
        json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": "call_9", "type": "function", "function": { "name": "read", "arguments": "{\"path\":\"a.txt\"}" } }] } }] }),
        json!({ "choices": [{ "delta": {}, "finish_reason": "tool_calls" }] }),
        json!({ "choices": [], "usage": { "prompt_tokens": 42, "completion_tokens": 7 } }),
    ]) + "data: [DONE]\n\n";
    // first a 503 (retried), then the stream
    let (base, seen) = server(vec![(503, r#"{"error":{"message":"overloaded"}}"#.into()), (200, stream)]).await;
    let llm = Llm::new(LlmConfig { protocol: Protocol::OpenaiChat, base_url: format!("{base}/v1"), api_key: Some("sk-test".into()), model: "qwen3".into(), max_tokens: 1000, effort: None, thinking_off: false });
    let msgs = [Message::user_text("what's in a.txt?")];
    let mut text = String::new();
    let reply = llm
        .step(&Request { system: "be brief", messages: &msgs, tools: &tools(), cache_key: None }, &mut |d| {
            if let Delta::Text(t) = d {
                text.push_str(&t);
            }
        })
        .await
        .unwrap();
    assert_eq!(text, "Reading the file.");
    assert_eq!(reply.content.last(), Some(&Block::ToolUse { id: "call_9".into(), name: "read".into(), input: json!({ "path": "a.txt" }) }));
    assert_eq!(reply.usage.input_tokens, 42);

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    let s = &seen[1];
    assert_eq!(s.path, "/v1/chat/completions");
    assert!(s.headers.contains("authorization: bearer sk-test"));
    assert_eq!(s.body["messages"][0], json!({ "role": "system", "content": "be brief" }));
    assert_eq!(s.body["tools"][0]["function"]["name"], "read");
    assert_eq!(s.body["stream"], true);
}

#[tokio::test]
async fn anthropic_streams_and_reports_errors() {
    let stream = sse(&[
        json!({ "type": "message_start", "message": { "usage": { "input_tokens": 11, "output_tokens": 1 } } }),
        json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } }),
        json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "Héllo ✓" } }),
        json!({ "type": "message_delta", "delta": { "stop_reason": "end_turn" }, "usage": { "output_tokens": 5 } }),
        json!({ "type": "message_stop" }),
    ]);
    let (base, seen) = server(vec![(200, stream), (401, r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#.into())]).await;
    let llm = Llm::new(LlmConfig { protocol: Protocol::Anthropic, base_url: base, api_key: Some("ant-key".into()), model: "claude-x".into(), max_tokens: 500, effort: None, thinking_off: false });
    let msgs = [Message::user_text("hi")];
    let reply = llm.step(&Request { system: "s", messages: &msgs, tools: &tools(), cache_key: None }, &mut |_| {}).await.unwrap();
    assert_eq!(reply.content, vec![Block::Text { text: "Héllo ✓".into() }]);
    assert_eq!((reply.usage.input_tokens, reply.usage.output_tokens), (11, 5));

    // 401 is not retried and keeps the provider's message
    let err = llm.step(&Request { system: "s", messages: &msgs, tools: &[], cache_key: None }, &mut |_| {}).await.unwrap_err();
    assert_eq!(err.to_string(), "model provider: 401 invalid x-api-key");

    let seen = seen.lock().unwrap();
    assert_eq!(seen[0].path, "/v1/messages");
    assert!(seen[0].headers.contains("x-api-key: ant-key") && seen[0].headers.contains("anthropic-version: 2023-06-01"));
    assert_eq!(seen[0].body["system"][0]["cache_control"]["type"], "ephemeral");
    assert_eq!(seen[0].body["tools"][0]["input_schema"]["type"], "object");
}

#[tokio::test]
async fn openai_responses_streams_a_tool_call_after_a_retry() {
    let stream = sse(&[
        json!({ "type": "response.created", "response": { "id": "resp_1", "status": "in_progress" } }),
        json!({ "type": "response.output_text.delta", "item_id": "msg_1", "delta": "Reading " }),
        json!({ "type": "response.output_text.delta", "item_id": "msg_1", "delta": "the file." }),
        json!({ "type": "response.output_item.added", "item": { "type": "function_call", "id": "fc_1", "call_id": "call_7", "name": "read", "arguments": "" } }),
        json!({ "type": "response.function_call_arguments.delta", "item_id": "fc_1", "delta": "{\"path\":" }),
        json!({ "type": "response.function_call_arguments.delta", "item_id": "fc_1", "delta": "\"a.txt\"}" }),
        json!({ "type": "response.output_item.done", "item": { "type": "function_call", "id": "fc_1", "call_id": "call_7", "name": "read", "arguments": "{\"path\":\"a.txt\"}" } }),
        json!({ "type": "response.completed", "response": { "status": "completed", "usage": { "input_tokens": 42, "output_tokens": 7, "input_tokens_details": { "cached_tokens": 30 } } } }),
    ]);
    let (base, seen) = server(vec![(429, r#"{"error":{"message":"rate limited"}}"#.into()), (200, stream)]).await;
    let llm = Llm::new(LlmConfig { protocol: Protocol::OpenaiResponses, base_url: format!("{base}/v1"), api_key: Some("sk-test".into()), model: "gpt-5-codex".into(), max_tokens: 1000, effort: None, thinking_off: false });
    let msgs = [Message::user_text("what's in a.txt?")];
    let mut text = String::new();
    let reply = llm
        .step(&Request { system: "be brief", messages: &msgs, tools: &tools(), cache_key: None }, &mut |d| {
            if let Delta::Text(t) = d {
                text.push_str(&t);
            }
        })
        .await
        .unwrap();
    assert_eq!(text, "Reading the file.");
    assert_eq!(reply.content.last(), Some(&Block::ToolUse { id: "call_7".into(), name: "read".into(), input: json!({ "path": "a.txt" }) }));
    assert_eq!((reply.usage.input_tokens, reply.usage.cache_read_tokens), (42, 30));

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    let s = &seen[1];
    assert_eq!(s.path, "/v1/responses");
    assert!(s.headers.contains("authorization: bearer sk-test"));
    assert_eq!(s.body["instructions"], "be brief");
    assert_eq!(s.body["input"][0], json!({ "role": "user", "content": "what's in a.txt?" }));
    assert_eq!(s.body["tools"][0]["name"], "read");
    assert_eq!((s.body["stream"].clone(), s.body["store"].clone()), (json!(true), json!(false)));
}

// ------------------------------------------------------------------ streams that break

use std::time::Duration;

fn quick(protocol: Protocol, base: String) -> Llm {
    let base_url = if protocol == Protocol::Anthropic { base } else { format!("{base}/v1") };
    Llm::new(LlmConfig { protocol, base_url, api_key: None, model: "m".into(), max_tokens: 1000, effort: None, thinking_off: false }).with_backoff(Duration::from_millis(5))
}

/// A whole Chat Completions answer: some text and a `read` call.
fn chat_answer() -> Vec<Value> {
    vec![
        json!({ "choices": [{ "delta": { "role": "assistant", "content": "Reading " } }] }),
        json!({ "choices": [{ "delta": { "content": "the file." } }] }),
        json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": "call_9", "type": "function", "function": { "name": "read", "arguments": "{\"path\":" } }] } }] }),
        json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "function": { "arguments": "\"a.txt\"}" } }] } }] }),
        json!({ "choices": [{ "delta": {}, "finish_reason": "tool_calls" }] }),
    ]
}

async fn step(llm: &Llm, deltas: &mut Vec<Delta>) -> devcat_harness::Result<devcat_harness::llm::Reply> {
    let msgs = [Message::user_text("what's in a.txt?")];
    llm.step(&Request { system: "s", messages: &msgs, tools: &tools(), cache_key: None }, &mut |d| deltas.push(d)).await
}

#[tokio::test]
async fn an_answer_cut_off_in_the_middle_is_asked_for_again() {
    // the connection closes in the middle of the call's arguments, with nothing wrong on the wire
    let cut = sse(&chat_answer()[..3]);
    let whole = sse(&chat_answer()) + "data: [DONE]\n\n";
    let (base, seen) = server(vec![(200, cut), (200, whole)]).await;
    let llm = quick(Protocol::OpenaiChat, base);
    let mut deltas = Vec::new();
    let reply = step(&llm, &mut deltas).await.unwrap();
    // not half a call handed on as if it were the answer
    assert_eq!(reply.content, vec![Block::Text { text: "Reading the file.".into() }, Block::ToolUse { id: "call_9".into(), name: "read".into(), input: json!({ "path": "a.txt" }) }]);
    assert_eq!(seen.lock().unwrap().len(), 2);
    // whoever shows the stream hears that it starts over, between the two tries
    let retry = deltas.iter().position(|d| matches!(d, Delta::Retry { attempt: 1, reason, .. } if reason.contains("before the model finished"))).expect("no retry was reported");
    assert!(deltas[..retry].contains(&Delta::Text("Reading ".into())) && deltas[retry..].contains(&Delta::Text("Reading ".into())));
}

#[tokio::test]
async fn an_answer_that_keeps_breaking_ends_with_an_error_not_with_half_of_it() {
    let cut = sse(&chat_answer()[..3]);
    let (base, seen) = server((0..5).map(|_| (200, cut.clone())).collect()).await;
    let llm = quick(Protocol::OpenaiChat, base);
    let mut deltas = Vec::new();
    let err = step(&llm, &mut deltas).await.unwrap_err();
    assert!(err.to_string().contains("before the model finished its answer"), "{err}");
    assert_eq!(seen.lock().unwrap().len(), 5);
    assert_eq!(deltas.iter().filter(|d| matches!(d, Delta::Retry { .. })).count(), 4);
}

#[tokio::test]
async fn a_server_that_never_says_it_is_done_is_believed_the_second_time() {
    // whole answers, but no finish reason and no [DONE] (some small servers)
    let quiet = sse(&[json!({ "choices": [{ "delta": { "content": "Hello." } }] })]);
    let (base, seen) = server((0..3).map(|_| (200, quiet.clone())).collect()).await;
    let llm = quick(Protocol::OpenaiChat, base);
    let mut deltas = Vec::new();
    let reply = step(&llm, &mut deltas).await.unwrap();
    assert_eq!(reply.content, vec![Block::Text { text: "Hello.".into() }]);
    assert_eq!(seen.lock().unwrap().len(), 2);
    // from then on it's taken at its word: one request a step
    let reply = step(&llm, &mut deltas).await.unwrap();
    assert_eq!(reply.content, vec![Block::Text { text: "Hello.".into() }]);
    assert_eq!(seen.lock().unwrap().len(), 3);
}

/// Serve raw HTTP responses in order, each written as it is before the connection closes.
async fn raw_server(responses: Vec<String>) -> (String, Arc<Mutex<usize>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(0));
    let seen2 = seen.clone();
    tokio::spawn(async move {
        for resp in responses {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let (head, body_start) = loop {
                let n = sock.read(&mut chunk).await.unwrap();
                buf.extend_from_slice(&chunk[..n]);
                if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break (String::from_utf8_lossy(&buf[..i]).to_string(), i + 4);
                }
            };
            let len: usize = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap())).unwrap_or(0);
            while buf.len() < body_start + len {
                let n = sock.read(&mut chunk).await.unwrap();
                buf.extend_from_slice(&chunk[..n]);
            }
            *seen2.lock().unwrap() += 1;
            sock.write_all(resp.as_bytes()).await.unwrap();
            let _ = sock.shutdown().await;
        }
    });
    (format!("http://{addr}"), seen)
}

#[tokio::test]
async fn a_connection_that_drops_after_the_answer_was_complete_keeps_the_answer() {
    // everything but the usage and [DONE] arrived, then the connection died
    let whole = sse(&chat_answer());
    let (base, seen) = raw_server(vec![ok_stream(&whole, whole.len() + 500)]).await;
    let llm = quick(Protocol::OpenaiChat, base);
    let mut deltas = Vec::new();
    let reply = step(&llm, &mut deltas).await.unwrap();
    assert_eq!(reply.content.last(), Some(&Block::ToolUse { id: "call_9".into(), name: "read".into(), input: json!({ "path": "a.txt" }) }));
    // not asked again, and nothing taken back from whoever shows it
    assert_eq!(*seen.lock().unwrap(), 1);
    assert!(!deltas.iter().any(|d| matches!(d, Delta::Retry { .. })));
}

#[tokio::test]
async fn only_a_server_that_never_said_done_is_believed_when_a_stream_just_ends() {
    let quiet = sse(&[json!({ "choices": [{ "delta": { "content": "Hello." } }] })]);
    // this one says "done": a stream of its that just ends later was cut, however whole it looks
    let mut responses = vec![(200, sse(&chat_answer()) + "data: [DONE]\n\n")];
    responses.extend((0..5).map(|_| (200, quiet.clone())));
    let (base, seen) = server(responses).await;
    let llm = quick(Protocol::OpenaiChat, base);
    let mut deltas = Vec::new();
    step(&llm, &mut deltas).await.unwrap();
    let err = step(&llm, &mut deltas).await.unwrap_err();
    assert!(err.to_string().contains("before the model finished its answer"), "{err}");
    assert_eq!(seen.lock().unwrap().len(), 6);

    // Anthropic's API always ends its messages: one without its end is never taken as whole
    let cut = sse(&[
        json!({ "type": "message_start", "message": { "usage": { "input_tokens": 11, "output_tokens": 1 } } }),
        json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } }),
        json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "Hello, and" } }),
    ]);
    let (base, seen) = server((0..5).map(|_| (200, cut.clone())).collect()).await;
    let llm = quick(Protocol::Anthropic, base);
    assert!(step(&llm, &mut deltas).await.is_err());
    assert_eq!(seen.lock().unwrap().len(), 5);
}

fn ok_stream(body: &str, declared: usize) -> String {
    format!("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\ncontent-length: {declared}\r\n\r\n{body}")
}

#[tokio::test]
async fn a_connection_that_drops_while_the_model_answers_is_tried_again() {
    let whole = sse(&[
        json!({ "type": "message_start", "message": { "usage": { "input_tokens": 11, "output_tokens": 1 } } }),
        json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } }),
        json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "Hello." } }),
        json!({ "type": "message_delta", "delta": { "stop_reason": "end_turn" }, "usage": { "output_tokens": 5 } }),
        json!({ "type": "message_stop" }),
    ]);
    // the first try promises more bytes than it sends: the connection died on the way
    let part = &whole[..whole.find("content_block_delta").unwrap() + 80];
    let (base, seen) = raw_server(vec![ok_stream(part, whole.len() + 500), ok_stream(&whole, whole.len())]).await;
    let llm = quick(Protocol::Anthropic, base);
    let mut deltas = Vec::new();
    let reply = step(&llm, &mut deltas).await.unwrap();
    assert_eq!(reply.content, vec![Block::Text { text: "Hello.".into() }]);
    assert_eq!(*seen.lock().unwrap(), 2);
    assert!(deltas.iter().any(|d| matches!(d, Delta::Retry { attempt: 1, of: 4, .. })));
}

#[tokio::test]
async fn an_overloaded_provider_in_the_middle_of_a_stream_is_tried_again_and_a_refusal_isnt() {
    let start = json!({ "type": "message_start", "message": { "usage": { "input_tokens": 11, "output_tokens": 1 } } });
    let overloaded = sse(&[start.clone(), json!({ "type": "error", "error": { "type": "overloaded_error", "message": "Overloaded" } })]);
    let whole = sse(&[
        start.clone(),
        json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } }),
        json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "Hello." } }),
        json!({ "type": "message_delta", "delta": { "stop_reason": "end_turn" }, "usage": { "output_tokens": 5 } }),
        json!({ "type": "message_stop" }),
    ]);
    let refused = sse(&[start, json!({ "type": "error", "error": { "type": "invalid_request_error", "message": "no such tool" } })]);
    let (base, seen) = server(vec![(200, overloaded), (200, whole), (200, refused)]).await;
    let llm = quick(Protocol::Anthropic, base);
    let mut deltas = Vec::new();
    assert_eq!(step(&llm, &mut deltas).await.unwrap().content, vec![Block::Text { text: "Hello.".into() }]);
    assert_eq!(seen.lock().unwrap().len(), 2);
    let err = step(&llm, &mut deltas).await.unwrap_err();
    assert_eq!(err.to_string(), "model provider: no such tool");
    assert_eq!(seen.lock().unwrap().len(), 3);
}

/// A call's arguments as they stream: the path as soon as it's whole, then the size and the end of
/// the content, from every protocol.
#[tokio::test]
async fn a_call_being_written_says_its_path_and_grows_with_every_protocol() {
    let pieces = [r#"{"path":"src/"#, r#"foo.ts","#, r#""content":"one\ntw"#, r#"o\nthree"}"#];
    let anthropic = [json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "tool_use", "id": "c1", "name": "write", "input": {} } })]
        .into_iter()
        .chain(pieces.iter().map(|p| json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "input_json_delta", "partial_json": p } })))
        .chain([json!({ "type": "message_delta", "delta": { "stop_reason": "tool_use" }, "usage": { "output_tokens": 5 } }), json!({ "type": "message_stop" })])
        .collect::<Vec<_>>();
    let chat = [json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": "c1", "function": { "name": "write", "arguments": "" } }] } }] })]
        .into_iter()
        .chain(pieces.iter().map(|p| json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "function": { "arguments": p } }] } }] })))
        .chain([json!({ "choices": [{ "delta": {}, "finish_reason": "tool_calls" }] })])
        .collect::<Vec<_>>();
    let responses = [json!({ "type": "response.output_item.added", "item": { "type": "function_call", "id": "fc_1", "call_id": "c1", "name": "write", "arguments": "" } })]
        .into_iter()
        .chain(pieces.iter().map(|p| json!({ "type": "response.function_call_arguments.delta", "item_id": "fc_1", "delta": p })))
        .chain([json!({ "type": "response.completed", "response": { "status": "completed" } })])
        .collect::<Vec<_>>();
    for (protocol, events) in [(Protocol::Anthropic, anthropic), (Protocol::OpenaiChat, chat), (Protocol::OpenaiResponses, responses)] {
        let (base, _) = server(vec![(200, sse(&events))]).await;
        let mut deltas = Vec::new();
        let reply = step(&quick(protocol, base), &mut deltas).await.unwrap();
        assert_eq!(reply.content, vec![Block::ToolUse { id: "c1".into(), name: "write".into(), input: json!({ "path": "src/foo.ts", "content": "one\ntwo\nthree" }) }]);
        let got: Vec<(Option<&str>, usize, &str)> = deltas
            .iter()
            .filter_map(|d| match d {
                Delta::ToolInput { id, input, bytes, preview } if id == "c1" => Some((input.get("path").and_then(|p| p.as_str()), *bytes, preview.as_str())),
                _ => None,
            })
            .collect();
        let whole: usize = pieces.iter().map(|p| p.len()).sum();
        assert!(got.contains(&(Some("src/foo.ts"), pieces[0].len() + pieces[1].len(), "")), "{protocol:?}: {got:?}");
        assert_eq!(got.last(), Some(&(Some("src/foo.ts"), whole, "one\ntwo\nthree")), "{protocol:?}: {got:?}");
        assert!(got.iter().all(|g| g.0.is_none_or(|p| p == "src/foo.ts")), "{protocol:?}: half a path in {got:?}");
        assert!(matches!(deltas[0], Delta::ToolStart { .. }));
    }
}

// ------------------------------------------------------------------ models that can't see

#[tokio::test]
async fn a_model_that_cant_see_images_gets_a_note_and_is_remembered() {
    let refusal = json!({ "error": { "message": "unknown variant `image_url`, expected `text`" } }).to_string();
    let answer = sse(&chat_answer()) + "data: [DONE]\n\n";
    let (base, seen) = server(vec![(400, refusal), (200, answer.clone()), (200, answer)]).await;
    let llm = quick(Protocol::OpenaiChat, base);
    let msgs = [Message { role: devcat_harness::Role::User, content: vec![Block::Text { text: "what's this?".into() }, Block::Image { media_type: "image/png".into(), data: "AAAA".into() }] }];
    for _ in 0..2 {
        let mut deltas = Vec::new();
        llm.step(&Request { system: "s", messages: &msgs, tools: &[], cache_key: None }, &mut |d| deltas.push(d)).await.unwrap();
        assert!(deltas.iter().any(|d| matches!(d, Delta::ImagesRefused { blind: true, .. })), "the chat is told");
    }
    let seen = seen.lock().unwrap();
    // refused once, then without the image; the next step doesn't try it again
    assert_eq!(seen.len(), 3);
    assert!(seen[0].body.to_string().contains("image_url"));
    for s in &seen[1..] {
        let body = s.body.to_string();
        assert!(!body.contains("image_url") && body.contains("this model can't see images"), "{body}");
    }
}

#[tokio::test]
async fn a_refusal_that_isnt_about_images_is_still_an_error() {
    let refusal = json!({ "error": { "message": "invalid tool schema" } }).to_string();
    let (base, seen) = server(vec![(400, refusal.clone()), (400, refusal)]).await;
    let llm = quick(Protocol::OpenaiChat, base);
    let msgs = [Message { role: devcat_harness::Role::User, content: vec![Block::Image { media_type: "image/png".into(), data: "AAAA".into() }] }];
    let err = llm.step(&Request { system: "s", messages: &msgs, tools: &[], cache_key: None }, &mut |_| {}).await.unwrap_err();
    assert_eq!(err.to_string(), "model provider: 400 invalid tool schema");
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_refused_image_doesnt_blind_the_model_to_later_ones() {
    use devcat_harness::Role;
    let user = |data: &str| Message { role: Role::User, content: vec![Block::Image { media_type: "image/png".into(), data: data.into() }] };
    let said = Message { role: Role::Assistant, content: vec![Block::Text { text: "ok".into() }] };
    for words in ["messages.0.content.0.image.source.base64: image exceeds 5 MB maximum", "At least one of the image dimensions exceed max allowed size: 8000 pixels", "Could not process image", "This model does not support image/tiff media type"] {
        let refusal = json!({ "error": { "message": words } }).to_string();
        let answer = sse(&chat_answer()) + "data: [DONE]\n\n";
        let (base, seen) = server(vec![(400, refusal.clone()), (200, answer.clone()), (200, answer.clone()), (400, refusal.clone()), (200, answer)]).await;
        let llm = quick(Protocol::OpenaiChat, base);
        let step = |messages: Vec<Message>| {
            let llm = &llm;
            async move {
                let mut deltas = Vec::new();
                llm.step(&Request { system: "s", messages: &messages, tools: &[], cache_key: None }, &mut |d| deltas.push(d)).await.unwrap();
                deltas.into_iter().any(|d| matches!(d, Delta::ImagesRefused { blind: false, .. }))
            }
        };
        assert!(step(vec![user("HUGE")]).await, "{words}: the chat is told");
        // a later image goes, the refused one stays a note
        assert!(!step(vec![user("HUGE"), said.clone(), user("NEXT")]).await, "{words}");
        // another bad one, after one that was taken: only it is left out
        assert!(step(vec![user("HUGE"), said.clone(), user("NEXT"), said.clone(), user("BAD")]).await, "{words}");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 5, "{words}");
        let body = |i: usize| seen[i].body.to_string();
        assert!(body(2).contains("base64,NEXT") && !body(2).contains("HUGE") && body(2).contains("the provider refused it"), "{words}: {}", body(2));
        assert!(body(4).contains("base64,NEXT") && !body(4).contains("base64,BAD"), "{words}: {}", body(4));
    }
}

/// A chat opened again has forgotten which image was refused: the good one beside it still goes.
#[tokio::test]
async fn a_reopened_chat_loses_only_the_bad_one_of_its_older_images() {
    use devcat_harness::{Role, llm::image_key};
    let image = |data: &str| Block::Image { media_type: "image/png".into(), data: data.into() };
    let user = |images: &[&str]| Message { role: Role::User, content: images.iter().map(|d| image(d)).collect() };
    let said = Message { role: Role::Assistant, content: vec![Block::Text { text: "ok".into() }] };
    let next = Message { role: Role::User, content: vec![Block::Text { text: "go on".into() }] };
    let refusal = (400, json!({ "error": { "message": "Could not process image" } }).to_string());
    let answer = (200, sse(&chat_answer()) + "data: [DONE]\n\n");
    let run = |answers: Vec<(u16, String)>, messages: Vec<Message>| async move {
        let (base, seen) = server(answers).await;
        let llm = quick(Protocol::OpenaiChat, base);
        let mut told = Vec::new();
        llm.step(&Request { system: "s", messages: &messages, tools: &[], cache_key: None }, &mut |d| if let Delta::ImagesRefused { left, .. } = d { told.push(left) }).await.unwrap();
        let last = seen.lock().unwrap().last().unwrap().body.to_string();
        (last, told)
    };
    // all, without GOOD, without BAD
    let (last, told) = run(vec![refusal.clone(), refusal.clone(), answer.clone()], vec![user(&["BAD"]), said.clone(), user(&["GOOD"]), said.clone(), next.clone()]).await;
    assert!(last.contains("base64,GOOD") && !last.contains("base64,BAD"), "{last}");
    assert!(told.is_empty(), "it was said when it was new");
    // two bad ones: a good one may go with them, so the user hears of it
    let old = vec![user(&["BAD", "GOOD", "WORSE"]), said.clone(), next];
    let (last, told) = run(vec![refusal.clone(), refusal.clone(), refusal.clone(), refusal.clone(), answer.clone()], old).await;
    assert!(!last.contains("base64,"), "{last}");
    assert_eq!(told.iter().map(Vec::len).collect::<Vec<_>>(), [3]);
    // of two new ones only the bad one is named
    let (last, told) = run(vec![refusal.clone(), refusal, answer], vec![user(&["BAD", "GOOD"])]).await;
    assert!(last.contains("base64,GOOD") && !last.contains("base64,BAD"), "{last}");
    assert_eq!(told, [vec![image_key(&image("BAD"))]]);
}

/// A bad image older than the newest ones: the good ones that went out with it come back.
#[tokio::test]
async fn older_images_left_out_with_a_bad_one_come_back() {
    use devcat_harness::Role;
    let user = |data: &str| Message { role: Role::User, content: vec![Block::Image { media_type: "image/png".into(), data: data.into() }] };
    let said = Message { role: Role::Assistant, content: vec![Block::Text { text: "ok".into() }] };
    let refusal = (400, json!({ "error": { "message": "Could not process image" } }).to_string());
    let answer = (200, sse(&chat_answer()) + "data: [DONE]\n\n");
    let names = ["BAD0", "OLD1", "OLD2", "OLD3", "NEW4", "NEW5", "NEW6", "NEW7"];
    let mut messages: Vec<Message> = names.iter().flat_map(|n| [user(n), said.clone()]).collect();
    messages.push(Message { role: Role::User, content: vec![Block::Text { text: "go on".into() }] });
    // 1: as it is, the four newest one by one, then all of them. 2: without OLD7..NEW4 it still
    // fails, without the others it goes. 3 and 4 halve those
    let mut answers = vec![refusal.clone(); 5];
    answers.push(answer.clone());
    for _ in 0..3 {
        answers.extend([refusal.clone(), answer.clone()]);
    }
    answers.push(answer);
    let (base, seen) = server(answers).await;
    let llm = quick(Protocol::OpenaiChat, base);
    let mut left = Vec::new();
    for _ in 0..5 {
        llm.step(&Request { system: "s", messages: &messages, tools: &[], cache_key: None }, &mut |_| {}).await.unwrap();
        let body = seen.lock().unwrap().last().unwrap().body.to_string();
        left.push(names.iter().filter(|n| !body.contains(&format!("base64,{n}"))).copied().collect::<Vec<_>>());
    }
    assert_eq!(left, [names.to_vec(), names[..4].to_vec(), names[..2].to_vec(), vec!["BAD0"], vec!["BAD0"]]);
    assert_eq!(seen.lock().unwrap().len(), 13);
}

/// The bad image leaves the history (a summary) while it's in doubt with a good one: the good one
/// goes again.
#[tokio::test]
async fn a_doubted_image_goes_again_once_another_suspect_left_the_history() {
    use devcat_harness::Role;
    let image = |data: &str| Block::Image { media_type: "image/png".into(), data: data.into() };
    let messages = |images: &[&str]| {
        [
            Message { role: Role::User, content: images.iter().map(|d| image(d)).collect() },
            Message { role: Role::Assistant, content: vec![Block::Text { text: "ok".into() }] },
            Message { role: Role::User, content: vec![Block::Text { text: "go on".into() }] },
        ]
    };
    let refusal = (400, json!({ "error": { "message": "Could not process image" } }).to_string());
    let answer = (200, sse(&chat_answer()) + "data: [DONE]\n\n");
    // all, each alone, then without any: both are in doubt
    let (base, seen) = server(vec![refusal.clone(), refusal.clone(), refusal, answer.clone(), answer]).await;
    let llm = quick(Protocol::OpenaiChat, base);
    for images in [&["BAD", "GOOD"][..], &["GOOD"]] {
        llm.step(&Request { system: "s", messages: &messages(images), tools: &[], cache_key: None }, &mut |_| {}).await.unwrap();
    }
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 5);
    let last = seen[4].body.to_string();
    assert!(last.contains("base64,GOOD"), "{last}");
}

/// A refusal that has nothing to do with the images: two more requests, however many there are.
#[tokio::test]
async fn a_refusal_without_a_word_about_images_is_settled_in_three_requests() {
    use devcat_harness::Role;
    let image = |data: String| Block::Image { media_type: "image/png".into(), data };
    let messages = [
        Message { role: Role::User, content: (0..6).map(|i| image(format!("OLD{i}"))).collect() },
        Message { role: Role::Assistant, content: vec![Block::Text { text: "ok".into() }] },
        Message { role: Role::User, content: (0..6).map(|i| image(format!("NEW{i}"))).collect() },
    ];
    let refusal = (400, json!({ "error": { "message": "invalid tool schema" } }).to_string());
    let (base, seen) = server(vec![refusal; 9]).await;
    let llm = quick(Protocol::OpenaiChat, base);
    let err = llm.step(&Request { system: "s", messages: &messages, tools: &[], cache_key: None }, &mut |_| {}).await.unwrap_err();
    assert_eq!(err.to_string(), "model provider: 400 invalid tool schema");
    assert_eq!(seen.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn only_words_about_taking_no_images_at_all_are_remembered() {
    for words in ["unknown variant `image_url`, expected `text`", "This model does not support vision", "model does not support image input", "x-7b is not a multimodal model", "No endpoints found that support image input", "Image input is not supported - you may need to provide the mmproj", "Invalid content type. image_url is only supported by certain models.", "At most 0 image(s) may be provided in one request."] {
        let refusal = json!({ "error": { "message": words } }).to_string();
        let answer = sse(&chat_answer()) + "data: [DONE]\n\n";
        let (base, seen) = server(vec![(400, refusal), (200, answer.clone()), (200, answer)]).await;
        let llm = quick(Protocol::OpenaiChat, base);
        for data in ["AAAA", "BBBB"] {
            let msgs = [Message { role: devcat_harness::Role::User, content: vec![Block::Image { media_type: "image/png".into(), data: data.into() }] }];
            llm.step(&Request { system: "s", messages: &msgs, tools: &[], cache_key: None }, &mut |_| {}).await.unwrap();
        }
        assert_eq!(seen.lock().unwrap().len(), 3, "{words}: a later image isn't tried");
    }
}
