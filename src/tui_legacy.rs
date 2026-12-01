use std::{collections::{BTreeSet, HashMap}, io::{self, Write}, time::{Duration, Instant}};

use anyhow::Result;
use chrono::Utc;
use icu_collator::Collator;
use icu_locale_core::Locale;
use ratatui::{
    backend::CrosstermBackend,
    crossterm::{cursor::{Hide, MoveTo, Show}, event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers}, execute, terminal::{self, Clear, ClearType}},
    layout::{Constraint, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
    Frame, Terminal,
};
use regex::Regex;

use crate::model::{letter_to_number, load_config, load_tasks, number_to_letter, save_config, save_tasks, Config, Task};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel { Tasks, Priorities, Stats, Projects, Contexts }
#[derive(Clone, Copy)]
enum Sort { Priority, Date, Project, Context }
#[derive(Clone)]
enum Filter { Priority(String), Project(String), Context(String), Due, Done, Active }
#[derive(Clone, Copy)]
enum PromptKind { Project, Context, Due, Edit, New, Delete, Purge, Notice, Search, Convert }
struct Prompt { kind: PromptKind, label: String, input: String, cursor: usize, old_search: String, old_index: usize, search_deadline: Option<Instant> }
struct App {
    tasks: Vec<Task>, filtered: Vec<usize>, selected: usize, element: usize,
    show_completed: bool, search: String, history: Vec<Vec<Task>>, file: Option<String>,
    help: bool, settings: bool, sort: Sort, config: Config, highlight: bool,
    panel: Panel, panel_cursor: usize, filter: Option<Filter>, prompt: Option<Prompt>,
}

