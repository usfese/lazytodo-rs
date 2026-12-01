use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::{self, IsTerminal};

use anyhow::{anyhow, Result};
use chrono::Utc;
use clap::{Arg, ArgAction, ArgMatches, Command};
use clap::error::{ContextKind, ErrorKind};
use regex::Regex;

use crate::model::{load_tasks, save_tasks, Task};

fn cli() -> Command {
    Command::new("todo")
        .about("Fast and beautiful CLI todo.txt manager")
        .args_override_self(true)
        .disable_help_subcommand(true)
        .version("1.0.0")
        .arg(Arg::new("file").short('f').long("file").value_name("path").global(true).allow_hyphen_values(true)
            .help("Path to todo.txt file (default: ~/todo.txt)"))
        .subcommand(Command::new("add").about("Add a new task")
            .arg(Arg::new("text").required(true).num_args(1..).allow_negative_numbers(true)))
        .subcommand(Command::new("list").visible_alias("ls").about("List tasks").args_override_self(true)
            .arg(Arg::new("all").short('a').long("all").action(ArgAction::SetTrue).help("Show all tasks including completed"))
            .arg(Arg::new("context").short('c').long("context").allow_hyphen_values(true).help("Filter by context (@context)"))
            .arg(Arg::new("project").short('p').long("project").allow_hyphen_values(true).help("Filter by project (+project)"))
            .arg(Arg::new("priority").long("priority").allow_hyphen_values(true).help("Filter by priority (A-Z)"))
            .arg(Arg::new("search").short('s').long("search").allow_hyphen_values(true).help("Search tasks by text")))
        .subcommand(Command::new("do").about("Mark a task as completed").arg(id_arg()))
        .subcommand(Command::new("edit").about("Edit a task").arg(id_arg())
            .arg(Arg::new("text").required(true).num_args(1..).allow_negative_numbers(true)))
        .subcommand(Command::new("delete").visible_alias("rm").about("Delete a task").arg(id_arg()))
        .subcommand(Command::new("pri").about("Set task priority (A-Z)").arg(id_arg())
            .arg(Arg::new("priority").required(true).allow_negative_numbers(true)))
        .subcommand(Command::new("depri").about("Remove task priority").arg(id_arg()))
        .subcommand(Command::new("interactive").visible_alias("i").about("Launch interactive TUI mode (original)"))
        .subcommand(Command::new("tui").about("Launch OpenTUI mode (experimental React-based TUI)"))
}

fn id_arg() -> Arg {
    Arg::new("id").required(true).allow_negative_numbers(true)
}

fn command_name(args: &[String]) -> Option<&str> {
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "-f" || arg == "--file" { iter.next(); continue; }
        if arg.starts_with("--file=") || (arg.starts_with("-f") && arg.len() > 2) { continue; }
        if !arg.starts_with('-') {
            return Some(arg);
        }
    }
    None
}

fn canonical_command(name: &str) -> &str {
    match name { "ls" => "list", "rm" => "delete", "i" => "interactive", other => other }
}

fn help(name: Option<&str>) -> String {
    let name = name.map(canonical_command);
    let (usage, description) = match name {
        None => ("todo [options] [command]", "Fast and beautiful CLI todo.txt manager"),
        Some("add") => ("todo add [options] <text...>", "Add a new task"),
        Some("list") => ("todo list|ls [options]", "List tasks"),
        Some("do") => ("todo do [options] <id>", "Mark a task as completed"),
        Some("edit") => ("todo edit [options] <id> <text...>", "Edit a task"),
        Some("delete") => ("todo delete|rm [options] <id>", "Delete a task"),
        Some("pri") => ("todo pri [options] <id> <priority>", "Set task priority (A-Z)"),
        Some("depri") => ("todo depri [options] <id>", "Remove task priority"),
        Some("interactive") => ("todo interactive|i [options]", "Launch interactive TUI mode (original)"),
        Some("tui") => ("todo tui [options]", "Launch OpenTUI mode (experimental React-based TUI)"),
        _ => return help(None),
    };
    let mut options = Vec::new();
    if name.is_none() {
        options.push(("-V, --version", "output the version number"));
        options.push(("-f, --file <path>", "Path to todo.txt file (default: ~/todo.txt)"));
    } else if name == Some("list") {
        options.extend([
            ("-a, --all", "Show all tasks including completed"),
            ("-c, --context <context>", "Filter by context (@context)"),
            ("-p, --project <project>", "Filter by project (+project)"),
            ("--priority <priority>", "Filter by priority (A-Z)"),
            ("-s, --search <text>", "Search tasks by text"),
        ]);
    }
    options.push(("-h, --help", "display help for command"));
    let commands = [
        ("add <text...>", "Add a new task"),
        ("list|ls [options]", "List tasks"),
        ("do <id>", "Mark a task as completed"),
        ("edit <id> <text...>", "Edit a task"),
        ("delete|rm <id>", "Delete a task"),
        ("pri <id> <priority>", "Set task priority (A-Z)"),
        ("depri <id>", "Remove task priority"),
        ("interactive|i", "Launch interactive TUI mode (original)"),
        ("tui", "Launch OpenTUI mode (experimental React-based TUI)"),
    ];
    let width = options.iter().map(|(term, _)| term.len())
        .chain(if name.is_none() { commands.iter().map(|(term, _)| term.len()).collect::<Vec<_>>() } else { Vec::new() })
        .max().unwrap_or(0);
    let mut output = format!("Usage: {usage}\n\n{description}\n\nOptions:\n");
    for (term, description) in options {
        output.push_str(&format!("  {term:width$}  {description}\n"));
    }
    if name.is_none() {
        output.push_str("\nCommands:\n");
        for (term, description) in commands {
            output.push_str(&format!("  {term:width$}  {description}\n"));
        }
    }
    // Commander ends help with the newline already written for the final item.
    output
}

