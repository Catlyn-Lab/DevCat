//! A bot's own Telegram bot (made with @BotFather): long polling from the bots' process, one chat,
//! one person. It's linked with a one-time code from DevCat **and** the user's OK in DevCat, as for
//! `integrations/`. What comes from there is work or an answer, never a change of what a bot is
//! told: drafts and rule changes are answered in DevCat.
use super::engine::Engine;
use super::model::*;
use crate::error::{AppError, AppResult};
use crate::integrations::transport::{Ack, Button, Inbound, Outgoing, Telegram, Transport};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub fn token_key(bot: &str) -> String {
    format!("bot-telegram:{bot}")
}

const WAITS: &str = "The computer this bot runs on asks whether DevCat may read its keychain. Click Always Allow on its screen: until then this bot can't use Telegram. It works in DevCat meanwhile.";

const CODE_TIME: Duration = Duration::from_secs(10 * 60);

/// Someone who sent the right code and waits for the user's OK in DevCat.
#[derive(Debug, Clone)]
struct Asking {
    chat: String,
    chat_name: String,
    user: String,
}

#[derive(Default)]
struct State {
    /// Bot → its token, or None where the keychain has none or refused. Only what is here is used:
    /// macOS asks the user before it gives a secret away after each update, and that question can
    /// stay open for hours on a computer nobody sits at. So the keychain is read in the background
    /// (`learn`), only for bots with Telegram on, and never while something of the engine is locked.
    tokens: HashMap<String, Option<String>>,
    /// The keychain is being read, since then.
    reading: Option<Instant>,
    /// Bot → its polling task and the token it uses.
    polls: HashMap<String, (tokio::task::JoinHandle<()>, String)>,
    codes: HashMap<String, (String, Instant)>,
    asking: HashMap<String, Asking>,
    problems: HashMap<String, String>,
}
static STATE: Lazy<Mutex<State>> = Lazy::new(Default::default);

/// A keychain that takes longer than this waits for the user.
const ASKS: Duration = Duration::from_secs(5);

/// A bot's token. Waits for the keychain without holding anything up.
async fn token(bot: &str) -> Option<String> {
    if let Some(t) = STATE.lock().tokens.get(bot) {
        return t.clone();
    }
    let key = token_key(bot);
    tokio::task::spawn_blocking(move || crate::secrets::get(&key)).await.ok()?
}

/// Read these bots' tokens, then start what waited for them.
fn learn(e: &Arc<Engine>, bots: Vec<String>) {
    {
        let mut s = STATE.lock();
        if bots.is_empty() || s.reading.is_some() {
            return;
        }
        s.reading = Some(Instant::now());
    }
    let e = e.clone();
    tokio::spawn(async move {
        let read = tokio::task::spawn_blocking(move || bots.into_iter().map(|b| (crate::secrets::get(&token_key(&b)), b)).collect::<Vec<_>>());
        tokio::pin!(read);
        let got = match tokio::time::timeout(ASKS, &mut read).await {
            Ok(r) => r,
            Err(_) => {
                // (the window says what it waits for)
                e.changed();
                read.await
            }
        };
        {
            let mut s = STATE.lock();
            s.reading = None;
            for (token, b) in got.unwrap_or_default() {
                // (one that was set meanwhile stays)
                s.tokens.entry(b).or_insert(token);
            }
        }
        follow(&e);
        e.changed();
    });
}

/// What the window shows of a bot's Telegram besides its settings. Called with the engine's store
/// locked: it must not wait for anything.
pub fn status(bot: &Bot) -> Value {
    let s = STATE.lock();
    let (b, bot) = (bot, bot.id.as_str());
    let waits = b.telegram.enabled && !s.tokens.contains_key(bot) && s.reading.is_some_and(|t| t.elapsed() >= ASKS);
    json!({
        "code": s.codes.get(bot).filter(|(_, t)| t.elapsed() < CODE_TIME).map(|(c, _)| c.clone()),
        "asking": s.asking.get(bot).map(|a| a.chat_name.clone()),
        "problem": if waits { Some(WAITS.to_string()) } else { s.problems.get(bot).cloned() },
        "running": s.polls.contains_key(bot),
        "hasToken": s.tokens.get(bot).map_or(!b.telegram.username.is_empty(), Option::is_some),
    })
}

