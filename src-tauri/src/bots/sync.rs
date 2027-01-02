//! Bots on several computers of the user. Two DevCats that are paired (Computers, Full access)
//! tell each other which bots they have and hand over work and answers; every piece has an id, is
//! sent until the other side says it has it, and is done once. The desktop that paired asks
//! (`exchange` in `mod.rs`); the other side answers (`serve`).
use super::engine::Engine;
use super::model::*;
use super::topics::Member;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const MAX_OUT: usize = 200;
const KEEP_SEEN: usize = 2000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Other {
    name: String,
    /// {id, name, role, project, status}
    bots: Vec<Value>,
    heard_at: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Links {
    #[serde(skip)]
    file: PathBuf,
    others: HashMap<String, Other>,
    /// Computer → what it has yet to say it has.
    out: HashMap<String, Vec<Value>>,
    seen: Vec<String>,
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

impl Links {
    pub fn load(dir: &Path) -> Links {
        let file = dir.join("links.json");
        let l: Links = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Links { file, ..l }
    }

    pub fn save(&self) {
        if let Ok(b) = serde_json::to_vec(self)
            && let Err(e) = crate::network::store::write_private(&self.file, &b)
        {
            eprintln!("bots: {}: {e}", self.file.display());
        }
    }

    /// The other computers and their bots, for the window.
    pub fn directory(&self) -> Value {
        json!(self.others.iter().map(|(id, o)| json!({ "computer": id, "name": o.name, "bots": o.bots, "heardAt": o.heard_at, "waiting": self.out.get(id).map_or(0, Vec::len) })).collect::<Vec<_>>())
    }

    fn find(&self, project: &str, bot: &str) -> Option<(&String, &Other, &Value)> {
        self.others.iter().find_map(|(id, o)| Some((id, o, o.bots.iter().find(|b| s(b, "project").eq_ignore_ascii_case(project) && s(b, "name").eq_ignore_ascii_case(bot.trim()))?)))
    }

    pub fn knows(&self, project: &str, bot: &str) -> bool {
        self.find(project, bot).is_some()
    }

    pub fn team(&self, project: &str) -> Vec<String> {
        self.mates(project, |o, b| format!("{}: {} (on {}, {})", s(b, "name"), s(b, "role"), o, s(b, "status")))
    }

    /// The bots of this project elsewhere, as `f(computer, bot)` says each, always in the same order.
    pub fn mates(&self, project: &str, f: impl Fn(&str, &Value) -> String) -> Vec<String> {
        let mut all: Vec<String> = self.others.values().flat_map(|o| o.bots.iter().filter(|b| s(b, "project").eq_ignore_ascii_case(project) && b["admin"] != json!(true)).map(|b| f(&o.name, b)).collect::<Vec<_>>()).collect();
        all.sort();
        all
    }

    /// That bot, as a member of a topic here.
    pub fn member(&self, project: &str, bot: &str) -> Option<Member> {
        self.find(project, bot).map(|(_, o, b)| Member { id: String::new(), name: s(b, "name").into(), computer: o.name.clone() })
    }

    /// Queue work for a bot elsewhere. The computer's name; None: no such bot.
    pub fn give(&mut self, project: &str, bot: &str, mut body: Value) -> Option<String> {
        let (id, name, to) = self.find(project, bot).map(|(id, o, b)| (id.clone(), o.name.clone(), b["id"].clone()))?;
        body["bot"] = to;
        self.send(&id, body);
        Some(name)
    }

    /// Tell every computer that has bots of this project.
    pub fn send_all(&mut self, project: &str, body: Value) {
        let to: Vec<String> = self.others.iter().filter(|(_, o)| o.bots.iter().any(|b| s(b, "project").eq_ignore_ascii_case(project))).map(|(id, _)| id.clone()).collect();
        to.iter().for_each(|c| self.send(c, body.clone()));
    }

    pub fn send(&mut self, computer: &str, mut body: Value) {
        body["id"] = json!(uuid::Uuid::new_v4().to_string());
        let out = self.out.entry(computer.into()).or_default();
        out.push(body);
        let extra = out.len().saturating_sub(MAX_OUT);
        out.drain(..extra);
        self.save();
    }

    /// Take in what the other computer says; its new pieces to work on, and what to confirm.
    fn take(&mut self, computer: &str, name: &str, said: &Value) -> (Vec<Value>, Vec<String>) {
        let had: Vec<&str> = said["have"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if let Some(out) = self.out.get_mut(computer) {
            out.retain(|i| !had.contains(&s(i, "id")));
        }
        let bots = said["bots"].as_array().cloned().unwrap_or_default().into_iter().take(200).collect();
        self.others.insert(computer.into(), Other { name: name.chars().take(80).collect(), bots, heard_at: now_ms() });
        let mut new = vec![];
        let mut have = vec![];
        for i in said["items"].as_array().into_iter().flatten().take(MAX_OUT) {
            let id = s(i, "id").to_string();
            if id.is_empty() || id.len() > 64 {
                continue;
            }
            if !self.seen.contains(&id) {
                self.seen.push(id.clone());
                new.push(i.clone());
            }
            have.push(id);
        }
        let extra = self.seen.len().saturating_sub(KEEP_SEEN);
        self.seen.drain(..extra);
        self.save();
        (new, have)
    }
}

fn mine(e: &Engine) -> Vec<Value> {
    e.state()["bots"].as_array().into_iter().flatten().map(|b| json!({ "id": b["id"], "name": b["name"], "role": b["role"], "project": b["project"], "status": b["status"], "admin": b["admin"] })).collect()
}

/// What this computer tells `computer`.
pub fn say(e: &Engine, computer: &str, have: &[String]) -> Value {
    let bots = mine(e);
    let items = e.links.lock().out.get(computer).cloned().unwrap_or_default();
    json!({ "bots": bots, "items": items, "have": have })
}

/// What `computer` said: work for the bots here, and answers. What to confirm to it.
pub fn hear(e: &Engine, computer: &str, name: &str, said: &Value) -> Vec<String> {
    let (new, have) = e.links.lock().take(computer, name, said);
    for i in new {
        let by = s(&i, "by");
        let hops = i["hops"].as_u64().unwrap_or(0) as u32;
        let bot = s(&i, "bot");
        let by_there = || Member { name: by.into(), computer: name.into(), ..Default::default() };
        // the topic it comes from (DevCat 0.46 named one after each task: only one that is here counts)
        let topic = |to: &Bot| match s(&i, "topic") {
            "" => None,
            t if i["made"] == json!(true) => e.join(to, t, s(&i, "about"), by_there(), i["since"].as_u64().unwrap_or(0)),
            t => super::topics::named(&e.store.lock().topics, &to.project_id, t).map(|t| t.id.clone()),
        };
        let r = match s(&i, "kind") {
            "job" => serde_json::from_value::<Handover>(i["handover"].clone()).map_err(Into::into).and_then(|h| {
                let to = e.store.lock().bot(bot)?.clone();
                let id = e.assign(&to, &h, From { kind: "computer".into(), id: s(&i, "from").into(), name: format!("{by} on {name}"), computer: computer.into(), ..Default::default() }, hops)?;
                if let Some(t) = topic(&to) {
                    e.carry_to(Some(&t), "", &id);
                }
                Ok(())
            }),
            "message" => {
                // (not in the `and_then` chain of this: the lock would last through `write`)
                let to = e.store.lock().bot(bot).cloned();
                to.and_then(|to| {
                // (`user`: what the user wrote in the topic there. Still from a computer: it answers no card here)
                let via = if i["user"] == json!(true) { "user" } else { "" };
                let from = From { kind: "computer".into(), id: s(&i, "from").into(), name: format!("{by} on {name}"), computer: computer.into(), via: via.into() };
                let kind = if s(&i, "job") == "note" { "note" } else { "task" };
                let text: String = s(&i, "text").chars().take(super::engine::MAX_PASSED).collect();
                e.write(&to.id, kind, &text, from, hops, json!({ "topic": topic(&to), "msg": i["msg"], "to": i["to"], "several": i["several"] }))
                })
            }
            "topicGone" => serde_json::from_value(i["gone"].clone()).map(|g| e.topic_gone(g)).map_err(Into::into),
            // (an agent in a terminal gave it: it asks with bot_status, nobody to tell)
            "result" if bot.is_empty() => Ok(()),
            "result" => {
                let from = From { kind: "bot".into(), name: format!("{by} on {name}"), ..Default::default() };
                // the topic of the work it answers, by what was given (older DevCats don't say it)
                let given = e.store.lock().chat(bot).iter().rev().find(|g| (g.kind == "task" && g.data["computer"].is_string() || g.data["msg"].is_string() && (g.from.id == bot || g.data["passed"] == json!(true) && g.from.kind == "user")) && Engine::title(&g.text) == s(&i, "title")).map(|g| (g.data["topic"].clone(), g.job.clone(), g.data["passed"] == json!(true)));
                let (topic, job, passed) = given.unwrap_or_default();
                // (the user asked, in the topic: it's for them, and the bot whose chat keeps it has nothing to do)
                if passed {
                    e.put(bot, Engine::item(from, "text", s(&i, "text"), json!({ "about": s(&i, "title"), "topic": topic, "passed": true })));
                    continue;
                }
                // (the user stopped it there: this one isn't woken, or it would give the work again)
                let stopped = i["stopped"] == json!(true);
                e.put(bot, Engine::item(from.clone(), "text", s(&i, "text"), json!({ "about": s(&i, "title"), "topic": topic, "later": stopped })));
                if stopped {
                    continue;
                }
                e.add_job(bot, "reply", &format!("{by} answered"), &format!("{by} (on {name}) answered on \"{}\":\n\n{}", s(&i, "title"), s(&i, "text")), from, None, hops).map(|id| e.carry_to(topic.as_str(), &job, &id))
            }
            _ => Ok(()),
        };
        if let Err(why) = r {
            eprintln!("bots: from {name}: {why}");
        }
    }
    have
}

/// The other side of an exchange (a paired computer called): hear it, and answer.
pub fn serve(e: &Engine, computer: &str, name: &str, said: &Value) -> Value {
    let have = hear(e, computer, name, said);
    say(e, computer, &have)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_piece_is_done_once_and_sent_until_it_arrived() {
        let dir = std::env::temp_dir().join(format!("devcat-bots-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut l = Links::load(&dir);
        let bots = json!([{ "id": "b9", "name": "Ada", "role": "tests", "project": "Shop", "status": "idle" }]);
        l.take("mini", "Mini", &json!({ "bots": bots }));
        assert!(l.knows("shop", "ada") && !l.knows("shop", "bob") && !l.knows("other", "ada"));
        assert_eq!(l.team("Shop"), ["Ada: tests (on Mini, idle)"]);
        assert_eq!(l.give("Shop", "Ada", json!({ "kind": "job" })).as_deref(), Some("Mini"));
        let id = s(&l.out["mini"][0], "id").to_string();
        assert_eq!(l.out["mini"][0]["bot"], "b9");
        // nothing heard about it: it stays (also over a restart), then it goes
        l.take("mini", "Mini", &json!({ "have": [] }));
        let mut l = Links::load(&dir);
        assert_eq!(l.out["mini"].len(), 1);
        l.take("mini", "Mini", &json!({ "have": [id] }));
        assert!(l.out["mini"].is_empty());
        // the same piece again (its confirmation was lost): confirmed again, done once
        let said = json!({ "items": [{ "id": "i1", "kind": "job" }] });
        assert_eq!(l.take("mini", "Mini", &said).0.len(), 1);
        let (new, have) = l.take("mini", "Mini", &said);
        assert!(new.is_empty() && have == ["i1"]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