fn suggestion(word: &str, candidates: &[&str]) -> String {
    let option = word.starts_with("--");
    let word = word.strip_prefix("--").unwrap_or(word);
    let a: Vec<_> = word.encode_utf16().collect();
    let mut best = 3;
    let mut similar = Vec::new();
    for &candidate in candidates {
        let candidate = if option { candidate.strip_prefix("--").unwrap_or(candidate) } else { candidate };
        let b: Vec<_> = candidate.encode_utf16().collect();
        if b.len() <= 1 { continue; }
        let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
        for (i, row) in d.iter_mut().enumerate() { row[0] = i; }
        for j in 0..=b.len() { d[0][j] = j; }
        for i in 1..=a.len() {
            for j in 1..=b.len() {
                d[i][j] = (d[i - 1][j] + 1).min(d[i][j - 1] + 1)
                    .min(d[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]));
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
                }
            }
        }
        let distance = d[a.len()][b.len()];
        let length = a.len().max(b.len());
        if distance <= best && length.saturating_sub(distance) * 10 > length * 4 {
            if distance < best { best = distance; similar.clear(); }
            if !similar.contains(&candidate) { similar.push(candidate); }
        }
    }
    similar.sort_unstable();
    let similar: Vec<String> = similar.iter().map(|s| if option { format!("--{s}") } else { (*s).to_owned() }).collect();
    match similar.len() {
        0 => String::new(),
        1 => format!("\n(Did you mean {}?)", similar[0]),
        _ => format!("\n(Did you mean one of {}?)", similar.join(", ")),
    }
}

fn parse_error(error: &clap::Error, args: &[String]) -> String {
    let command = command_name(args).map(canonical_command);
    let context = |kind| error.get(kind).map(ToString::to_string).unwrap_or_default();
    match error.kind() {
        ErrorKind::MissingRequiredArgument => {
            let missing = context(ContextKind::InvalidArg);
            let name = if missing.contains("id") { "id" }
                else if missing.contains("text") { "text" }
                else { "priority" };
            format!("error: missing required argument '{name}'")
        }
        ErrorKind::InvalidSubcommand | ErrorKind::UnknownArgument => {
            let invalid = context(ContextKind::InvalidSubcommand);
            let invalid = if invalid.is_empty() { context(ContextKind::InvalidArg) } else { invalid };
            let invalid = invalid.trim_matches('\'');
            if !invalid.starts_with('-') && command.is_none_or(|c| !matches!(c, "add" | "list" | "do" | "edit" | "delete" | "pri" | "depri" | "interactive" | "tui")) {
                let mut positional = 0;
                let mut args = args.iter().skip(1);
                while let Some(arg) = args.next() {
                    if arg == "-f" || arg == "--file" { args.next(); continue; }
                    if arg.starts_with('-') { continue; }
                    positional += 1;
                }
                format!("error: too many arguments. Expected 0 arguments but got {positional}.")
            } else if !invalid.starts_with('-') {
                let name = command.unwrap();
                let expected = match name { "do" | "delete" | "depri" => 1, "pri" => 2, _ => 0 };
                let received = args.iter().skip_while(|arg| canonical_command(arg) != name).skip(1)
                    .filter(|arg| !arg.starts_with('-')).count();
                let plural = if expected == 1 { "" } else { "s" };
                format!("error: too many arguments for '{name}'. Expected {expected} argument{plural} but got {received}.")
            } else {
                let choices: &[&str] = if command == Some("list") {
                    &["--all", "--context", "--project", "--priority", "--search", "--help", "--version", "--file"]
                } else { &["--help", "--version", "--file"] };
                let hint = if invalid.starts_with("--") { suggestion(invalid, choices) } else { String::new() };
                format!("error: unknown option '{invalid}'{hint}")
            }
        }
        ErrorKind::InvalidValue | ErrorKind::NoEquals | ErrorKind::WrongNumberOfValues | ErrorKind::TooFewValues => {
            let invalid = context(ContextKind::InvalidArg);
            let flags = if invalid.contains("file") { "-f, --file <path>" }
                else if invalid.contains("context") { "-c, --context <context>" }
                else if invalid.contains("project") { "-p, --project <project>" }
                else if invalid.contains("priority") { "--priority <priority>" }
                else { "-s, --search <text>" };
            format!("error: option '{flags}' argument missing")
        }
        _ => format!("error: {}", error.to_string().trim()),
    }
}