/// Save a token (checked with Telegram first) and make a code to link the chat.
pub async fn set_token(e: &Arc<Engine>, bot: &str, token: &str) -> AppResult<Value> {
    e.store.lock().bot(bot)?;
    let token = token.trim();
    let name = Telegram::new(token).check().await?;
    let others: Vec<String> = e.store.lock().bots.iter().filter(|b| b.id != bot && !b.telegram.username.is_empty()).map(|b| b.id.clone()).collect();
    for o in others {
        if self::token(&o).await.as_deref() == Some(token) {
            return Err(AppError::msg("Another of your bots uses this Telegram bot already: each needs its own"));
        }
    }
    let (key, t) = (token_key(bot), token.to_string());
    tokio::task::spawn_blocking(move || crate::secrets::set(&key, &t)).await.map_err(|e| AppError::msg(e.to_string()))??;
    STATE.lock().tokens.insert(bot.into(), Some(token.to_string()));
    e.set(bot, |b| {
        b.telegram.enabled = true;
        b.telegram.username = format!("@{name}");
        b.telegram.chat.clear();
        b.telegram.user.clear();
        b.telegram.chat_name.clear();
    })?;
    new_code(e, bot)
}

pub fn new_code(e: &Arc<Engine>, bot: &str) -> AppResult<Value> {
    let code = uuid::Uuid::new_v4().simple().to_string()[..8].to_uppercase();
    STATE.lock().codes.insert(bot.into(), (code, Instant::now()));
    follow(e);
    e.changed();
    let b = e.store.lock().bot(bot)?.clone();
    Ok(status(&b))
}

/// The user's OK (or no) for whoever sent the code.
pub async fn allow(e: &Arc<Engine>, bot: &str, yes: bool) -> AppResult<()> {
    let a = STATE.lock().asking.remove(bot).ok_or_else(|| AppError::msg("Nobody waits any more"))?;
    if yes {
        e.set(bot, |b| {
            b.telegram.chat = a.chat.clone();
            b.telegram.chat_name = a.chat_name.clone();
            b.telegram.user = a.user.clone();
        })?;
        let name = e.store.lock().bot(bot)?.name.clone();
        send(bot, &a.chat, Outgoing::text(format!("Linked. I'm {name}: write to me here."))).await;
    } else {
        send(bot, &a.chat, Outgoing::text("This wasn't allowed in DevCat.")).await;
        e.changed();
    }
    Ok(())
}

/// Forget a bot's token, if it had one (a keychain that isn't needed isn't asked).
pub fn forget(b: &Bot) {
    let had = STATE.lock().tokens.remove(&b.id).is_some();
    if had || !b.telegram.username.is_empty() {
        crate::rt::may_block(|| crate::secrets::delete(&token_key(&b.id)));
    }
}

pub fn remove(e: &Arc<Engine>, bot: &str) -> AppResult<()> {
    let b = e.store.lock().bot(bot)?.clone();
    forget(&b);
    e.set(bot, |b| b.telegram = TelegramSettings { instructions: b.telegram.instructions.clone(), ..Default::default() })?;
    follow(e);
    Ok(())
}

async fn send(bot: &str, chat: &str, m: Outgoing) {
    let Some(token) = token(bot).await else { return };
    let r = Telegram::new(&token).send(chat, &m).await;
    let mut s = STATE.lock();
    match r {
        Ok(()) => drop(s.problems.remove(bot)),
        Err(e) => drop(s.problems.insert(bot.into(), e.to_string())),
    }
}

