use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::LazyLock;

use anyhow::{Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug)]
pub struct Task {
    pub id: usize,
    pub completed: bool,
    pub priority: Option<String>,
    pub completion_date: Option<String>,
    pub creation_date: Option<String>,
    pub text: String,
    pub contexts: Vec<String>,
    pub projects: Vec<String>,
    pub metadata: HashMap<String, String>,
}

fn date(token: &str) -> bool {
    let b = token.as_bytes();
    b.len() == 10 && b[4] == b'-' && b[7] == b'-'
        && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

fn priority(token: &str) -> bool {
    let b = token.as_bytes();
    b.len() == 3 && b[0] == b'(' && b[2] == b')' && (b[1].is_ascii_uppercase() || b[1].is_ascii_digit())
}

fn take_token(input: &mut &str, predicate: impl FnOnce(&str) -> bool) -> Option<String> {
    let token = input.split_whitespace().next()?;
    if !predicate(token) { return None; }
    let result = token.to_owned();
    *input = input[token.len()..].trim();
    Some(result)
}

pub fn parse_line(line: &str, id: usize) -> Option<Task> {
    let mut remaining = line.trim();
    if remaining.is_empty() { return None; }
    let completed = remaining.starts_with("x ");
    let completion_date = if completed {
        remaining = remaining[2..].trim();
        take_token(&mut remaining, date)
    } else { None };
    let priority = if !completed || completion_date.is_some() {
        take_token(&mut remaining, priority).map(|p| p[1..2].to_owned())
    } else { None };
    let creation_date = take_token(&mut remaining, date);
    static CONTEXTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"@\S+").unwrap());
    static PROJECTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\+\S+").unwrap());
    static METADATA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\S+:\S+").unwrap());
    let contexts = CONTEXTS.find_iter(remaining).map(|m| m.as_str()[1..].to_owned()).collect();
    let projects = PROJECTS.find_iter(remaining).map(|m| m.as_str()[1..].to_owned()).collect();
    let mut metadata = HashMap::new();
    for m in METADATA.find_iter(remaining) {
        let mut parts = m.as_str().split(':');
        let key = parts.next().unwrap();
        let value = parts.next().unwrap_or("");
        if !key.is_empty() && !value.is_empty() && !key.starts_with('@') && !key.starts_with('+') {
            metadata.insert(key.to_owned(), value.to_owned());
        }
    }
    Some(Task { id, completed, priority, completion_date, creation_date, text: remaining.to_owned(), contexts, projects, metadata })
}

pub fn parse_todo_file(content: &str) -> Vec<Task> {
    content.split('\n').enumerate().filter_map(|(i, line)| parse_line(line, i + 1)).collect()
}

pub fn serialize_task(task: &Task) -> String {
    let mut parts = Vec::new();
    if task.completed {
        parts.push("x".to_owned());
        if let Some(date) = task.completion_date.as_ref().filter(|s| !s.is_empty()) { parts.push(date.clone()); }
    }
    if let Some(priority) = task.priority.as_ref().filter(|s| !s.is_empty()) { parts.push(format!("({priority})")); }
    if let Some(date) = task.creation_date.as_ref().filter(|s| !s.is_empty()) { parts.push(date.clone()); }
    parts.push(task.text.clone());
    parts.join(" ")
}

pub fn serialize_todo_file(tasks: &[Task]) -> String {
    let mut result = tasks.iter().map(serialize_task).collect::<Vec<_>>().join("\n");
    result.push('\n');
    result
}

pub fn detect_priority_format(tasks: &[Task]) -> &'static str {
    let (mut letters, mut numbers) = (false, false);
    for p in tasks.iter().filter_map(|t| t.priority.as_deref()) {
        letters |= is_valid_priority(p, "letter");
        numbers |= is_valid_priority(p, "number");
    }
    match (letters, numbers) { (true, true) => "mixed", (true, false) => "letter", (false, true) => "number", _ => "none" }
}

pub fn letter_to_number(letter: &str) -> String {
    match letter.encode_utf16().next() {
        Some(c) => (i32::from(c) - i32::from(b'A')).min(9).to_string(),
        None => "NaN".to_owned(),
    }
}

pub fn number_to_letter(number: &str) -> String {
    let mut input = number.trim_start();
    let negative = input.starts_with('-');
    if input.starts_with('+') || negative { input = &input[1..]; }
    let (radix, digits) = if input.starts_with("0x") || input.starts_with("0X") {
        (16, &input[2..])
    } else {
        (10, input)
    };
    let len = digits.bytes().take_while(|b| b.is_ascii_hexdigit() && (radix == 16 || b.is_ascii_digit())).count();
    let parsed = &digits[..len];
    let significant = parsed.trim_start_matches('0');
    let n = if !parsed.is_empty() && significant.is_empty() { Some(0) }
        else { i64::from_str_radix(significant, radix).ok() }
        .map(|n| if negative { -n } else { n })
        .filter(|n| (0..=9).contains(n)).unwrap_or(0);
    char::from(b'A' + n as u8).to_string()
}

pub fn is_valid_priority(priority: &str, mode: &str) -> bool {
    let b = priority.as_bytes();
    b.len() == 1 && if mode == "letter" { b[0].is_ascii_uppercase() } else { b[0].is_ascii_digit() }
}

