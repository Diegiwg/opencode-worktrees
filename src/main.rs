//! A small Rune app for viewing OpenCode sessions and cleaning up worktrees.
//! All data comes from the `opencode api` CLI, so no ports, tokens or secrets live here.
//! Sessions and worktrees are loaded in parallel threads; worktree removal is never forced.

#![forbid(unsafe_code)]

use rune::tok::{self, type_};
use rune::{AppSpec, Cx, El, ScrollSpec, Tx, Waker, col, row, text};
use serde::Deserialize;
use serde_json::Value;
use std::process::Command;
use std::sync::{Arc, Mutex};

#[derive(Clone, Deserialize, Default)]
struct Session {
    #[serde(default)]
    title: String,
    #[serde(default)]
    directory: String,
}

#[derive(Clone, Deserialize, Default)]
struct Worktree {
    #[serde(default, rename = "projectID")]
    project_id: String,
    #[serde(default)]
    directory: String,
    #[serde(default)]
    strategy: String,
}

#[derive(Default)]
struct Shared {
    sessions: Option<Vec<Session>>,
    worktrees: Option<Vec<Worktree>>,
    notes: Vec<String>,
}

struct State {
    sessions: Vec<Session>,
    worktrees: Vec<Worktree>,
    notes: Vec<String>,
    selected: Option<(String, String)>,
    confirming: bool,
    wake: Option<Waker>,
    shared: Arc<Mutex<Shared>>,
}

impl Default for State {
    fn default() -> Self {
        State {
            sessions: Vec::new(),
            worktrees: Vec::new(),
            notes: vec!["Ready. Press Refresh to load from OpenCode.".to_string()],
            selected: None,
            confirming: false,
            wake: None,
            shared: Arc::new(Mutex::new(Shared::default())),
        }
    }
}

fn lock(shared: &Arc<Mutex<Shared>>) -> std::sync::MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