/// Start polling for bots that have Telegram on, stop it for the others.
pub fn follow(e: &Arc<Engine>) {
    let on: Vec<String> = e.store.lock().bots.iter().filter(|b| b.telegram.enabled).map(|b| b.id.clone()).collect();
    let (known, unread): (Vec<String>, Vec<String>) = { let s = STATE.lock(); on.into_iter().partition(|b| s.tokens.contains_key(b)) };
    learn(e, unread);
    let mut s = STATE.lock();
    let want: HashMap<String, String> = known.into_iter().filter_map(|b| { let t = s.tokens.get(&b)?.clone()?; Some((b, t)) }).collect();
    s.polls.retain(|id, (task, token)| {
        let keep = want.get(id) == Some(token) && !task.is_finished();
        if !keep {
            task.abort();
        }
        keep
    });
    for (id, token) in want {
        if s.polls.contains_key(&id) {
            continue;
        }
        let (e, bot, t) = (e.clone(), id.clone(), token.clone());
        let task = tokio::spawn(async move {
            loop {
                let (tx, mut rx) = tokio::sync::mpsc::channel(32);
                let tg = Telegram::new(&t);
                let poll = tg.run(tx);
                tokio::pin!(poll);
                let ended = loop {
                    tokio::select! {
                        r = &mut poll => break r,
                        Some(m) = rx.recv() => heard(&e, &bot, &t, m).await,
                    }
                };
                if let Err(why) = ended {
                    // (a token that another program reads: the bot's old program, most likely)
                    STATE.lock().problems.insert(bot.clone(), why.to_string());
                    e.changed();
                }
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        });
        s.polls.insert(id, (task, token));
    }
}

async fn heard(e: &Arc<Engine>, bot: &str, token: &str, m: Inbound) {
    if STATE.lock().problems.remove(bot).is_some() {
        e.changed();
    }
    let Ok(b) = e.store.lock().bot(bot).cloned() else { return };
    let t = &b.telegram;
    let reply = |text: String| async move { send(bot, &t.chat, Outgoing::text(text)).await };
    match m {
        Inbound::Message { chat, chat_name, private, from, text } => {
            let code = text.trim().strip_prefix("/link").or(text.trim().strip_prefix("/start")).map(|c| c.trim().to_uppercase());
            if let Some(code) = code.filter(|c| !c.is_empty()) {
                let right = private && STATE.lock().codes.get(bot).is_some_and(|(c, at)| at.elapsed() < CODE_TIME && crate::remote::constant_time_eq(c.as_bytes(), code.as_bytes()));
                if right {
                    let mut s = STATE.lock();
                    s.codes.remove(bot);
                    s.asking.insert(bot.into(), Asking { chat: chat.clone(), chat_name, user: from.id });
                }
                send(bot, &chat, Outgoing::text(if right { "Now allow this chat in DevCat on your computer." } else { "That code isn't right, or it's too old. Make a new one in DevCat." })).await;
                e.changed();
                return;
            }
            // strangers get no answer
            if t.chat.is_empty() || chat != t.chat || from.id != t.user {
                return;
            }
            if text.trim() == "/stop" {
                e.stop(bot);
                return reply("Stopping.".into()).await;
            }
            if text.trim() == "/start" {
                return reply(format!("I'm {}. Write to me here; /stop stops what I'm doing.", b.name)).await;
            }
            if !t.allow_messages {
                return reply("Giving me work from Telegram is off (DevCat → my page → Telegram).".into()).await;
            }
            // the open question of the bot, answered in words
            let open = e.store.lock().chat(bot).iter().rev().find(|i| i.state == "open").filter(|i| i.kind == "question").cloned();
            let r = match open.and_then(|i| Some((i.id.clone(), i.data["questions"][0]["question"].as_str()?.to_string()))) {
                Some((id, q)) => {
                    let mut a = serde_json::Map::new();
                    a.insert(q, json!(text.trim()));
                    e.answer(bot, &id, json!({ "answers": a }), "telegram")
                }
                None => e.send(bot, &text, &[], "telegram", None, None),
            };
            if let Err(why) = r {
                reply(why.to_string()).await;
            }
        }
        Inbound::Press { chat, from, data, ack } => {
            if t.chat.is_empty() || chat != t.chat || from.id != t.user {
                return;
            }
            let done = press(e, &b, &data).unwrap_or_else(|why| why);
            answered(token, &ack, &done).await;
        }
    }
}

async fn answered(token: &str, ack: &Ack, done: &str) {
    let _ = Telegram::new(token).ack(ack, done).await;
}

/// A button under a message: checked against the settings as they are now.
fn press(e: &Arc<Engine>, b: &Bot, data: &str) -> Result<String, String> {
    let mut p = data.splitn(3, ':');
    let (what, id, n) = (p.next().unwrap_or(""), p.next().unwrap_or(""), p.next().and_then(|n| n.parse::<usize>().ok()));
    let item = e.store.lock().chat(&b.id).iter().find(|i| i.id == id).cloned().ok_or("That isn't there any more")?;
    let (answer, said) = match (what, item.kind.as_str()) {
        ("y" | "n", "approval") => {
            if !b.telegram.allow_approvals {
                return Err("Answering this from Telegram is off: answer in DevCat.".into());
            }
            (json!({ "decision": if what == "y" { "allow" } else { "deny" } }), if what == "y" { "✅ Allowed" } else { "❌ Not allowed" }.to_string())
        }
        ("o", "question") => {
            let q = &item.data["questions"][0];
            let label = q["options"][n.unwrap_or(usize::MAX)]["label"].as_str().ok_or("That isn't an answer")?;
            let mut a = serde_json::Map::new();
            a.insert(q["question"].as_str().unwrap_or("").into(), json!(label));
            (json!({ "answers": a }), format!("✅ {label}"))
        }
        _ => return Err("Answer this in DevCat.".into()),
    };
    e.answer(&b.id, id, answer, "telegram").map_err(|e| e.to_string())?;
    Ok(said)
}

/// What a new entry of the chat looks like on Telegram; None: it isn't sent. `link`: where it is in
/// DevCat Mobile.
fn message(b: &Bot, i: &Item, needs: bool, quiet: bool, link: Option<&str>) -> Option<Outgoing> {
    let mut m = words(b, i, needs, quiet)?;
    if let Some(url) = link.filter(|_| b.telegram.send_link) {
        m.buttons.push(vec![Button::Url { label: "Open in DevCat".into(), url: url.into() }]);
    }
    Some(m)
}


fn words(b: &Bot, i: &Item, needs: bool, quiet: bool) -> Option<Outgoing> {
    let t = &b.telegram;
    if !t.enabled || t.chat.is_empty() || (quiet && !needs) {
        return None;
    }
    match i.kind.as_str() {
        "text" | "say" if t.send_answers => Some(Outgoing::text(&i.text)),
        "problem" if t.send_problems => Some(Outgoing::text(format!("⚠️ {}", i.text))),
        "file" if t.send_files => Some(Outgoing::text(&i.text)),
        "approval" if needs && t.send_questions => {
            let detail = i.data["detail"].as_str().or(i.data["run"].as_str()).unwrap_or("");
            // the whole of it must be readable before it can be allowed here
            let whole = detail.chars().count() <= 1500;
            let mut m = Outgoing::text(format!("🙋 {}\n\n{}", if i.data["run"].is_string() || i.data["purpose"].is_string() { i.text.as_str() } else { "May I do this?" }, detail.chars().take(1500).collect::<String>()));
            if t.allow_approvals && whole {
                m.buttons.push(vec![Button::action("Allow", &format!("y:{}", i.id)), Button::action("Don't allow", &format!("n:{}", i.id))]);
            } else {
                m.text.push_str("\n\nAnswer in DevCat.");
            }
            Some(m)
        }
        "question" if needs && t.send_questions => {
            let mut m = Outgoing::text(format!("🙋 {}", i.text));
            let questions = i.data["questions"].as_array().map_or(0, Vec::len);
            if t.allow_messages && questions == 1 {
                for (n, o) in i.data["questions"][0]["options"].as_array().into_iter().flatten().enumerate() {
                    m.buttons.push(vec![Button::action(o["label"].as_str().unwrap_or("?"), &format!("o:{}:{n}", i.id))]);
                }
                m.text.push_str("\n\nPick one, or write your answer.");
            } else {
                m.text.push_str("\n\nAnswer in DevCat.");
            }
            Some(m)
        }
        "draft" | "change" if needs && t.send_questions => Some(Outgoing::text(format!("🙋 {}\n\nLook at it in DevCat.", i.text))),
        _ => None,
    }
}

/// `open`: what its notification opens.
pub fn tell(e: &Engine, b: &Bot, i: &Item, needs: bool, open: &Value) {
    use chrono::Timelike;
    let now = chrono::Local::now();
    let quiet = between(&b.telegram.quiet_from, &b.telegram.quiet_to, now.hour() * 60 + now.minute(), false);
    let data = e.dir();
    let link = data.parent().and_then(|d| crate::remote::place_link(d, open));
    let Some(mut m) = message(b, i, needs, quiet, link.as_deref()) else { return };
    m.text = crate::integrations::text::clip(&m.text, 3900);
    let file = (i.kind == "file").then(|| e.file(&b.id, i.data["file"].as_str().unwrap_or("")).ok()).flatten();
    let (id, chat, name) = (b.id.clone(), b.telegram.chat.clone(), i.data["name"].as_str().unwrap_or("file").to_string());
    // (in the order they were said)
    static ORDER: Lazy<tokio::sync::Mutex<()>> = Lazy::new(Default::default);
    tokio::spawn(async move {
        let _g = ORDER.lock().await;
        match file {
            Some(p) => {
                if let (Some(token), Ok(bytes)) = (token(&id).await, tokio::fs::read(p).await) {
                    let _ = Telegram::new(&token).send_file(&chat, &name, bytes, &m).await;
                }
            }
            None => send(&id, &chat, m).await,
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_to_telegram() {
        let mut b = Bot { telegram: TelegramSettings { enabled: true, chat: "1".into(), ..Default::default() }, ..Default::default() };
        let item = |kind: &str, data: Value| Item { state: "open".into(), ..Engine::item(From::default(), kind, "hello", data) };
        assert!(message(&b, &item("text", Value::Null), false, false, None).is_some());
        // quiet hours: only what needs the user
        assert!(message(&b, &item("text", Value::Null), false, true, None).is_none());
        let ask = item("approval", json!({ "detail": "git push" }));
        let m = message(&b, &ask, true, true, None).unwrap();
        assert!(m.buttons.is_empty() && m.text.contains("Answer in DevCat"));
        b.telegram.allow_approvals = true;
        assert_eq!(message(&b, &ask, true, true, None).unwrap().buttons.len(), 1);
        // one that can't be read whole is never allowed from there
        assert!(message(&b, &item("approval", json!({ "detail": "x".repeat(1501) })), true, false, None).unwrap().buttons.is_empty());
        // what a bot is told changes in DevCat only
        for k in ["draft", "change"] {
            assert!(message(&b, &item(k, Value::Null), true, false, None).unwrap().buttons.is_empty());
        }
        assert!(message(&b, &item("file", Value::Null), false, false, None).is_none(), "files are off at first");
        // the link: under the other buttons, and only while it's wanted
        let linked = |b: &Bot| message(b, &ask, true, false, Some("https://x.y/open.html#host=1")).unwrap().buttons;
        assert_eq!(linked(&b).len(), 2);
        assert!(matches!(&linked(&b)[1][0], Button::Url { url, .. } if url.ends_with("host=1")));
        b.telegram.send_link = false;
        assert_eq!(linked(&b).len(), 1);
        assert!(serde_json::from_value::<TelegramSettings>(json!({ "enabled": true })).unwrap().send_link, "on for bots from before it");
        b.telegram.chat.clear();
        assert!(message(&b, &ask, true, false, None).is_none());
    }
}