fn today() -> String { Utc::now().format("%Y-%m-%d").to_string() }
fn due(task: &Task) -> bool { !task.completed && task.metadata.get("due").is_some_and(|d| d.as_str() <= today().as_str()) }
fn done_today(task: &Task) -> bool { task.completed && task.completion_date.as_deref() == Some(today().as_str()) }
fn priority_color(p: &str) -> Color {
    let c = p.chars().next().unwrap_or('Z');
    if (c.is_ascii_digit() && c <= '2') || (c.is_ascii_uppercase() && c <= 'C') { Color::Rgb(255,153,153) }
    else if (c.is_ascii_digit() && c <= '5') || (c.is_ascii_uppercase() && c <= 'F') { Color::Rgb(255,214,153) }
    else { Color::Rgb(153,204,255) }
}
fn tags(text: &str) -> (Vec<String>, Vec<String>, HashMap<String, String>) {
    let project_re = Regex::new(r"\+\S+").unwrap();
    let context_re = Regex::new(r"@\S+").unwrap();
    let meta_re = Regex::new(r"(\S+):(\S+)").unwrap();
    let projects = project_re.find_iter(text).map(|m| m.as_str()[1..].to_owned()).collect();
    let contexts = context_re.find_iter(text).map(|m| m.as_str()[1..].to_owned()).collect();
    let mut metadata = HashMap::new();
    for cap in meta_re.captures_iter(text) {
        let key = &cap[1]; let value = cap[2].split(':').next().unwrap_or("");
        if !key.starts_with('@') && !key.starts_with('+') && !value.is_empty() { metadata.insert(key.to_string(), value.to_string()); }
    }
    (projects, contexts, metadata)
}
fn remove_pattern(text: &str, pattern: &str) -> String {
    Regex::new(pattern).unwrap().replace_all(text, "").trim().to_string()
}
fn metadata_keys(task: &Task) -> Vec<&String> {
    let re = Regex::new(r"(\S+):(\S+)").unwrap();
    let mut keys = Vec::new();
    for cap in re.captures_iter(&task.text) {
        if let Some((key, _)) = task.metadata.get_key_value(&cap[1]) {
            if !keys.contains(&key) { keys.push(key); }
        }
    }
    let mut remaining: Vec<_> = task.metadata.keys().filter(|key| !keys.contains(key)).collect();
    remaining.sort();
    keys.extend(remaining);
    keys.sort_by(|a, b| {
        let array_index = |s: &str| s.parse::<u32>().ok().filter(|n| *n != u32::MAX && n.to_string() == s);
        match (array_index(a), array_index(b)) {
            (Some(a), Some(b)) => a.cmp(&b),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }
    });
    keys
}
impl App {
    fn new(file: Option<&str>) -> Result<Self> {
        let tasks = load_tasks(file)?; let mut config = load_config();
        let letters = tasks.iter().filter_map(|t| t.priority.as_deref()).any(|p| p.len() == 1 && p.as_bytes()[0].is_ascii_uppercase());
        let numbers = tasks.iter().filter_map(|t| t.priority.as_deref()).any(|p| p.len() == 1 && p.as_bytes()[0].is_ascii_digit());
        if numbers && !letters && config.priority_mode == "letter" { config.priority_mode = "number".into(); save_config(&config)?; }
        else if letters && !numbers && config.priority_mode == "number" { config.priority_mode = "letter".into(); save_config(&config)?; }
        let mut app = Self { tasks, filtered: Vec::new(), selected: 0, element: 0, show_completed: false, search: String::new(), history: Vec::new(), file: file.map(str::to_owned), help: false, settings: false, sort: Sort::Priority, config, highlight: false, panel: Panel::Tasks, panel_cursor: 0, filter: None, prompt: None };
        app.refresh(); Ok(app)
    }
    fn refresh(&mut self) {
        let locale = ["LC_ALL", "LC_COLLATE", "LANG"].iter()
            .filter_map(|key| std::env::var(key).ok())
            .find(|value| !value.is_empty())
            .and_then(|value| value.split(['.', '@']).next().map(|s| s.replace('_', "-")))
            .and_then(|value| value.parse::<Locale>().ok());
        let collator = Collator::try_new(locale.map(Into::into).unwrap_or_default(), Default::default())
            .expect("compiled ICU collation data");
        let opt_cmp = |a: Option<&str>, b: Option<&str>| match (a, b) {
            (Some(a), Some(b)) => collator.compare(a, b),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            _ => std::cmp::Ordering::Equal,
        };
        let search = self.search.to_lowercase();
        self.filtered = self.tasks.iter().enumerate().filter(|(_, t)| {
            let matched = match &self.filter {
                Some(Filter::Priority(p)) => t.priority.as_ref() == Some(p), Some(Filter::Project(p)) => t.projects.contains(p),
                Some(Filter::Context(c)) => t.contexts.contains(c), Some(Filter::Due) => due(t), Some(Filter::Done) => done_today(t),
                Some(Filter::Active) => !t.completed, None => self.show_completed || !t.completed,
            };
            matched && (search.is_empty() || t.text.to_lowercase().contains(&search) || t.projects.iter().chain(&t.contexts).any(|s| s.to_lowercase().contains(&search)))
        }).map(|(i, _)| i).collect();
        self.filtered.sort_by(|&a, &b| {
            let a = &self.tasks[a]; let b = &self.tasks[b];
            a.completed.cmp(&b.completed).then_with(|| match self.sort {
                Sort::Priority => opt_cmp(a.priority.as_deref(), b.priority.as_deref()),
                Sort::Date => opt_cmp(a.creation_date.as_deref(), b.creation_date.as_deref()),
                Sort::Project => collator.compare(a.projects.first().map(String::as_str).unwrap_or(""), b.projects.first().map(String::as_str).unwrap_or("")),
                Sort::Context => collator.compare(a.contexts.first().map(String::as_str).unwrap_or(""), b.contexts.first().map(String::as_str).unwrap_or("")),
            }).then(a.id.cmp(&b.id))
        });
        // Most actions retain the existing index, even if the selected task disappears.
    }
    fn selected_task(&self) -> Option<usize> { self.filtered.get(self.selected).copied() }
    fn history(&mut self) { self.history.push(self.tasks.clone()); if self.history.len() > 50 { self.history.remove(0); } }
    fn save(&mut self) -> Result<()> { save_tasks(&self.tasks, self.file.as_deref())?; self.refresh(); Ok(()) }
    fn priorities(&self) -> Vec<String> { if self.config.priority_mode == "letter" { ('A'..='E').map(|c| c.to_string()).collect() } else { ('0'..='4').map(|c| c.to_string()).collect() } }
    fn tag_list(&self, projects: bool) -> Vec<String> {
        let mut tags: Vec<_> = self.tasks.iter().flat_map(|t| if projects { &t.projects } else { &t.contexts }).cloned().collect::<BTreeSet<_>>().into_iter().collect();
        tags.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        tags
    }
    fn panel_count(&self) -> usize { match self.panel { Panel::Tasks => self.filtered.len(), Panel::Priorities => self.priorities().len(), Panel::Stats => 3, Panel::Projects => self.tag_list(true).len(), Panel::Contexts => self.tag_list(false).len() } }
    fn apply_filter(&mut self) {
        let filter = match self.panel {
            Panel::Priorities => self.priorities().get(self.panel_cursor).cloned().map(Filter::Priority),
            Panel::Stats => [Filter::Due, Filter::Done, Filter::Active].get(self.panel_cursor).cloned(),
            Panel::Projects => self.tag_list(true).get(self.panel_cursor).cloned().map(Filter::Project),
            Panel::Contexts => self.tag_list(false).get(self.panel_cursor).cloned().map(Filter::Context), Panel::Tasks => None,
        };
        if filter.is_some() { self.filter = filter; }
        self.selected = 0; self.panel = Panel::Tasks; self.refresh();
    }
    fn prompt(&mut self, kind: PromptKind, label: impl Into<String>, input: String) {
        self.prompt = Some(Prompt { kind, label: label.into(), cursor: input.len(), input, old_search: self.search.clone(), old_index: self.selected, search_deadline: None });
        if matches!(kind, PromptKind::Search) && !self.search.is_empty() { self.selected = 0; }
    }
    fn finish_prompt(&mut self, p: Prompt, accepted: bool) -> Result<()> {
        if !accepted { if matches!(p.kind, PromptKind::Search) { self.search = p.old_search; self.refresh(); self.selected = p.old_index.min(self.filtered.len().saturating_sub(1)); } return Ok(()); }
        let value = p.input;
        match p.kind {
            PromptKind::Search => { self.search = value; self.selected = 0; self.refresh(); }
            PromptKind::Notice => {},
            PromptKind::Convert => {
                let number = self.config.priority_mode == "letter";
                if value.is_empty() || value.eq_ignore_ascii_case("y") {
                    self.history();
                    for t in &mut self.tasks {
                        if let Some(p) = &mut t.priority {
                            *p = if number { letter_to_number(p) } else { number_to_letter(p) };
                        }
                    }
                    self.save()?;
                }
                self.config.priority_mode = if number { "number" } else { "letter" }.into(); save_config(&self.config)?;
            }
            PromptKind::New if !value.is_empty() => {
                self.history(); let id = self.tasks.iter().map(|t| t.id).max().unwrap_or(0) + 1;
                let re = Regex::new(r"^\(([A-Z])\)\s+(.+)$").unwrap();
                let (priority, text) = if let Some(c) = re.captures(&value) { (Some(c[1].to_string()), c[2].to_string()) } else { (None, value) };
                let (projects, contexts, metadata) = tags(&text);
                self.tasks.push(Task { id, completed: false, priority, completion_date: None, creation_date: Some(today()), text, projects, contexts, metadata });
                self.save()?; self.selected = self.filtered.iter().position(|&i| self.tasks[i].id == id).unwrap_or(0);
            }
            PromptKind::Purge if value.eq_ignore_ascii_case("y") => { self.history(); self.tasks.retain(|t| !t.completed); self.save()?; self.selected = self.selected.min(self.filtered.len().saturating_sub(1)); }
            PromptKind::Delete if value.eq_ignore_ascii_case("y") => { if let Some(i) = self.selected_task() { self.history(); self.tasks.remove(i); self.save()?; self.selected = self.selected.min(self.filtered.len().saturating_sub(1)); } }
            PromptKind::Edit => { if let Some(i) = self.selected_task() { if self.tasks[i].text != value { self.history(); let (projects, contexts, metadata) = tags(&value); let t = &mut self.tasks[i]; t.text = value; t.projects = projects; t.contexts = contexts; t.metadata = metadata; self.save()?; } } }
            PromptKind::Project | PromptKind::Context if !value.is_empty() => { if let Some(i) = self.selected_task() { self.history(); let t = &mut self.tasks[i]; let (list, prefix) = if matches!(p.kind, PromptKind::Project) { (&mut t.projects, '+') } else { (&mut t.contexts, '@') }; if !list.contains(&value) { list.push(value.clone()); t.text.push_str(&format!(" {prefix}{value}")); } self.save()?; } }
            PromptKind::Due if Regex::new(r"^\d{4}-\d{2}-\d{2}$").unwrap().is_match(&value) => { if let Some(i) = self.selected_task() { self.history(); let t = &mut self.tasks[i]; if t.metadata.contains_key("due") { t.text = Regex::new(r"due:\S+").unwrap().replace(&t.text, format!("due:{value}")).into_owned(); } else { t.text.push_str(&format!(" due:{value}")); } t.metadata.insert("due".into(), value); self.save()?; } }
            _ => {}
        } Ok(())
    }
    fn prompt_key(&mut self, key: KeyEvent) -> Result<()> {
        let mut p = self.prompt.take().unwrap();
        let mut changed = false;
        match key.code {
            KeyCode::Enter => return self.finish_prompt(p, true), KeyCode::Esc => return self.finish_prompt(p, false),
            KeyCode::Left => { if p.cursor > 0 { p.cursor = p.input[..p.cursor].char_indices().last().map(|(i,_)| i).unwrap_or(0); } }
            KeyCode::Right => { if p.cursor < p.input.len() { p.cursor += p.input[p.cursor..].chars().next().unwrap().len_utf8(); } }
            KeyCode::Home => p.cursor = 0, KeyCode::End => p.cursor = p.input.len(),
            KeyCode::Backspace if p.cursor > 0 => { let prev = p.input[..p.cursor].char_indices().last().unwrap().0; p.input.drain(prev..p.cursor); p.cursor = prev; changed = true; }
            KeyCode::Delete if p.cursor < p.input.len() => { let end = p.cursor + p.input[p.cursor..].chars().next().unwrap().len_utf8(); p.input.drain(p.cursor..end); changed = true; }
            KeyCode::Char('a') if key.modifiers.contains(KeyModifiers::CONTROL) => p.cursor = 0,
            KeyCode::Char('e') if key.modifiers.contains(KeyModifiers::CONTROL) => p.cursor = p.input.len(),
            KeyCode::Char(c) if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => { p.input.insert(p.cursor, c); p.cursor += c.len_utf8(); changed = true; }
            _ => {}
        }
        if changed && matches!(p.kind, PromptKind::Search) { p.search_deadline = Some(Instant::now() + Duration::from_millis(150)); }
        self.prompt = Some(p); Ok(())
    }
    fn delete_element(&mut self) -> Result<()> {
        let Some(i) = self.selected_task() else { return Ok(()) }; let t = &self.tasks[i]; let e = self.element;
        enum Part { Priority, Date, Project(String), Context(String), Metadata(String) }
        let part = if e == 1 && t.priority.is_some() { Some(Part::Priority) } else {
            let mut n = 2; let mut result = None;
            if t.creation_date.is_some() { if e == n { result = Some(Part::Date); } n += 1; }
            n += 1;
            for p in &t.projects { if e == n { result = Some(Part::Project(p.clone())); } n += 1; }
            for c in &t.contexts { if e == n { result = Some(Part::Context(c.clone())); } n += 1; }
            for k in metadata_keys(t) { if e == n { result = Some(Part::Metadata(k.clone())); } n += 1; } result
        };
        if let Some(part) = part { self.history(); let t = &mut self.tasks[i]; match part {
            Part::Priority => t.priority = None, Part::Date => t.creation_date = None,
            Part::Project(p) => { t.projects.retain(|x| x != &p); t.text = remove_pattern(&t.text, &format!(r"\+{}\b", regex::escape(&p))); }
            Part::Context(c) => { t.contexts.retain(|x| x != &c); t.text = remove_pattern(&t.text, &format!(r"@{}\b", regex::escape(&c))); }
            Part::Metadata(k) => { t.metadata.remove(&k); t.text = remove_pattern(&t.text, &format!(r"{}:\S+\b", regex::escape(&k))); }
        } self.element = self.element.saturating_sub(1); self.save()?; } Ok(())
    }
    fn key(&mut self, key: KeyEvent) -> Result<bool> {
        if self.prompt.is_some() { self.prompt_key(key)?; return Ok(false); }
        if self.settings { match key.code {
            KeyCode::Esc => self.settings = false,
            KeyCode::Char('q') if !key.modifiers.contains(KeyModifiers::CONTROL) => self.settings = false,
            KeyCode::Char('1') => { let count = self.tasks.iter().filter(|t| t.priority.is_some()).count(); if count == 0 { self.config.priority_mode = if self.config.priority_mode == "letter" { "number" } else { "letter" }.into(); save_config(&self.config)?; } else { let label = if self.config.priority_mode == "letter" { "letters to numbers (A→0, B→1, etc.)" } else { "numbers to letters (0→A, 1→B, etc.)" }; self.prompt(PromptKind::Convert, format!("Convert {count} priorities {label}? (y/n):"), "y".into()); } }
            _ => {} } return Ok(false); }
        if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c' | 'd')) { return Ok(true); }
        if self.help { self.help = false; return Ok(false); }
        if key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) { return Ok(false); }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => { if self.panel != Panel::Tasks { self.panel = Panel::Tasks; self.panel_cursor = 0; } else if self.filter.is_some() { self.filter = None; self.selected = 0; self.refresh(); } else { return Ok(true); } }
            KeyCode::Tab => { self.panel = match self.panel { Panel::Tasks => Panel::Priorities, Panel::Priorities => Panel::Stats, Panel::Stats => Panel::Projects, Panel::Projects => Panel::Contexts, Panel::Contexts => Panel::Tasks }; self.panel_cursor = 0; }
            KeyCode::Up | KeyCode::Char('k') => { if self.panel == Panel::Tasks { if self.selected > 0 { self.selected -= 1; self.element = 0; } } else { self.panel_cursor = self.panel_cursor.saturating_sub(1); } }
            KeyCode::Down | KeyCode::Char('j') => { if self.panel == Panel::Tasks { if self.selected + 1 < self.filtered.len() { self.selected += 1; self.element = 0; } } else { self.panel_cursor = (self.panel_cursor + 1).min(self.panel_count().saturating_sub(1)); } }
            KeyCode::Left | KeyCode::Char('h') if self.panel == Panel::Tasks => self.element = self.element.saturating_sub(1),
            KeyCode::Right | KeyCode::Char('l') if self.panel == Panel::Tasks => { if let Some(i) = self.selected_task() { let t = &self.tasks[i]; let count = 3 + usize::from(t.creation_date.is_some()) + t.projects.len() + t.contexts.len() + t.metadata.len(); self.element = (self.element + 1).min(count - 1); } }
            KeyCode::Enter if self.panel != Panel::Tasks => self.apply_filter(),
            KeyCode::Char('g') => { if self.panel == Panel::Tasks { self.selected = 0; self.element = 0; } else { self.panel_cursor = 0; } }
            KeyCode::Char('G') => { if self.panel == Panel::Tasks { self.selected = self.filtered.len().saturating_sub(1); self.element = 0; } else { self.panel_cursor = self.panel_count().saturating_sub(1); } }
            KeyCode::Char(' ') => { if let Some(i) = self.selected_task() { self.history(); let t = &mut self.tasks[i]; t.completed = !t.completed; t.completion_date = if t.completed { Some(today()) } else { None }; self.save()?; } }
            KeyCode::Enter | KeyCode::Char('e') => { if let Some(i) = self.selected_task() { self.prompt(PromptKind::Edit, "Edit task:", self.tasks[i].text.clone()); } }
            KeyCode::Char(c) if (self.config.priority_mode == "letter" && ('A'..='E').contains(&c)) || (self.config.priority_mode == "number" && (('0'..='4').contains(&c) || "!@#$)".contains(c))) => {
                let p = if c.is_ascii_digit() || c.is_ascii_uppercase() { c } else { let n = "!@#$%^&*()".find(c).unwrap(); if n == 9 { '0' } else { (b'1' + n as u8) as char } };
                if let Some(i) = self.selected_task() { self.history(); self.tasks[i].priority = Some(p.to_string()); self.save()?; }
            }
            KeyCode::Char('p') => self.prompt(PromptKind::Project, "Project tag (without +):", String::new()),
            KeyCode::Char('c') => self.prompt(PromptKind::Context, "Context tag (without @):", String::new()),
            KeyCode::Char('d') => self.prompt(PromptKind::Due, "Due date (YYYY-MM-DD):", String::new()),
            KeyCode::Char('n' | 'a') => self.prompt(PromptKind::New, "New task:", String::new()),
            KeyCode::Char('x') if self.selected_task().is_some() => self.prompt(PromptKind::Delete, "Delete task? (y/n):", String::new()),
            KeyCode::Backspace | KeyCode::Delete => self.delete_element()?,
            KeyCode::Char('u') => { if let Some(tasks) = self.history.pop() { self.tasks = tasks; self.save()?; } }
            KeyCode::Char('v') => { self.show_completed = !self.show_completed; self.refresh(); self.selected = self.selected.min(self.filtered.len().saturating_sub(1)); }
            KeyCode::Char('o') => self.highlight = !self.highlight,
            KeyCode::Char('/') => self.prompt(PromptKind::Search, "Search:", self.search.clone()),
            KeyCode::Char('r') => { self.tasks = load_tasks(self.file.as_deref())?; self.refresh(); }
            KeyCode::Char('s') => { self.sort = match self.sort { Sort::Priority => Sort::Date, Sort::Date => Sort::Project, Sort::Project => Sort::Context, Sort::Context => Sort::Priority }; self.refresh(); }
            KeyCode::Char('?') => self.help = true, KeyCode::Char(',') => self.settings = true,
            KeyCode::Char('z') => { let count = self.tasks.iter().filter(|t| t.completed).count(); if count == 0 { self.prompt(PromptKind::Notice, "No completed tasks to purge. Press Enter to continue.", String::new()); } else { self.prompt(PromptKind::Purge, format!("Purge {count} completed task(s)? This cannot be undone! (y/n):"), String::new()); } }
            _ => {}
        } Ok(false)
    }
}