fn opencode_json(args: &[&str]) -> Result<Value, String> {
    let out = Command::new("opencode")
        .args(args)
        .output()
        .map_err(|e| format!("cannot run opencode: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("invalid JSON: {e}"))
}

fn values(v: &Value) -> Vec<Value> {
    if let Some(a) = v.as_array() {
        return a.clone();
    }
    v.get("data").and_then(Value::as_array).cloned().unwrap_or_default()
}

fn load_sessions() -> Result<Vec<Session>, String> {
    let v = opencode_json(&["api", "get", "/api/session?limit=2000"])?;
    Ok(values(&v)
        .iter()
        .map(|x| Session {
            title: x.get("title").and_then(Value::as_str).unwrap_or("(untitled)").to_string(),
            directory: x
                .get("location")
                .and_then(|l| l.get("directory"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        })
        .collect())
}

fn load_worktrees() -> Result<Vec<Worktree>, String> {
    let projects = values(&opencode_json(&["api", "get", "/api/project"])?);
    let ids: Vec<String> = projects
        .iter()
        .filter_map(|p| p.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();

    let found = Arc::new(Mutex::new(Vec::new()));
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for id in ids {
            let found = found.clone();
            handles.push(scope.spawn(move || {
                let path = format!("/api/worktree?projectID={id}");
                let Ok(v) = opencode_json(&["api", "get", &path]) else { return };
                for item in values(&v) {
                    let mut wt = Worktree::default();
                    if let Ok(parsed) = serde_json::from_value::<Worktree>(item.clone()) {
                        wt = parsed;
                    }
                    wt.project_id = id.clone();
                    found.lock().unwrap_or_else(|e| e.into_inner()).push(wt);
                }
            }));
        }
        for h in handles {
            let _ = h.join();
        }
    });

    let mut all = match Arc::try_unwrap(found) {
        Ok(m) => m.into_inner().unwrap_or_else(|e| e.into_inner()),
        Err(a) => a.lock().unwrap_or_else(|e| e.into_inner()).clone(),
    };
    all.sort_by(|a, b| a.directory.cmp(&b.directory));
    all.dedup_by(|a, b| a.directory == b.directory);
    Ok(all)
}

fn spawn_load(shared: Arc<Mutex<Shared>>, wake: Waker) {
    {
        let mut g = lock(&shared);
        g.notes.push("Loading sessions and worktrees in parallel...".to_string());
        if g.notes.len() > 6 {
            g.notes.remove(0);
        }
    }
    wake();

    let s = shared.clone();
    let w = wake.clone();
    std::thread::spawn(move || {
        let note = match load_sessions() {
            Ok(items) => {
                let n = items.len();
                lock(&s).sessions = Some(items);
                format!("Loaded {n} sessions.")
            }
            Err(e) => format!("Sessions failed: {e}"),
        };
        push_note(&s, note);
        w();
    });

    let s = shared.clone();
    std::thread::spawn(move || {
        let note = match load_worktrees() {
            Ok(items) => {
                let n = items.len();
                lock(&s).worktrees = Some(items);
                format!("Loaded {n} worktrees.")
            }
            Err(e) => format!("Worktrees failed: {e}"),
        };
        push_note(&s, note);
        wake();
    });
}

fn push_note(shared: &Arc<Mutex<Shared>>, note: String) {
    let mut g = lock(shared);
    g.notes.push(note);
    if g.notes.len() > 6 {
        g.notes.remove(0);
    }
}

fn spawn_remove(shared: Arc<Mutex<Shared>>, wake: Waker, project_id: String, directory: String) {
    let payload = serde_json::json!({
        "projectID": project_id,
        "directory": directory,
        "force": false,
    })
    .to_string();
    std::thread::spawn(move || {
        let out = Command::new("opencode")
            .args(["api", "delete", "/api/worktree", "--data", &payload])
            .output();
        let note = match out {
            Ok(o) if o.status.success() => format!("Removed {directory}"),
            Ok(o) => format!("Remove failed: {}", String::from_utf8_lossy(&o.stderr).trim()),
            Err(e) => format!("Remove failed: {e}"),
        };
        push_note(&shared, note);
        // Reload worktrees after a successful removal.
        if let Ok(items) = load_worktrees() {
            lock(&shared).worktrees = Some(items);
        }
        wake();
    });
}

impl State {
    fn refresh(&mut self) {
        if let Some(w) = self.wake.clone() {
            spawn_load(self.shared.clone(), w);
        }
    }

    fn confirm_remove(&mut self) {
        self.confirming = false;
        let Some((pid, dir)) = self.selected.take() else { return };
        if let Some(w) = self.wake.clone() {
            spawn_remove(self.shared.clone(), w, pid, dir);
        }
    }
}

fn setup(s: &mut State, wake: Waker) {
    s.wake = Some(wake.clone());
    spawn_load(s.shared.clone(), wake);
}

fn poll(s: &mut State, _t: f64, _tx: &mut Tx) -> bool {
    let mut g = lock(&s.shared);
    let mut changed = false;
    if let Some(v) = g.sessions.take() {
        s.sessions = v;
        changed = true;
    }
    if let Some(v) = g.worktrees.take() {
        s.worktrees = v;
        changed = true;
    }
    if !g.notes.is_empty() {
        s.notes = g.notes.drain(..).collect();
        changed = true;
    }
    changed
}

fn short(path: &str) -> String {
    if path.len() <= 58 {
        return path.to_string();
    }
    format!("...{}", &path[path.len() - 55..])
}

fn view(s: &State, _cx: &mut Cx<State>) -> El {
    let t = tok::theme(true);
    let accent = tok::accent(0, true);

    let header = row().gap(14.0).center_y()
        .child(text("OpenCode Worktrees").key("title").font(type_::TITLE).color(t.text))
        .child(text(format!("{} sessions · {} worktrees", s.sessions.len(), s.worktrees.len()))
            .font(type_::LABEL).color(t.text_secondary))
        .child(text("Refresh").key("refresh").font(type_::LABEL).color(accent).on_press(|s: &mut State| s.refresh()));

    let mut sessions = col().key("sessions").gap(3.0);
    for (i, session) in s.sessions.iter().enumerate() {
        sessions = sessions.child(
            text(format!("{}  {}", short(&session.title), short(&session.directory)))
                .key(format!("session-{i}"))
                .font(type_::BODY)
                .color(t.text)
                .truncate(),
        );
    }

    let mut trees = col().key("worktrees").gap(3.0);
    for (i, wt) in s.worktrees.iter().enumerate() {
        let key = (wt.project_id.clone(), wt.directory.clone());
        let on = s.selected.as_ref() == Some(&key);
        trees = trees.child(
            row().key(format!("wt-{i}")).h(30.0).px(8.0).gap(8.0).center_y()
                .fill(if on { t.card } else { t.bg })
                .on_press(move |s: &mut State| {
                    s.selected = Some(key.clone());
                    s.confirming = false;
                })
                .child(text(format!(
                    "{}  {:<7}  {}",
                    &wt.project_id[..wt.project_id.len().min(6)],
                    if wt.strategy.is_empty() { "-" } else { &wt.strategy },
                    short(&wt.directory)
                ))
                    .grow(1.0).truncate().font(type_::BODY).color(t.text)),
        );
    }

    let action = if s.confirming {
        row().key("action").gap(10.0).center_y()
            .child(text("Remove this worktree without force?").font(type_::LABEL).color(t.text))
            .child(text("Confirm").key("confirm").font(type_::LABEL).color(accent)
                .on_press(|s: &mut State| s.confirm_remove()))
            .child(text("Cancel").key("cancel").font(type_::LABEL).color(t.text_secondary)
                .on_press(|s: &mut State| s.confirming = false))
    } else {
        row().key("action").gap(10.0).center_y()
            .child(text("Select a worktree, then remove.").font(type_::LABEL).color(t.text_secondary))
            .child(text("Remove").key("remove").font(type_::LABEL).color(accent)
                .on_press(|s: &mut State| {
                    if s.selected.is_some() {
                        s.confirming = true;
                    }
                }))
    };

    let left = col().key("left").w(390.0).gap(6.0)
        .child(text("Sessions").font(type_::TITLE).color(t.text))
        .child(sessions.scroll(ScrollSpec::stick_bottom()).shrink().min_h(0.0));
    let right = col().key("right").gap(6.0).grow(1.0)
        .child(text("Worktrees").font(type_::TITLE).color(t.text))
        .child(trees.scroll(ScrollSpec::stick_bottom()).shrink().min_h(0.0))
        .child(action);

    let mut notes = col().key("notes").gap(2.0);
    for (i, note) in s.notes.iter().enumerate() {
        notes = notes.child(text(note.clone()).key(format!("note-{i}"))
            .font(type_::LABEL).color(t.text_secondary).truncate());
    }

    col().w_full().h_full().padding(20.0).gap(12.0).fill(t.bg)
        .child(header)
        .child(row().gap(14.0).grow(1.0).min_h(0.0).child(left).child(right))
        .child(notes)
}

fn scenes() -> &'static [(&'static str, fn(&mut State))] {
    &[("empty", |_| {})]
}

fn main() {
    rune::run(AppSpec::<State> {
        scenes: scenes(),
        setup: Some(setup),
        poll: Some(poll),
        ..AppSpec::new("OpenCode Worktrees", (900.0, 620.0), State::default, view)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn the_view_builds_and_the_actions_are_findable() {
        let mut rt = Runtime::new(State::default(), view, (900.0, 620.0), Env::new(true, 2.0));
        rt.frame(0.0);
        assert!(rt.find("title").is_some());
        assert!(rt.find("refresh").is_some());
        assert!(rt.find("remove").is_some());
        assert!(rt.find("sessions").is_some());
        assert!(rt.find("worktrees").is_some());
    }
}