pub fn normalize_priority(priority: Option<&str>, mode: &str) -> Option<String> {
    let p = priority.filter(|p| !p.is_empty())?;
    Some(if mode == "letter" && is_valid_priority(p, "number") { number_to_letter(p) }
        else if mode == "number" && is_valid_priority(p, "letter") { letter_to_number(p) }
        else { p.to_owned() })
}

pub fn convert_priorities(tasks: &[Task], target_format: &str) -> Vec<Task> {
    tasks.iter().cloned().map(|mut task| {
        task.priority = normalize_priority(task.priority.as_deref(), target_format);
        task
    }).collect()
}

fn default_todo_path() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("TODO_FILE").filter(|v| !v.is_empty()) { return Ok(path.into()); }
    let current = std::env::current_dir()?.join("todo.txt");
    if current.exists() { return Ok(current); }
    let home = dirs::home_dir().unwrap_or_default().join("todo.txt");
    if home.exists() { return Ok(home); }
    anyhow::bail!("No todo.txt file found!\nSearched in:\n  - Current directory: {}\n  - Home directory: {}\n\nPlease create a todo.txt file in one of these locations, or specify a path with:\n  todo -f /path/to/todo.txt\n  export TODO_FILE=/path/to/todo.txt", current.display(), home.display())
}

fn todo_path(path: Option<&str>) -> Result<PathBuf> {
    match path.filter(|p| !p.is_empty()) { Some(path) => Ok(path.into()), None => default_todo_path() }
}

pub fn load_tasks(path: Option<&str>) -> Result<Vec<Task>> {
    let path = todo_path(path)?;
    if !path.exists() { return Ok(Vec::new()); }
    let content = std::fs::read(path).context("Failed to read todo file")?;
    Ok(parse_todo_file(&String::from_utf8_lossy(&content)))
}

pub fn save_tasks(tasks: &[Task], path: Option<&str>) -> Result<()> {
    let path = todo_path(path)?;
    (|| -> Result<()> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, serialize_todo_file(tasks))?;
        Ok(())
    })().context("Failed to write todo file")
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    #[serde(rename = "priorityMode")]
    pub priority_mode: String,
    pub theme: String,
}

impl Default for Config {
    fn default() -> Self { Self { priority_mode: "letter".into(), theme: "catppuccin".into() } }
}

fn config_path() -> PathBuf {
    std::env::var_os("TODO_CONFIG").filter(|v| !v.is_empty()).map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".config/todo-tui/config.toml"))
}

pub fn load_config() -> Config {
    let path = config_path();
    if !path.exists() { return Config::default(); }
    match std::fs::read_to_string(path).context("reading config").and_then(|s| toml::from_str(&s).context("parsing config")) {
        Ok(config) => config,
        Err(error) => { eprintln!("Failed to load config, using defaults: {error:#}"); Config::default() }
    }
}

pub fn save_config(config: &Config) -> Result<()> {
    let path = config_path();
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) { std::fs::create_dir_all(parent)?; }
    // The TypeScript implementation loads the existing configuration before merging,
    // even when all supported fields are supplied.
    let _existing = load_config();
    let content = format!("# Todo TUI Configuration\n\n# Priority mode: 'letter' (A-Z) or 'number' (0-9)\npriorityMode = \"{}\"\n\n# Color theme\ntheme = \"{}\"\n", config.priority_mode, config.theme);
    if let Err(error) = std::fs::write(path, content) {
        eprintln!("Failed to save config: {error}");
        return Err(error.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_serializes_complex_tasks() {
        let line = "x 2025-12-10 (B) 2025-12-09 Buy groceries +Family @errands due:2025-12-11";
        let task = parse_line(line, 7).unwrap();
        assert_eq!(task.id, 7);
        assert!(task.completed);
        assert_eq!(task.completion_date.as_deref(), Some("2025-12-10"));
        assert_eq!(task.creation_date.as_deref(), Some("2025-12-09"));
        assert_eq!(task.priority.as_deref(), Some("B"));
        assert_eq!(task.contexts, ["errands"]);
        assert_eq!(task.projects, ["Family"]);
        assert_eq!(task.metadata.get("due").map(String::as_str), Some("2025-12-11"));
        assert_eq!(serialize_task(&task), line);
    }

    #[test]
    fn preserves_line_ids_and_empty_file_format() {
        let tasks = parse_todo_file("Task 1\n\nTask 2\n");
        assert_eq!(tasks.iter().map(|t| t.id).collect::<Vec<_>>(), [1, 3]);
        assert_eq!(serialize_todo_file(&tasks), "Task 1\nTask 2\n");
        assert_eq!(serialize_todo_file(&parse_todo_file("")), "\n");
    }

    #[test]
    fn completed_priority_requires_completion_date() {
        let task = parse_line("x (A) Task", 1).unwrap();
        assert!(task.completed);
        assert_eq!(task.priority, None);
        assert_eq!(task.text, "(A) Task");
    }

    #[test]
    fn converts_and_detects_priority_formats() {
        let tasks = parse_todo_file("(A) first\n(Z) last\n(5) number\nplain");
        assert_eq!(detect_priority_format(&tasks), "mixed");
        let numbers = convert_priorities(&tasks, "number");
        assert_eq!(numbers.iter().map(|t| t.priority.as_deref()).collect::<Vec<_>>(), [Some("0"), Some("9"), Some("5"), None]);
        let letters = convert_priorities(&numbers, "letter");
        assert_eq!(letters.iter().map(|t| t.priority.as_deref()).collect::<Vec<_>>(), [Some("A"), Some("J"), Some("F"), None]);
    }
}