fn color_enabled(stderr: bool) -> bool {
    if let Ok(force) = std::env::var("FORCE_COLOR") {
        return match force.as_str() {
            "" | "true" => true,
            "false" => false,
            value => {
                let value = value.trim_start();
                let digits: String = value.chars().take_while(|c| c.is_ascii_digit() || *c == '-' || *c == '+').collect();
                digits.parse::<i64>().is_ok_and(|n| n > 0)
            }
        };
    }
    if std::env::var_os("TF_BUILD").is_some() && std::env::var_os("AGENT_NAME").is_some() {
        return true;
    }
    let terminal = if stderr { io::stderr().is_terminal() } else { io::stdout().is_terminal() };
    if !terminal || std::env::var("TERM").is_ok_and(|v| v == "dumb") { return false; }
    if std::env::var_os("CI").is_some() {
        return ["GITHUB_ACTIONS", "GITEA_ACTIONS", "CIRCLECI", "TRAVIS", "APPVEYOR", "GITLAB_CI", "BUILDKITE", "DRONE"]
            .iter().any(|key| std::env::var_os(key).is_some())
            || std::env::var("CI_NAME").is_ok_and(|name| name == "codeship");
    }
    true
}

fn style(text: &str, open: &str, close: &str, enabled: bool) -> String {
    if !enabled || text.is_empty() { return text.to_owned(); }
    let opens: Vec<_> = open.split(';').collect();
    let closes: Vec<_> = close.split(';').collect();
    let mut styled = text.to_owned();
    for (opening, closing) in opens.iter().zip(closes.iter().rev()) {
        styled = styled.replace(&format!("\x1b[{closing}m"), &format!("\x1b[{opening}m"));
    }
    let prefix: String = opens.iter().map(|code| format!("\x1b[{code}m")).collect();
    let suffix: String = closes.iter().map(|code| format!("\x1b[{code}m")).collect();
    format!("{prefix}{styled}{suffix}")
}

fn success(message: &str) {
    println!("{}{message}", style("✓ ", "32", "39", color_enabled(false)));
}

fn error(message: &str) -> anyhow::Error {
    anyhow!("{}{message}", style("✗ ", "31", "39", color_enabled(false)))
}

fn notice(message: &str) {
    println!("{}{message}", style("✗ ", "31", "39", color_enabled(false)));
}

fn text_arg(matches: &ArgMatches) -> String {
    matches.get_many::<String>("text").unwrap().map(String::as_str).collect::<Vec<_>>().join(" ")
}

// Commander uses parseInt, which accepts an integer prefix and reports NaN otherwise.
fn task_id(matches: &ArgMatches) -> (Option<usize>, String) {
    let input = matches.get_one::<String>("id").unwrap().trim_start();
    let re = Regex::new(r"^[+-]?(?:0[xX][0-9a-fA-F]+|[0-9]+)").unwrap();
    let Some(m) = re.find(input) else { return (None, "NaN".into()); };
    let value = m.as_str();
    let negative = value.starts_with('-');
    let unsigned = value.trim_start_matches(['+', '-']);
    let mut number = if unsigned.starts_with("0x") || unsigned.starts_with("0X") {
        unsigned[2..].bytes().fold(0.0, |n, byte| n * 16.0 + (byte as char).to_digit(16).unwrap() as f64)
    } else { unsigned.parse::<f64>().unwrap_or(f64::INFINITY) };
    if negative { number = -number; }
    let display = if number == 0.0 { "0".to_owned() }
        else if number.is_infinite() { if number.is_sign_negative() { "-Infinity".into() } else { "Infinity".into() } }
        else if number.abs() < 1e21 { format!("{number:.0}") }
        else { format!("{number:e}").replace("e", "e+") };
    let id = if number >= 0.0 && number < (usize::MAX as f64) { Some(number as usize) } else { None };
    (id, display)
}