fn task_line(t: &Task, selected: bool, element: usize, highlight: bool) -> Line<'static> {
    let mut spans = vec![Span::styled(if selected { " > " } else { "   " }, Style::default().fg(Color::Rgb(255,255,204)))];
    let bg = if highlight && due(t) { Some(Color::Rgb(255,102,102)) } else { None };
    let mut index = 0usize;
    let mut add = |text: String, color: Color, crossed: bool| {
        let mut style = Style::default().fg(color);
        if selected && index == element {
            if index > 1 && index != 2 + usize::from(t.creation_date.is_some()) { style = Style::default(); }
            style = style.add_modifier(Modifier::REVERSED);
        }
        else if let Some(bg) = bg { style = style.bg(bg); }
        if crossed { style = style.add_modifier(Modifier::CROSSED_OUT); }
        spans.push(Span::styled(text, style)); spans.push(Span::raw(" ")); index += 1;
    };
    add(if t.completed { "[✓]" } else { "[○]" }.into(), if t.completed { Color::Rgb(153,255,153) } else { Color::Rgb(179,179,179) }, false);
    add(format!("({})", t.priority.as_deref().unwrap_or("-")), t.priority.as_deref().map(priority_color).unwrap_or(Color::Rgb(179,179,179)), false);
    if let Some(date) = &t.creation_date { add(date.clone(), Color::Rgb(255,179,230), false); }
    let mut text = t.text.clone();
    for p in &t.projects { text = remove_pattern(&text, &format!(r"\+{}\b", regex::escape(p))); }
    for c in &t.contexts { text = remove_pattern(&text, &format!(r"@{}\b", regex::escape(c))); }
    for k in t.metadata.keys() { text = remove_pattern(&text, &format!(r"{}:\S+\b", regex::escape(k))); }
    add(text.split_whitespace().collect::<Vec<_>>().join(" "), if t.completed { Color::Rgb(179,179,179) } else { Color::Reset }, t.completed);
    for p in &t.projects { add(format!("+{p}"), Color::Rgb(204,153,255), false); }
    for c in &t.contexts { add(format!("@{c}"), Color::Rgb(153,255,204), false); }
    drop(add);
    for k in metadata_keys(t) {
        let is_selected = selected && index == element;
        let base = if is_selected { Style::default().add_modifier(Modifier::REVERSED) }
            else if let Some(bg) = bg { Style::default().bg(bg) } else { Style::default() };
        spans.push(Span::styled(format!("{k}:"), if is_selected { base } else { base.fg(Color::Rgb(179,179,179)) }));
        spans.push(Span::styled(t.metadata[k].clone(), if is_selected { base } else { base.fg(Color::Rgb(255,179,230)) }));
        spans.push(Span::raw(" "));
        index += 1;
    }
    Line::from(spans)
}

fn panel_lines(app: &App) -> Vec<Line<'static>> {
    let priorities = app.priorities();
    let counts: Vec<usize> = priorities.iter().map(|p| app.tasks.iter().filter(|t| !t.completed && t.priority.as_ref() == Some(p)).count()).collect();
    let max = counts.iter().copied().max().unwrap_or(0).max(1);
    let active = app.tasks.iter().filter(|t| !t.completed).count();
    let stats = [("DUE/OVERDUE:", app.tasks.iter().filter(|t| due(t)).count().to_string()), ("DONE TODAY:", app.tasks.iter().filter(|t| done_today(t)).count().to_string()), ("ACTIVE:", format!("{active}/{}", app.tasks.len()))];
    let projects = app.tag_list(true); let contexts = app.tag_list(false);
    let blocks = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let mut lines = Vec::new();
    for row in 0..6 {
        let mut spans = vec![Span::raw(" ")];
        for (i, p) in priorities.iter().enumerate() {
            let level = if counts[i] * 100 < max { 0 } else { ((counts[i] * 40 + max / 2) / max).max(usize::from(counts[i] > 0)) };
            let symbol = if row == 5 { p.clone() } else { blocks[level.saturating_sub((4-row)*8).min(8)].to_string() };
            let mut style = Style::default().fg(priority_color(p));
            if app.panel == Panel::Priorities && app.panel_cursor == i && (row == 5 || symbol != " ") { style = style.add_modifier(Modifier::REVERSED); }
            spans.push(Span::styled(symbol, style)); if i + 1 < priorities.len() { spans.push(Span::raw(" ")); }
        }
        let border_style = |panel| Style::default().fg(if app.panel == panel { Color::Rgb(255,255,204) } else { Color::Rgb(204,204,204) });
        spans.push(Span::styled(" │ ", border_style(Panel::Stats)));
        let stat_sel = app.panel == Panel::Stats && app.panel_cursor == row;
        let stat_color = match row { 0 => Color::Rgb(255,153,153), 1 => Color::Rgb(153,255,153), _ => Color::Rgb(179,179,179) };
        if let Some((label, value)) = stats.get(row) {
            let style = Style::default().fg(stat_color).add_modifier(if stat_sel { Modifier::REVERSED } else { Modifier::empty() });
            spans.push(Span::styled(if stat_sel { "> " } else { "  " }, if stat_sel { Style::default().add_modifier(Modifier::REVERSED) } else { Style::default() }));
            spans.push(Span::styled(format!("{label} "), style));
            spans.push(Span::styled(value.clone(), style.add_modifier(Modifier::BOLD)));
            spans.push(Span::raw(" ".repeat(22usize.saturating_sub(3 + label.len() + value.len()))));
        } else { spans.push(Span::raw(" ".repeat(22))); }
        spans.push(Span::styled(" │ ", border_style(Panel::Projects)));
        let project = if row < 5 { projects.get(row).map(|p| format!("+{p}")).unwrap_or_default() } else { String::new() };
        let selected = app.panel == Panel::Projects && app.panel_cursor == row && row < 5;
        if !project.is_empty() {
            spans.push(Span::styled(format!("{}{project}", if selected { "> " } else { "  " }), Style::default().fg(Color::Rgb(204,153,255)).add_modifier(if selected { Modifier::REVERSED } else { Modifier::empty() })));
        }
        spans.push(Span::raw(" ".repeat(17usize.saturating_sub(if project.is_empty() { 0 } else { 2 + project.chars().count() }))));
        spans.push(Span::styled(" │ ", border_style(Panel::Contexts)));
        let context = if row < 5 { contexts.get(row).map(|c| format!("@{c}")).unwrap_or_default() } else { String::new() };
        let selected = app.panel == Panel::Contexts && app.panel_cursor == row && row < 5;
        spans.push(Span::styled(if context.is_empty() { String::new() } else { format!("{}{context}", if selected { "> " } else { "  " }) }, Style::default().fg(Color::Rgb(153,255,204)).add_modifier(if selected { Modifier::REVERSED } else { Modifier::empty() })));
        lines.push(Line::from(spans));
    }
    lines
}