fn extract_text(task: &mut Task, input: &str) {
    let priority = Regex::new(r"^\(([A-Z])\)\s+([^\r\n]+)$").unwrap();
    let clean = if let Some(caps) = priority.captures(input) {
        task.priority = Some(caps[1].to_owned());
        caps.get(2).unwrap().as_str()
    } else { input };
    task.text = clean.to_owned();
    let contexts = Regex::new(r"@\S+").unwrap();
    let projects = Regex::new(r"\+\S+").unwrap();
    let metadata = Regex::new(r"\S+:\S+").unwrap();
    task.contexts = contexts.find_iter(clean).map(|m| m.as_str()[1..].to_owned()).collect();
    task.projects = projects.find_iter(clean).map(|m| m.as_str()[1..].to_owned()).collect();
    task.metadata.clear();
    for m in metadata.find_iter(clean) {
        let mut parts = m.as_str().split(':');
        let key = parts.next().unwrap();
        let value = parts.next().unwrap_or("");
        if !key.is_empty() && !value.is_empty() && !key.starts_with('@') && !key.starts_with('+') {
            task.metadata.insert(key.to_owned(), value.to_owned());
        }
    }
}

fn task_line(task: &Task, color: bool) -> String {
    let mut parts = vec![style(&format!("[{}]", task.id), "2", "22", color)];
    parts.push(if task.completed { style("✓", "32", "39", color) } else { style("○", "2", "22", color) });
    if let Some(priority) = &task.priority {
        if !priority.is_empty() {
            let code = match priority.chars().next().unwrap() { c if c <= 'C' => "31", c if c <= 'F' => "33", _ => "34" };
            parts.push(style(&format!("({priority})"), code, "39", color));
        }
    }
    if let Some(date) = &task.creation_date {
        if !date.is_empty() { parts.push(style(date, "2", "22", color)); }
    }
    let mut text = task.text.clone();
    if color {
        for context in &task.contexts {
            if let Ok(re) = Regex::new(&format!(r"@{}(?-u:\b)", context)) {
                let replacement = style(&format!("@{context}"), "36", "39", true);
                text = re.replace_all(&text, regex::NoExpand(&replacement)).into_owned();
            }
        }
        for project in &task.projects {
            if let Ok(re) = Regex::new(&format!(r"\+{}(?-u:\b)", project)) {
                let replacement = style(&format!("+{project}"), "35", "39", true);
                text = re.replace_all(&text, regex::NoExpand(&replacement)).into_owned();
            }
        }
        for (key, value) in &task.metadata {
            if let Ok(re) = Regex::new(&format!(r"{key}:{value}(?-u:\b)")) {
                let replacement = format!("{}{}", style(&format!("{key}:"), "90", "39", true), style(value, "37", "39", true));
                text = re.replace_all(&text, regex::NoExpand(&replacement)).into_owned();
            }
        }
    }
    if task.completed { text = style(&text, "2;9", "29;22", color); }
    parts.push(text);
    parts.join(" ")
}