fn draw(frame: &mut Frame, app: &App) {
    let area = frame.area();
    if app.help {
        let priority = if app.config.priority_mode == "letter" { "Shift+A-E     Set priority (e.g., Shift+A for priority A)" } else { "0-4           Set priority (0=highest, 4=lowest)" };
        let help = format!("Keyboard Shortcuts\n\nNavigation:\n  ↑/k, ↓/j      Move up/down (tasks or within panels)\n  ←/h, →/l      Move left/right between task elements\n  TAB           Cycle through panels (tasks → priorities → stats → projects → contexts)\n  g, G          Go to top/bottom\n\nPanel Actions:\n  enter         (in non-task panels) Filter by selected item\n  ESC           Return to tasks panel\n\nTask Actions:\n  space         Toggle task completion\n  enter, e      Edit task text\n  {priority}\n  p             Add project tag (+tag)\n  c             Add context tag (@tag)\n  d             Add due date\n  n, a          Add new task\n  x             Delete task\n  delete/bksp   Delete selected element\n\nView:\n  v             Toggle show/hide completed tasks\n  o             Toggle highlight overdue/due today\n  /             Search/filter tasks\n  s             Cycle sort mode\n  r             Refresh from file\n\nOther:\n  u             Undo last action\n  z             Purge all completed tasks (with confirmation)\n  ,             Settings (priority mode, etc.)\n  ?             Show this help\n  q, ESC        Quit\n\nPress any key to close help...\nCurrent priority mode: {}", app.config.priority_mode);
        let mut lines = vec![Line::raw("")];
        lines.extend(help.lines().map(|line| {
            let style = if line == "Keyboard Shortcuts" {
                Style::default().fg(Color::Rgb(255,255,204)).add_modifier(Modifier::BOLD)
            } else if matches!(line, "Navigation:" | "Panel Actions:" | "Task Actions:" | "View:" | "Other:") {
                Style::default().fg(Color::Rgb(204,153,255)).add_modifier(Modifier::BOLD)
            } else if line.starts_with("Press any key") || line.starts_with("Current priority mode:") {
                Style::default().fg(Color::Rgb(179,179,179))
            } else { Style::default() };
            Line::styled(line.to_owned(), style)
        }));
        frame.render_widget(Paragraph::new(lines), area); return;
    }
    if app.settings {
        let letter = if app.config.priority_mode == "letter" { "•" } else { "○" };
        let number = if app.config.priority_mode == "number" { "•" } else { "○" };
        let mut lines = vec![
            Line::styled("Settings", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)),
            Line::raw(""),
            Line::styled("Priority Mode:", Style::default().add_modifier(Modifier::BOLD)),
            Line::from(vec![Span::raw("  "), Span::styled(format!("{letter} "), if letter == "•" { Style::default().fg(Color::Green) } else { Style::default().add_modifier(Modifier::DIM) }), Span::raw("Letter (A-E)")]),
            Line::from(vec![Span::raw("  "), Span::styled(format!("{number} "), if number == "•" { Style::default().fg(Color::Green) } else { Style::default().add_modifier(Modifier::DIM) }), Span::raw("Number (0-4)")]),
            Line::raw(""),
            Line::styled("Press 1 to toggle priority mode", Style::default().add_modifier(Modifier::DIM)),
            Line::styled("Press ESC or q to close", Style::default().add_modifier(Modifier::DIM)),
        ];
        if let Some(p) = &app.prompt {
            let before = &p.input[..p.cursor]; let mut rest = p.input[p.cursor..].chars();
            let at = rest.next().unwrap_or(' ');
            lines.push(Line::raw(""));
            lines.push(Line::from(vec![Span::styled(format!("{} ", p.label), Style::default().fg(Color::Cyan)), Span::raw(before.to_owned()), Span::styled(at.to_string(), Style::default().add_modifier(Modifier::REVERSED)), Span::raw(rest.as_str().to_owned())]));
        }
        frame.render_widget(Paragraph::new(lines), area); return;
    }
    let [main, status, _] = Layout::vertical([Constraint::Min(0), Constraint::Length(2), Constraint::Length(1)]).areas(area);
    let filter = match &app.filter {
        None => String::new(), Some(Filter::Priority(s)) => format!(" [Filter: {s}]"), Some(Filter::Project(s)) => format!(" [Filter: +{s}]"),
        Some(Filter::Context(s)) => format!(" [Filter: @{s}]"), Some(Filter::Due) => " [Filter: DUE/OVERDUE]".into(),
        Some(Filter::Done) => " [Filter: DONE TODAY]".into(), Some(Filter::Active) => " [Filter: ACTIVE]".into(),
    };
    let title = Line::from(vec![
        Span::styled("─", Style::default().fg(Color::Rgb(204,204,204))),
        Span::styled(format!(" Todo.txt ({} tasks) ", app.filtered.len()), Style::default().fg(Color::Rgb(255,255,204)).add_modifier(Modifier::BOLD)),
        Span::styled(filter.trim_start().to_owned(), Style::default().fg(Color::Rgb(255,153,153))),
    ]);
    let block = Block::default().borders(Borders::ALL).border_style(Style::default().fg(Color::Rgb(204,204,204))).title(title);
    let inner = block.inner(main); frame.render_widget(block, main);
    let [tasks_area, separator, panels] = Layout::vertical([Constraint::Min(0), Constraint::Length(1), Constraint::Length(6)]).areas(inner);
    let visible = tasks_area.height as usize;
    let start = app.selected.saturating_sub(visible / 2).min(app.filtered.len().saturating_sub(visible));
    let lines: Vec<_> = app.filtered.iter().enumerate().skip(start).take(visible).map(|(n, &i)| task_line(&app.tasks[i], n == app.selected, app.element, app.highlight)).collect();
    frame.render_widget(Paragraph::new(lines), tasks_area);
    frame.render_widget(Paragraph::new("─".repeat(separator.width as usize)).style(Style::default().fg(Color::Rgb(204,204,204))), separator);
    if separator.width > 0 {
        frame.buffer_mut()[(main.x, separator.y)].set_symbol("├").set_fg(Color::Rgb(204,204,204));
        frame.buffer_mut()[(main.right() - 1, separator.y)].set_symbol("┤").set_fg(Color::Rgb(204,204,204));
    }
    frame.render_widget(Paragraph::new(panel_lines(app)), panels);
    if let Some(p) = &app.prompt {
        let before = &p.input[..p.cursor]; let rest = &p.input[p.cursor..]; let mut chars = rest.chars();
        let at = chars.next().unwrap_or(' '); let after = chars.as_str();
        frame.render_widget(Paragraph::new(vec![Line::from(vec![Span::styled(format!("{} ", p.label), Style::default().fg(Color::Rgb(255,255,204))), Span::raw(before.to_owned()), Span::styled(at.to_string(), Style::default().add_modifier(Modifier::REVERSED)), Span::raw(after.to_owned())]), Line::styled("Enter to save, ESC to cancel", Style::default().fg(Color::Rgb(179,179,179)))]), status);
    } else {
        let panel = match app.panel { Panel::Tasks => "Tasks", Panel::Priorities => "Priorities", Panel::Stats => "Stats", Panel::Projects => "Projects", Panel::Contexts => "Contexts" };
        let sort = match app.sort { Sort::Priority => "priority", Sort::Date => "date", Sort::Project => "project", Sort::Context => "context" };
        let panel_help = if app.panel == Panel::Tasks { "" } else { " (press Enter to filter, ESC to return)" };
        let muted = Style::default().fg(Color::Rgb(179,179,179));
        let border = Style::default().fg(Color::Rgb(204,204,204));
        let shortcuts = [("?", " Help"), ("TAB", " Panels"), ("space", " Toggle Done"), ("e", " Edit"), ("n", " New"), ("v", if app.show_completed { " Hide Completed" } else { " Show All" }), ("q", " Quit")];
        let mut first = Vec::new();
        for (i, (key, label)) in shortcuts.iter().enumerate() {
            if i > 0 { first.push(Span::styled("  │  ", border)); }
            first.push(Span::styled(*key, muted));
            first.push(Span::raw(*label));
        }
        let panel_style = if app.panel == Panel::Tasks { muted } else { Style::default().fg(Color::Rgb(255,255,204)) };
        let second = Line::from(vec![
            Span::styled(format!("Panel: {panel}{panel_help}"), panel_style),
            Span::styled("  │  ", border),
            Span::styled(format!("{}Sort: {sort}", if app.show_completed { "" } else { "Hiding completed | " }), muted),
        ]);
        frame.render_widget(Paragraph::new(vec![Line::from(first), second]), status);
    }
}

struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = terminal::disable_raw_mode();
        let _ = execute!(io::stdout(), Show, Clear(ClearType::All), MoveTo(0, 0));
    }
}

pub fn run(file: Option<&str>) -> Result<()> {
    let signals = crate::terminal_signals::TerminalSignals::new()?;
    let mut app = App::new(file)?;
    terminal::enable_raw_mode()?;
    let _guard = TerminalGuard;
    execute!(io::stdout(), Hide, Clear(ClearType::All), MoveTo(0, 0))?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    loop {
        terminal.draw(|frame| draw(frame, &app))?;
        let deadline = app.prompt.as_ref().and_then(|p| p.search_deadline);
        let ready = signals.poll(deadline.map(|d| d.saturating_duration_since(Instant::now())))?;
        if signals.terminated() { break; }
        if ready {
            if let Event::Key(key) = event::read()? {
                if key.kind != KeyEventKind::Release && app.key(key)? { break; }
            }
        } else if let Some(p) = app.prompt.as_mut() {
            p.search_deadline = None;
            app.search.clone_from(&p.input);
            app.selected = 0;
            app.refresh();
        }
    }
    drop(terminal);
    drop(_guard);
    signals.exit_if_terminated();
    writeln!(io::stdout(), "✨ Done! Your tasks are saved.")?;
    Ok(())
}