fn optional_order(a: &Option<String>, b: &Option<String>) -> Ordering {
    match (a.as_deref().filter(|s| !s.is_empty()), b.as_deref().filter(|s| !s.is_empty())) {
        (Some(a), Some(b)) => a.cmp(b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn list(matches: Option<&ArgMatches>, file: Option<&str>) -> Result<()> {
    let mut tasks = load_tasks(file)?;
    let all = matches.is_some_and(|m| m.get_flag("all"));
    let get = |key: &str| matches.and_then(|m| m.get_one::<String>(key)).filter(|s| !s.is_empty());
    let context = get("context");
    let project = get("project");
    let priority = get("priority");
    let search = get("search");
    let search_lower = search.map(|s| s.to_lowercase());
    tasks.retain(|t| (all || !t.completed)
        && context.is_none_or(|c| t.contexts.contains(c))
        && project.is_none_or(|p| t.projects.contains(p))
        && priority.is_none_or(|p| t.priority.as_ref() == Some(p))
        && search_lower.as_ref().is_none_or(|s| t.text.to_lowercase().contains(s)));
    tasks.sort_by(|a, b| a.completed.cmp(&b.completed)
        .then_with(|| optional_order(&a.priority, &b.priority))
        .then_with(|| optional_order(&a.creation_date, &b.creation_date))
        .then_with(|| a.id.cmp(&b.id)));
    let mut filters = Vec::new();
    if let Some(v) = context { filters.push(format!("@{v}")); }
    if let Some(v) = project { filters.push(format!("+{v}")); }
    if let Some(v) = priority { filters.push(format!("({v})")); }
    if let Some(v) = search { filters.push(format!("\"{v}\"")); }
    let title = if !filters.is_empty() { format!("Tasks ({})", filters.join(", ")) }
        else if all { "All Tasks".into() } else { "Active Tasks".into() };
    let color = color_enabled(false);
    println!("\n{}\n", style(&title, "1;4", "24;22", color));
    if tasks.is_empty() {
        println!("{}\n", style("  No tasks found.", "2", "22", color));
    } else {
        for task in &tasks { println!("  {}", task_line(task, color)); }
        println!("\n{}\n", style(&format!("  {} task(s)", tasks.len()), "2", "22", color));
    }
    Ok(())
}

pub fn run() -> Result<()> {
    let argv: Vec<String> = std::env::args().collect();
    let matches = match cli().try_get_matches_from(&argv) {
        Ok(matches) => matches,
        Err(error) => match error.kind() {
            ErrorKind::DisplayHelp => { print!("{}", help(command_name(&argv))); return Ok(()); }
            ErrorKind::DisplayVersion => { println!("1.0.0"); return Ok(()); }
            _ => { eprintln!("{}", parse_error(&error, &argv)); std::process::exit(1); }
        },
    };
    let file = matches.get_one::<String>("file").map(String::as_str);
    let Some((command, args)) = matches.subcommand() else { return list(None, file); };
    match command {
        "list" => list(Some(args), file),
        "interactive" => crate::tui_legacy::run(file),
        "tui" => crate::tui_modern::run(file),
        "add" => {
            let input = text_arg(args);
            let mut tasks = load_tasks(file)?;
            let mut task = Task {
                id: tasks.iter().map(|t| t.id).max().unwrap_or(0) + 1,
                completed: false, priority: None, completion_date: None,
                creation_date: Some(Utc::now().format("%Y-%m-%d").to_string()),
                text: String::new(), contexts: Vec::new(), projects: Vec::new(), metadata: HashMap::new(),
            };
            extract_text(&mut task, &input);
            tasks.push(task);
            save_tasks(&tasks, file)?;
            success(&format!("Added task: {input}"));
            Ok(())
        }
        "do" | "edit" | "delete" | "pri" | "depri" => {
            let (id, display_id) = task_id(args);
            let priority = if command == "pri" {
                let value = args.get_one::<String>("priority").unwrap().to_uppercase();
                if value.len() != 1 || !value.as_bytes()[0].is_ascii_uppercase() {
                    return Err(error("Priority must be a single uppercase letter (A-Z)"));
                }
                Some(value)
            } else { None };
            let mut tasks = load_tasks(file).map_err(|e| error(&format!("Error: {e}")))?;
            let index = tasks.iter().position(|t| Some(t.id) == id)
                .ok_or_else(|| error(&format!("Task {display_id} not found")))?;
            let task = &mut tasks[index];
            let message = match command {
                "do" => {
                    if task.completed { notice(&format!("Task {display_id} is already completed")); return Ok(()); }
                    task.completed = true;
                    task.completion_date = Some(Utc::now().format("%Y-%m-%d").to_string());
                    format!("Completed task {display_id}: {}", task.text)
                }
                "edit" => {
                    extract_text(task, &text_arg(args));
                    format!("Updated task {display_id}: {}", task.text)
                }
                "delete" => format!("Deleted task {display_id}: {}", task.text),
                "pri" => {
                    let p = priority.unwrap();
                    task.priority = Some(p.clone());
                    format!("Set priority ({p}) for task {display_id}: {}", task.text)
                }
                "depri" => {
                    if task.priority.as_deref().is_none_or(str::is_empty) {
                        notice(&format!("Task {display_id} has no priority")); return Ok(());
                    }
                    task.priority = None;
                    format!("Removed priority from task {display_id}: {}", task.text)
                }
                _ => unreachable!(),
            };
            if command == "delete" { tasks.remove(index); }
            save_tasks(&tasks, file).map_err(|e| error(&format!("Error: {e}")))?;
            success(&message);
            Ok(())
        }
        _ => unreachable!(),
    }
}
