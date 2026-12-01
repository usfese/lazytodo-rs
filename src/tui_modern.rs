use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::Utc;
use ratatui::{
    crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, Padding, Paragraph, Wrap},
    Frame,
};

use crate::model::{letter_to_number, load_config, load_tasks, normalize_priority, number_to_letter, parse_line, save_config, save_tasks, Config, Task};

const THEMES: [&str; 8] = ["catppuccin", "dracula", "nord", "gruvbox", "tokyoNight", "solarized", "oneDark", "monokai"];
const THEME_NAMES: [&str; 8] = ["Catppuccin", "Dracula", "Nord", "Gruvbox", "Tokyo Night", "Solarized", "One Dark", "Monokai"];

#[derive(Clone, Copy)]
struct Palette { high: Color, medium: Color, low: Color, success: Color, muted: Color, border: Color, highlight: Color, overdue: Color, project: Color, context: Color, date: Color, text: Color, dim: Color, background: Color, selection: Color }
fn palette(name: &str) -> Palette {
    let values: [u32; 15] = match name {
        "dracula" => [0xff5555,0xffb86c,0x8be9fd,0x50fa7b,0x6272a4,0x44475a,0xf1fa8c,0xff79c6,0xbd93f9,0x8be9fd,0xff79c6,0xf8f8f2,0x6272a4,0x282a36,0x44475a],
        "nord" => [0xbf616a,0xd08770,0x81a1c1,0xa3be8c,0x4c566a,0x3b4252,0xebcb8b,0xbf616a,0xb48ead,0x88c0d0,0xd08770,0xeceff4,0xd8dee9,0x2e3440,0x434c5e],
        "gruvbox" => [0xfb4934,0xfe8019,0x83a598,0xb8bb26,0x665c54,0x504945,0xfabd2f,0xcc241d,0xd3869b,0x8ec07c,0xd79921,0xebdbb2,0xa89984,0x282828,0x3c3836],
        "tokyoNight" => [0xf7768e,0xff9e64,0x7aa2f7,0x9ece6a,0x565f89,0x3b4261,0xe0af68,0xdb4b4b,0xbb9af7,0x73daca,0xff9e64,0xc0caf5,0x9aa5ce,0x1a1b26,0x33467c],
        "solarized" => [0xdc322f,0xcb4b16,0x268bd2,0x859900,0x586e75,0x073642,0xb58900,0xdc322f,0x6c71c4,0x2aa198,0xd33682,0x839496,0x657b83,0x002b36,0x073642],
        "oneDark" => [0xe06c75,0xd19a66,0x61afef,0x98c379,0x5c6370,0x3e4451,0xe5c07b,0xbe5046,0xc678dd,0x56b6c2,0xd19a66,0xabb2bf,0x828997,0x282c34,0x3e4451],
        "monokai" => [0xff6188,0xfc9867,0x78dce8,0xa9dc76,0x727072,0x49483e,0xffd866,0xff6188,0xab9df2,0x78dce8,0xfc9867,0xfcfcfa,0x939293,0x2d2a2e,0x49483e],
        _ => [0xf38ba8,0xfab387,0x89b4fa,0xa6e3a1,0x6c7086,0x585b70,0xf9e2af,0xeba0ac,0xcba6f7,0x94e2d5,0xf5c2e7,0xcdd6f4,0xa6adc8,0x1e1e2e,0x45475a],
    };
    let c = values.map(|v| Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8));
    Palette { high:c[0], medium:c[1], low:c[2], success:c[3], muted:c[4], border:c[5], highlight:c[6], overdue:c[7], project:c[8], context:c[9], date:c[10], text:c[11], dim:c[12], background:c[13], selection:c[14] }
}
fn today() -> String { Utc::now().format("%Y-%m-%d").to_string() }
fn priority_color(p: Option<&str>, c: Palette) -> Color {
    match p.and_then(|p| p.chars().next()) { Some('0'..='2' | 'A'..='C') => c.high, Some('3'..='5' | 'D'..='F') => c.medium, Some(_) => c.low, None => c.muted }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel { Tasks, Priorities, Projects, Contexts }
impl Panel { fn name(self) -> &'static str { match self { Self::Tasks=>"Tasks", Self::Priorities=>"Priorities", Self::Projects=>"Projects", Self::Contexts=>"Contexts" } } }
#[derive(Clone, Copy)]
enum Sort { Priority, Date, Project, Context }
impl Sort { fn name(self)-> &'static str { match self { Self::Priority=>"priority",Self::Date=>"date",Self::Project=>"project",Self::Context=>"context" } } }
#[derive(Clone)]
enum Filter { Priority(String), Project(String), Context(String) }
#[derive(Clone, Copy, PartialEq, Eq)]
enum InputMode { New, Edit, Search, Due, Command }
struct Input { mode: InputMode, value: String, cursor: usize }
#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen { Main, Help, Settings, Themes, Confirm, Mismatch }
struct App<'a> {
    file: Option<&'a str>, tasks: Vec<Task>, config: Config, selected: usize, panel: Panel, cursors: [usize;3],
    show_completed: bool, highlight_overdue: bool, sort: Sort, search: String, filter: Option<Filter>,
    pending_search: Option<(Instant, String)>, logo_started: Option<Instant>,
    input: Option<Input>, screen: Screen, menu: usize, theme_index: usize, pending_mode: String,
    mismatch: String, mismatch_index: usize, history: Vec<Vec<Task>>, yanked: Option<Task>, log: Vec<String>, quit: bool,
}
impl<'a> App<'a> {
    fn new(file: Option<&'a str>) -> Result<Self> {
        let config = load_config(); let tasks = load_tasks(file)?;
        let has_letter = tasks.iter().any(|t| t.priority.as_deref().is_some_and(|p| p.len()==1 && p.as_bytes()[0].is_ascii_uppercase()));
        let has_number = tasks.iter().any(|t| t.priority.as_deref().is_some_and(|p| p.len()==1 && p.as_bytes()[0].is_ascii_digit()));
        let mismatch = match (has_letter, has_number) { (true,true)=>"mixed",(true,false) if config.priority_mode != "letter"=>"letter",(false,true) if config.priority_mode != "number"=>"number",_=>"" }.to_string();
        let theme_index = THEMES.iter().position(|t| *t == config.theme).unwrap_or(0);
        let screen = if mismatch.is_empty() { Screen::Main } else { Screen::Mismatch };
        Ok(Self { file, tasks, config, selected:0, panel:Panel::Tasks, cursors:[0;3], show_completed:false, highlight_overdue:false, sort:Sort::Priority, search:String::new(), filter:None, input:None, pending_search:None, logo_started:(screen==Screen::Main).then(Instant::now), screen, menu:0, theme_index, pending_mode:String::new(), mismatch, mismatch_index:0, history:Vec::new(), yanked:None, log:Vec::new(), quit:false })
    }
    fn priorities(&self) -> Vec<String> { let range = if self.config.priority_mode == "number" { b'0'..=b'9' } else { b'A'..=b'Z' }; range.map(|b| (b as char).to_string()).collect() }
    fn tags(&self, panel: Panel) -> Vec<String> { self.tasks.iter().flat_map(|t| if panel == Panel::Projects { &t.projects } else { &t.contexts }).cloned().collect::<BTreeSet<_>>().into_iter().collect() }
    fn indices(&self) -> Vec<usize> {
        let search = self.search.to_lowercase();
        let mut indices: Vec<_> = self.tasks.iter().enumerate().filter(|(_,t)| {
            let matches_filter = match &self.filter { Some(Filter::Priority(p)) => t.priority.as_ref()==Some(p), Some(Filter::Project(p))=>t.projects.contains(p), Some(Filter::Context(p))=>t.contexts.contains(p), None=>self.show_completed || !t.completed };
            matches_filter && (search.is_empty() || t.text.to_lowercase().contains(&search) || t.projects.iter().chain(&t.contexts).any(|x| x.to_lowercase().contains(&search)))
        }).map(|(i,_)|i).collect();
        indices.sort_by(|&a,&b| { let a=&self.tasks[a]; let b=&self.tasks[b]; a.completed.cmp(&b.completed).then_with(|| match self.sort {
            Sort::Priority=>a.priority.is_none().cmp(&b.priority.is_none()).then_with(|| a.priority.cmp(&b.priority)),
            Sort::Date=>a.creation_date.is_none().cmp(&b.creation_date.is_none()).then_with(|| a.creation_date.cmp(&b.creation_date)),
            Sort::Project=>a.projects.first().map_or("",String::as_str).cmp(b.projects.first().map_or("",String::as_str)),
            Sort::Context=>a.contexts.first().map_or("",String::as_str).cmp(b.contexts.first().map_or("",String::as_str)),
        }).then(a.id.cmp(&b.id)) }); indices
    }
    fn current(&self) -> Option<usize> { self.indices().get(self.selected).copied() }
    fn clamp(&mut self) { self.selected = self.selected.min(self.indices().len().saturating_sub(1)); }
    fn snapshot(&mut self) { if self.history.len() == 50 { self.history.remove(0); } self.history.push(self.tasks.clone()); }
    fn save(&self) -> Result<()> { if self.file.is_some_and(|p| !p.is_empty()) { save_tasks(&self.tasks, self.file)?; } Ok(()) }
    fn log(&mut self, msg: &str) { self.log.push(format!("{} {}", chrono::Local::now().format("%H:%M:%S"), msg)); if self.log.len()>100 { self.log.remove(0); } }
    fn open(&mut self, mode: InputMode, value: String) { let cursor=value.len(); self.input=Some(Input {mode,value,cursor}); }
    fn cursor_index(&self) -> usize { match self.panel { Panel::Tasks=>self.selected,Panel::Priorities=>self.cursors[0],Panel::Projects=>self.cursors[1],Panel::Contexts=>self.cursors[2] } }
    fn set_cursor(&mut self, index: usize) { match self.panel { Panel::Tasks=>self.selected=index,Panel::Priorities=>self.cursors[0]=index,Panel::Projects=>self.cursors[1]=index,Panel::Contexts=>self.cursors[2]=index } }
    fn panel_len(&self) -> usize { match self.panel { Panel::Tasks=>self.indices().len(),Panel::Priorities=>self.priorities().len(),p=>self.tags(p).len() } }
    fn convert(&mut self, target: &str) -> Result<()> { self.snapshot(); for t in &mut self.tasks { t.priority=normalize_priority(t.priority.as_deref(),target); } self.save() }
    fn save_setting(&self, priority: bool) -> Result<()> {
        let mut persisted=load_config();
        if priority { persisted.priority_mode=self.config.priority_mode.clone(); } else { persisted.theme=self.config.theme.clone(); }
        save_config(&persisted)
    }
    fn apply_mismatch(&mut self, index: usize) -> Result<()> {
        if self.mismatch=="mixed" { if index<2 { self.convert(if index==0 {"letter"} else {"number"})?; } }
        else if index==0 { let mode=self.config.priority_mode.clone(); self.convert(&mode)?; }
        else if index==1 { self.config.priority_mode=self.mismatch.clone(); }
        self.screen=Screen::Main; Ok(())
    }
    fn handle_screen(&mut self, key: KeyCode) -> Result<()> {
        match self.screen {
            Screen::Help => self.screen=Screen::Main,
            Screen::Mismatch => match key { KeyCode::Up|KeyCode::Char('k')=>self.mismatch_index=self.mismatch_index.saturating_sub(1), KeyCode::Down|KeyCode::Char('j')=>self.mismatch_index=(self.mismatch_index+1).min(2), KeyCode::Enter=>self.apply_mismatch(self.mismatch_index)?, KeyCode::Char(c @ '1'..='3')=>self.apply_mismatch(c as usize-'1' as usize)?, KeyCode::Esc|KeyCode::Char('q')=>self.screen=Screen::Main,_=>{} },
            Screen::Settings => match key { KeyCode::Esc|KeyCode::Char('q'|',')=>self.screen=Screen::Main, KeyCode::Up|KeyCode::Char('k')=>self.menu=0, KeyCode::Down|KeyCode::Char('j')=>self.menu=1, KeyCode::Enter if self.menu==1=>self.screen=Screen::Themes, KeyCode::Enter=>{ self.pending_mode=if self.config.priority_mode=="letter" {"number"} else {"letter"}.into(); if self.tasks.iter().any(|t|t.priority.as_ref().is_some_and(|p|!p.is_empty())) {self.screen=Screen::Confirm;} else {self.config.priority_mode=self.pending_mode.clone(); self.save_setting(true)?;} },_=>{} },
            Screen::Themes => match key { KeyCode::Esc=>self.screen=Screen::Settings,KeyCode::Up|KeyCode::Char('k')=>self.theme_index=self.theme_index.saturating_sub(1),KeyCode::Down|KeyCode::Char('j')=>self.theme_index=(self.theme_index+1).min(THEMES.len()-1),KeyCode::Enter=>{self.config.theme=THEMES[self.theme_index].into();self.save_setting(false)?;self.screen=Screen::Settings;},_=>{} },
            Screen::Confirm => match key { KeyCode::Char('y'|'Y')=>{let target=self.pending_mode.clone(); self.snapshot(); for task in &mut self.tasks { if let Some(p)=&mut task.priority { if !p.is_empty() { *p=if target=="number" {letter_to_number(p)} else {number_to_letter(p)}; } } } save_tasks(&self.tasks,self.file)?; self.config.priority_mode=target;self.save_setting(true)?;self.screen=Screen::Settings;},KeyCode::Char('n'|'N')=>{self.config.priority_mode=self.pending_mode.clone();self.save_setting(true)?;self.screen=Screen::Settings;},KeyCode::Esc=>self.screen=Screen::Settings,_=>{} },
            Screen::Main=>{}
        } Ok(())
    }
    fn submit(&mut self, input: Input) -> Result<()> {
        let value=input.value;
        match input.mode {
            InputMode::New if !value.trim().is_empty()=>{
                self.snapshot(); let id=self.tasks.iter().map(|t|t.id).max().unwrap_or(0)+1;
                let (priority,text)=if value.len()>4 && value.as_bytes()[0]==b'(' && value.as_bytes()[1].is_ascii_uppercase() && value.as_bytes()[2]==b')' && value.as_bytes()[3].is_ascii_whitespace() && !value[4..].trim().is_empty() {(Some((value.as_bytes()[1] as char).to_string()),value[4..].trim_start())} else {(None,value.as_str())};
                let mut task=parse_line(&format!("2000-01-01 {text}"),id).expect("nonempty task"); task.text=text.to_owned(); task.priority=priority; task.completed=false; task.completion_date=None; task.creation_date=Some(today());
                self.tasks.push(task); self.save()?; if let Some(index)=self.indices().iter().position(|&i| self.tasks[i].id==id) {self.selected=index;}
            },
            InputMode::Edit if !value.trim().is_empty()=>if let Some(i)=self.current() { if self.tasks[i].text!=value {self.snapshot(); let parsed=parse_line(&format!("2000-01-01 {value}"),self.tasks[i].id).expect("task text"); self.tasks[i].text=value; self.tasks[i].projects=parsed.projects; self.tasks[i].contexts=parsed.contexts; self.tasks[i].metadata=parsed.metadata; self.save()?;} },
            InputMode::Search=>{self.search=value;self.selected=0;},
            InputMode::Due=>{if value.len()==10 && value.bytes().enumerate().all(|(i,b)| if i==4 || i==7 {b==b'-'} else {b.is_ascii_digit()}) {if let Some(i)=self.current() { self.snapshot(); let task=&mut self.tasks[i]; if let Some(old)=task.metadata.insert("due".into(),value.clone()) {task.text=task.text.replacen(&format!("due:{old}"),&format!("due:{value}"),1);} else {task.text.push_str(&format!(" due:{value}"));} self.save()?;}}},
            InputMode::Command=>{let cmd=value.trim().to_lowercase();match cmd.as_str() {
                "q"|"quit"|"q!"|"quit!"=>self.quit=true,
                "w"|"write"=>{if self.file.is_some_and(|p|!p.is_empty()) {self.save()?;self.log("wrote file");}},
                "wq"|"wq!"|"x"=>{self.save()?;self.quit=true;},
                "h"|"help"=>self.screen=Screen::Help,"set"|"settings"=>{self.menu=0;self.theme_index=THEMES.iter().position(|n|*n==self.config.theme).unwrap_or(0);self.screen=Screen::Settings;},
                "e"|"edit"|"e!"|"reload"=>self.log("reload file"),
                "sort priority"|"sort p"=>{self.sort=Sort::Priority;self.log("sort: priority");},"sort date"|"sort d"=>{self.sort=Sort::Date;self.log("sort: date");},"sort project"=>{self.sort=Sort::Project;self.log("sort: project");},"sort context"=>{self.sort=Sort::Context;self.log("sort: context");},
                "u"|"undo"=>self.undo()?,_ if cmd.starts_with("theme ")=>{ self.config.theme=value.trim()[6..].to_string();self.log(&format!("theme: {}",self.config.theme)); },_ if !cmd.is_empty()=>self.log(&format!("unknown: {cmd}")),_=>{} }
            },_=>{}
        } Ok(())
    }
    fn undo(&mut self) -> Result<()> { if let Some(previous)=self.history.pop() {self.tasks=previous; self.save()?;} Ok(()) }
    fn handle_input(&mut self, key: KeyEvent) -> Result<()> {
        let mut input=self.input.take().unwrap();
        let old_value = if input.mode==InputMode::Search {Some(input.value.clone())} else {None};
        match key.code {
            KeyCode::Enter=>return self.submit(input), KeyCode::Esc=>return Ok(()),
            KeyCode::Left=>{input.cursor=input.value[..input.cursor].char_indices().last().map_or(0,|(i,_)|i);},
            KeyCode::Right=>{if let Some(ch)=input.value[input.cursor..].chars().next(){input.cursor+=ch.len_utf8();}},
            KeyCode::Home=>input.cursor=0,KeyCode::End=>input.cursor=input.value.len(),
            KeyCode::Backspace=>{if let Some((i,_))=input.value[..input.cursor].char_indices().last(){input.value.drain(i..input.cursor);input.cursor=i;}},
            KeyCode::Delete=>{if let Some(ch)=input.value[input.cursor..].chars().next(){input.value.drain(input.cursor..input.cursor+ch.len_utf8());}},
            KeyCode::Char(c) if !key.modifiers.intersects(KeyModifiers::CONTROL|KeyModifiers::ALT)=>{input.value.insert(input.cursor,c);input.cursor+=c.len_utf8();},_=>{}
        }
        if old_value.as_ref().is_some_and(|old| old!=&input.value) {self.pending_search=Some((Instant::now()+Duration::from_millis(150),input.value.clone()));}
        self.input=Some(input); Ok(())
    }
    fn key(&mut self, key: KeyEvent) -> Result<()> {
        if key.kind != KeyEventKind::Press && key.kind != KeyEventKind::Repeat {return Ok(());}
        if key.code==KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {self.quit=true;return Ok(());}
        if self.input.is_some() {return self.handle_input(key);}
        if self.screen!=Screen::Main {return self.handle_screen(key.code);}
        match key.code {
            KeyCode::Char(':')=>self.open(InputMode::Command,String::new()),
            KeyCode::Esc=>{if self.panel!=Panel::Tasks {self.panel=Panel::Tasks;self.cursors[0]=0;} else if self.filter.is_some() {self.filter=None;self.selected=0;}},
            KeyCode::Tab=>{self.panel=match self.panel {Panel::Tasks=>Panel::Priorities,Panel::Priorities=>Panel::Projects,Panel::Projects=>Panel::Contexts,Panel::Contexts=>Panel::Tasks};self.cursors[0]=0;},
            KeyCode::Up|KeyCode::Char('k')=>self.set_cursor(self.cursor_index().saturating_sub(1)),
            KeyCode::Down|KeyCode::Char('j')=>self.set_cursor((self.cursor_index()+1).min(self.panel_len().saturating_sub(1))),
            KeyCode::Char('g')=>self.set_cursor(0),KeyCode::Char('G')=>self.set_cursor(self.panel_len().saturating_sub(1)),
            KeyCode::Enter=>{if self.panel==Panel::Tasks {if let Some(i)=self.current(){self.open(InputMode::Edit,self.tasks[i].text.clone());}} else {self.filter=match self.panel {Panel::Priorities=>self.priorities().get(self.cursors[0]).cloned().map(Filter::Priority),Panel::Projects=>self.tags(Panel::Projects).get(self.cursors[1]).cloned().map(Filter::Project),Panel::Contexts=>self.tags(Panel::Contexts).get(self.cursors[2]).cloned().map(Filter::Context),_=>None};self.panel=Panel::Tasks;self.selected=0;}},
            KeyCode::Char(' ') if self.panel==Panel::Tasks=>{let label=self.current().map(|i|self.tasks[i].text.chars().take(30).collect::<String>()).unwrap_or_else(||"task".into());self.log(&format!("toggle: {label}..."));if let Some(i)=self.current(){self.snapshot();let t=&mut self.tasks[i];t.completed=!t.completed;t.completion_date=if t.completed {Some(today())} else {None};self.save()?;}},
            KeyCode::Char('v')=>{self.show_completed=!self.show_completed;self.clamp();self.log("toggle show completed");},
            KeyCode::Char('s')=>{self.sort=match self.sort {Sort::Priority=>Sort::Date,Sort::Date=>Sort::Project,Sort::Project=>Sort::Context,Sort::Context=>Sort::Priority};self.log("cycle sort mode");},
            KeyCode::Char('u')=>{self.undo()?;self.log("undo");},
            KeyCode::Char(c) if self.panel==Panel::Tasks && ((self.config.priority_mode=="letter" && c.is_ascii_uppercase()) || (self.config.priority_mode=="number" && (c.is_ascii_digit() || "!@#$%^&*()".contains(c))))=>{if let Some(i)=self.current(){let c=match c {'!'=>'1','@'=>'2','#'=>'3','$'=>'4','%'=>'5','^'=>'6','&'=>'7','*'=>'8','('=>'9',')'=>'0',c=>c};self.snapshot();self.tasks[i].priority=Some(c.to_string());save_tasks(&self.tasks,self.file)?;self.log(&format!("set priority ({c})"));}},
            KeyCode::Char('n'|'a')=>{self.open(InputMode::New,String::new());self.log("new task");},
            KeyCode::Char('e'|'i') if self.panel==Panel::Tasks=>if let Some(i)=self.current(){self.open(InputMode::Edit,self.tasks[i].text.clone());self.log("edit task");},
            KeyCode::Char('/')=>{self.open(InputMode::Search,String::new());self.log("search");},
            KeyCode::Char('d') if self.panel==Panel::Tasks=>{self.open(InputMode::Due,String::new());self.log("add due date");},
            KeyCode::Char('?')=>self.screen=Screen::Help,KeyCode::Char('o')=>self.highlight_overdue=!self.highlight_overdue,
            KeyCode::Char('y') if self.panel==Panel::Tasks=>{if let Some(i)=self.current(){self.yanked=Some(self.tasks[i].clone());}self.log("yank task");},
            KeyCode::Char('p') if self.panel==Panel::Tasks=>{self.log("paste task");if let Some(mut task)=self.yanked.clone(){self.snapshot();task.id=self.tasks.iter().map(|t|t.id).max().unwrap_or(0)+1;task.completed=false;task.completion_date=None;task.creation_date=Some(today());let id=task.id;self.tasks.push(task);self.save()?;if let Some(i)=self.indices().iter().position(|&i|self.tasks[i].id==id){self.selected=i;}}},
            KeyCode::Char(',')=>{self.menu=0;self.theme_index=THEMES.iter().position(|n|*n==self.config.theme).unwrap_or(0);self.screen=Screen::Settings;},_=>{}
        } Ok(())
    }
}

fn block<'a>(title: &'a str, focused: bool, c: Palette) -> Block<'a> {
    Block::default().borders(Borders::ALL).title(title).border_style(Style::default().fg(if focused { c.highlight } else { c.border }))
}
fn task_lines(task: &Task, width: u16, c: Palette, selected: bool, highlight_overdue: bool) -> Vec<Line<'static>> {
    let today = today();
    let due = task.metadata.get("due");
    let overdue = !task.completed && due.is_some_and(|d| d.as_str() < today.as_str());
    let due_today = !task.completed && due.is_some_and(|d| d == &today);
    let bg = if selected { c.selection } else if highlight_overdue && (overdue || due_today) { c.overdue } else { c.background };
    let style = Style::default().bg(bg);
    let mut description = task.text.clone();
    for project in &task.projects {
        if let Ok(re)=regex::Regex::new(&format!(r"\+{project}(?-u:\b)")) { description=re.replace_all(&description, "").into_owned(); }
    }
    for context in &task.contexts {
        if let Ok(re)=regex::Regex::new(&format!(r"@{context}(?-u:\b)")) { description=re.replace_all(&description, "").into_owned(); }
    }
    for key in task.metadata.keys() {
        if let Ok(re)=regex::Regex::new(&format!(r"{key}:\S+")) { description=re.replace_all(&description, "").into_owned(); }
    }
    let description=description.split_whitespace().collect::<Vec<_>>().join(" ");
    let projects = task.projects.iter().map(|p|format!("+{p}")).collect::<Vec<_>>().join(" ");
    let contexts = task.contexts.iter().map(|p|format!("@{p}")).collect::<Vec<_>>().join(" ");
    let mut metadata: Vec<_> = task.metadata.iter().filter(|(k,_)| *k != "due").map(|(k,v)| format!("{k}:{v}")).collect();
    metadata.sort();
    let other = metadata.join(" ");
    let text_width = (width as usize).saturating_sub(85).max(10);
    fn wrap(text: &str, width: usize) -> Vec<String> {
        let mut result=Vec::new(); let mut line=String::new();
        for word in text.split_whitespace() {
            if !line.is_empty() && line.chars().count()+1+word.chars().count()>width {result.push(std::mem::take(&mut line));}
            if !line.is_empty() {line.push(' ');} line.push_str(word);
        }
        if !line.is_empty() {result.push(line);} if result.is_empty() {result.push(String::new());} result
    }
    let descriptions=wrap(&description,text_width); let projects=wrap(&projects,15); let contexts=wrap(&contexts,12); let metadata=wrap(&other,19);
    let count=descriptions.len().max(projects.len()).max(contexts.len()).max(metadata.len());
    (0..count).map(|i| {
        let mut spans=Vec::new();
        if i==0 {
            spans.push(Span::styled(if task.completed {"✓ "} else {"○ "},style.fg(if task.completed {c.success} else {c.text})));
            spans.push(Span::styled(format!("{:<4}",task.priority.as_ref().map_or(String::new(),|p|format!("({p})"))),style.fg(priority_color(task.priority.as_deref(),c))));
            spans.push(Span::styled(format!("{:<11}",task.creation_date.as_deref().unwrap_or("")),style.fg(c.date)));
        } else {spans.push(Span::styled(" ".repeat(17),style));}
        let column = |v: &Vec<String>, n: usize| { let s=v.get(i).map_or("",String::as_str); let clipped:String=s.chars().take(n).collect(); format!("{clipped:<n$}") };
        spans.push(Span::styled(column(&descriptions,text_width),style.fg(if task.completed {c.muted} else {c.text})));
        spans.push(Span::styled(column(&projects,16),style.fg(c.project)));
        spans.push(Span::styled(column(&contexts,13),style.fg(c.context)));
        spans.push(Span::styled(format!("{:<15}",if i==0 {due.map_or(String::new(),|d|format!("due:{d}"))} else {String::new()}),style.fg(if overdue {c.overdue} else if due_today {c.highlight} else {c.date})));
        spans.push(Span::styled(column(&metadata,20),style.fg(c.muted)));
        Line::from(spans).style(style)
    }).collect()
}
fn draw_tags(frame: &mut Frame, area: Rect, app: &App<'_>, panel: Panel, c: Palette) {
    let focused=app.panel==panel;
    let cursor=if panel==Panel::Projects {app.cursors[1]} else {app.cursors[2]};
    let tags=app.tags(panel); let visible: usize=5;
    let offset=cursor.saturating_sub(visible.saturating_sub(1));
    let color=if panel==Panel::Projects {c.project} else {c.context};
    let prefix=if panel==Panel::Projects {'+'} else {'@'};
    let mut lines=vec![Line::styled(panel.name(),Style::default().fg(c.context))];
    if tags.is_empty() {lines.push(Line::styled(format!("No {}",panel.name().to_lowercase()),Style::default().fg(c.muted)));}
    for (i,tag) in tags.iter().enumerate().skip(offset).take(visible) {
        let selected=focused && i==cursor;
        let text: String=format!("{}{prefix}{tag}",if selected {"> "} else {"  "}).chars().take(18).collect();
        lines.push(Line::styled(format!("{text:<18}"),Style::default().fg(if selected {c.highlight} else {color}).bg(if selected {c.selection} else {c.background})));
    }
    frame.render_widget(Paragraph::new(lines).block(block("",focused,c).padding(Padding::horizontal(1))),area);
}
fn draw_chart(frame: &mut Frame, area: Rect, app: &App<'_>, c: Palette) {
    let priorities=app.priorities();
    let counts:Vec<usize>=priorities.iter().map(|p|app.tasks.iter().filter(|t|!t.completed && t.priority.as_ref()==Some(p)).count()).collect();
    let max=*counts.iter().max().unwrap_or(&1); let max=max.max(1);
    let mut lines=vec![Line::styled("Priority",Style::default().fg(c.context))];
    let bars=[' ','⣀','⣤','⣶','⣿'];
    for row in (0..5).rev() {
        let mut spans=Vec::new();
        for (i,p) in priorities.iter().enumerate() {
            let dots=(counts[i]*20+max/2)/max;
            let height=dots.saturating_sub(row*4).min(4);
            let color=if app.panel==Panel::Priorities && i==app.cursors[0] {c.highlight} else {priority_color(Some(p),c)};
            spans.push(Span::styled(format!("{} ",bars[height]),Style::default().fg(color)));
        }
        lines.push(Line::from(spans));
    }
    lines.push(Line::from(priorities.iter().enumerate().map(|(i,p)| Span::styled(format!("{p} "),Style::default().fg(if app.panel==Panel::Priorities && i==app.cursors[0] {c.highlight} else {priority_color(Some(p),c)}))).collect::<Vec<_>>()));
    if app.panel==Panel::Priorities {lines.push(Line::styled(format!("{}▲","  ".repeat(app.cursors[0])),Style::default().fg(c.highlight)));}
    frame.render_widget(Paragraph::new(lines).block(block("",app.panel==Panel::Priorities,c).padding(Padding::horizontal(1))),area);
}
fn draw_main(frame: &mut Frame, app: &App<'_>, c: Palette) {
    let area=frame.area();
    frame.render_widget(Block::default().style(Style::default().fg(c.text).bg(c.background)),area);
    let bottom=if app.input.is_some() {6} else {3};
    let [header,panels,tasks,footer]=Layout::vertical([Constraint::Length(5),Constraint::Length(10),Constraint::Min(0),Constraint::Length(bottom)]).areas(area);
    let now=today(); let active=app.tasks.iter().filter(|t|!t.completed).count();
    let due=app.tasks.iter().filter(|t|!t.completed && t.metadata.get("due").is_some_and(|d|d<=&now)).count();
    let done=app.tasks.iter().filter(|t|t.completed && t.completion_date.as_deref()==Some(now.as_str())).count();
    let stats_width=[format!("> DUE/OVERDUE: {due}").len(),format!("> DONE TODAY: {done}").len(),format!("> ACTIVE: {active}/{}",app.tasks.len()).len()].into_iter().max().unwrap_or(0)+5;
    let logo_width=30.min(area.width);
    let title_width=area.width.saturating_sub(30).saturating_sub(stats_width as u16);
    let stats_x=area.x.saturating_add(logo_width).saturating_add(title_width);
    let logo=Rect::new(area.x,header.y,logo_width,header.height);
    let title=Rect::new(area.x.saturating_add(logo_width),header.y,title_width,header.height);
    let stats=Rect::new(stats_x,header.y,(stats_width as u16).min(area.right().saturating_sub(stats_x)),header.height);
    let logo_lines=["┬  ┌─┐┌─┐┬ ┬┌┬┐┌─┐┌┬┐┌─┐","│  ├─┤┌─┘└┬┘ │ │ │ │││ │","┴─┘┴ ┴└─┘ ┴  ┴ └─┘─┴┘└─┘"];
    let step=app.logo_started.map_or(0,|t| (t.elapsed().as_millis().min(1999)/150) as usize);
    let colors=[c.highlight,c.project,c.context,c.success,c.overdue];
    let logo_width=logo_lines[0].chars().count();
    let logo_text:Vec<Line<'static>>=logo_lines.iter().map(|line| Line::from(line.chars().enumerate().map(|(i,ch)| {
        let offset=(i+step)%logo_width;
        Span::styled(ch.to_string(),Style::default().fg(colors[((offset*colors.len()/logo_width)+step)%colors.len()]))
    }).collect::<Vec<_>>())).collect();
    frame.render_widget(Paragraph::new(logo_text).block(block("",false,c).padding(Padding::horizontal(1))),logo);
    let indices=app.indices();
    let mut title_text=format!(" Todo.txt ({} tasks) ",indices.len());
    if !app.search.is_empty() {title_text.push_str(&format!("[Search: \"{}\"]",app.search));}
    else if let Some(filter)=&app.filter {let label=match filter {Filter::Priority(v)=>v.clone(),Filter::Project(v)=>format!("+{v}"),Filter::Context(v)=>format!("@{v}")}; title_text.push_str(&format!("[Filter: {label}]"));}
    frame.render_widget(Paragraph::new(title_text).style(Style::default().fg(c.highlight)).block(block("",false,c).padding(Padding::horizontal(1))),title);
    let lines=vec![Line::styled(format!("  DUE/OVERDUE: {due}"),Style::default().fg(c.overdue)),Line::styled(format!("  DONE TODAY: {done}"),Style::default().fg(c.success)),Line::styled(format!("  ACTIVE: {active}/{}",app.tasks.len()),Style::default().fg(c.dim))];
    frame.render_widget(Paragraph::new(lines).block(block("",false,c).padding(Padding::horizontal(1))),stats);
    let chart_width=if app.config.priority_mode=="number" {24} else {56};
    let spare=panels.width.saturating_sub(chart_width+39);
    let project_width=spare.div_ceil(2);
    let context_width=spare-project_width;
    let region=|offset:u16,width:u16| {let x=panels.x.saturating_add(offset).min(panels.right()); Rect::new(x,panels.y,width.min(panels.right().saturating_sub(x)),panels.height)};
    let chart=region(0,chart_width);
    let projects=region(chart_width,project_width);
    let contexts=region(chart_width.saturating_add(project_width),context_width);
    let history=region(chart_width.saturating_add(project_width).saturating_add(context_width),39);
    draw_chart(frame,chart,app,c);draw_tags(frame,projects,app,Panel::Projects,c);draw_tags(frame,contexts,app,Panel::Contexts,c);
    let mut history_lines=vec![Line::styled("History",Style::default().fg(c.context))];
    if app.log.is_empty() {history_lines.push(Line::styled("No commands yet",Style::default().fg(c.muted)));} else {history_lines.extend(app.log.iter().rev().take(6).map(|s|Line::styled(s.clone(),Style::default().fg(c.muted))));}
    frame.render_widget(Paragraph::new(history_lines).block(block("",false,c).padding(Padding::horizontal(1))),history);
    let tasks=tasks.inner(ratatui::layout::Margin {horizontal:2,vertical:2});
    if indices.is_empty() {frame.render_widget(Paragraph::new("No tasks found. Press 'n' to add a task.").style(Style::default().fg(c.muted)),tasks.inner(ratatui::layout::Margin {horizontal:1,vertical:1}));}
    else {
        let items: Vec<_>=indices.iter().enumerate().map(|(n,&i)|ListItem::new(task_lines(&app.tasks[i],area.width,c,app.panel==Panel::Tasks && n==app.selected,app.highlight_overdue))).collect();
        frame.render_widget(List::new(items),tasks);
    }
    if let Some(input)=&app.input {
        let prompt=match input.mode {InputMode::New=>"New task:",InputMode::Edit=>"Edit task:",InputMode::Search=>"Search:",InputMode::Due=>"Due date (YYYY-MM-DD):",InputMode::Command=>":"};
        let lines=vec![Line::from(vec![Span::styled(format!("{prompt} "),Style::default().fg(c.highlight)),Span::styled(input.value[..input.cursor].to_string(),Style::default().fg(c.text)),Span::styled("█",Style::default().fg(c.highlight)),Span::styled(input.value[input.cursor..].to_string(),Style::default().fg(c.text))]),Line::styled("Enter to save, ESC to cancel",Style::default().fg(c.muted))];
        frame.render_widget(Paragraph::new(lines).block(block("",true,c).padding(Padding::uniform(1))),footer);
    } else {
        let priority=if app.config.priority_mode=="letter" {"Shift+A-Z"} else {"0-9"};
        let footer_text=format!("Panel: {} | Sort: {} | ? Help | TAB Panels | {priority} Pri | n New | :w Save | :q Quit",app.panel.name(),app.sort.name());
        frame.render_widget(Paragraph::new(footer_text).style(Style::default().fg(c.dim)).block(block("",false,c).padding(Padding::horizontal(1))),footer);
    }
}
fn draw_screen(frame: &mut Frame, app: &App<'_>, c: Palette) {
    let area=frame.area(); frame.render_widget(Clear,area);
    frame.render_widget(Block::default().style(Style::default().fg(c.text).bg(c.background)),area);
    let mut lines:Vec<Line<'static>>=Vec::new();
    let heading=|s: String| Line::styled(s,Style::default().fg(c.highlight).add_modifier(Modifier::BOLD));
    match app.screen {
        Screen::Help=>{
            for s in ["Keyboard Shortcuts","","Navigation:","  j/k, Up/Down    Move up/down in list","  TAB             Cycle through panels","  g, G            Go to top/bottom","","Task Actions:","  space           Toggle task completion","  Enter, e, i     Edit task text","  Shift+A-Z / 0-9 Set priority","  n, a            Add new task","  y / p           Yank / Paste task","  x               Delete task","","View:","  v               Toggle completed tasks","  /               Search tasks","  s               Cycle sort mode","  u               Undo last action","","Commands:","  :q :quit        Quit","  :w :write       Save file","  :wq :x          Save and quit","  :set            Open settings","  :help           Show this help","","Press any key to close..."] {
                let style=if s=="Keyboard Shortcuts" {Style::default().fg(c.highlight).add_modifier(Modifier::BOLD)} else if matches!(s,"Navigation:"|"Task Actions:"|"View:"|"Commands:") {Style::default().fg(c.project).add_modifier(Modifier::BOLD)} else if s=="Press any key to close..." {Style::default().fg(c.muted)} else {Style::default().fg(c.text)};
                lines.push(Line::styled(s,style));
            }
            lines.remove(1);
        },
        Screen::Settings=>{
            lines.push(heading("Settings".into()));lines.push(Line::raw(""));
            let p=if app.config.priority_mode=="letter" {"Letter (A-Z)"} else {"Number (0-9)"};
            for (i,s) in [format!("Priority Mode: {p}"),format!("Theme: {}",THEMES.iter().position(|n|*n==app.config.theme).map_or(app.config.theme.as_str(),|i|THEME_NAMES[i]))].into_iter().enumerate() {
                lines.push(Line::styled(format!("{}{}",if i==app.menu {"> "} else {"  "},s),Style::default().fg(if i==app.menu {c.highlight} else {c.text}).bg(if i==app.menu {c.selection} else {c.background})));
            }
            lines.push(Line::raw(""));lines.push(Line::styled("↑/↓ Navigate • Enter Select • ESC/q Close",Style::default().fg(c.muted)));
        },
        Screen::Themes=>{
            lines.push(heading("Settings › Theme".into())); lines.push(Line::raw(""));lines.push(Line::styled("                Pri    UI   Tags   Base",Style::default().fg(c.muted)));lines.push(Line::raw(""));
            for (i,name) in THEMES.iter().enumerate() {
                let p=palette(name);let selected=i==app.theme_index;let mut spans=vec![Span::styled(format!("{}{:<14}",if selected {"> "} else {"  "},THEME_NAMES[i]),Style::default().fg(if selected {c.highlight} else {c.text}))];
                for (j,color) in [p.high,p.medium,p.low,p.success,p.highlight,p.project,p.context,p.date,p.text,p.border].into_iter().enumerate() {if matches!(j,3|5|8) {spans.push(Span::raw(" "));} spans.push(Span::styled("  ",Style::default().bg(color)));}
                lines.push(Line::from(spans).style(Style::default().bg(if selected {c.selection} else {c.background})));
            }
            lines.push(Line::raw(""));lines.push(Line::styled("↑/↓ Navigate • Enter Select • ESC Back",Style::default().fg(c.muted)));
        },
        Screen::Confirm=>{
            lines.push(heading("Settings › Priority Mode".into()));lines.push(Line::raw(""));
            lines.push(Line::styled(format!("Convert {} priorities {}?",app.tasks.iter().filter(|t|t.priority.is_some()).count(),if app.pending_mode=="number" {"letters to numbers (A→0, B→1, etc.)"} else {"numbers to letters (0→A, 1→B, etc.)"}),Style::default().fg(c.highlight)));
            lines.push(Line::raw(""));lines.push(Line::raw("Y - Convert existing priorities"));lines.push(Line::raw("N - Keep existing values (just change mode)"));lines.push(Line::raw("ESC - Cancel"));
        },
        Screen::Mismatch=>{
            lines.push(heading("Priority Format Mismatch".into()));lines.push(Line::raw(""));
            lines.push(Line::raw(format!("The file uses {} priorities, but your settings use {}.",if app.mismatch=="mixed" {"mixed (both letter and number)"} else {&app.mismatch},app.config.priority_mode)));
            lines.push(Line::raw(""));lines.push(Line::styled("How would you like to proceed?",Style::default().fg(c.context)));lines.push(Line::raw(""));
            let options=if app.mismatch=="mixed" {vec![("Convert all to letter priorities (A-Z)".into(),"Convert number priorities to letters (0→A, 1→B, etc.)".into()),("Convert all to number priorities (0-9)".into(),"Convert letter priorities to numbers (A→0, B→1, etc.)".into()),("Ignore (keep mixed)".into(),"Leave the file as-is with mixed priority formats".into())]} else {vec![(format!("Convert file to {} priorities",app.config.priority_mode),format!("Change all {} priorities to {}",app.mismatch,app.config.priority_mode)),(format!("Switch to {} priority mode",app.mismatch),format!("Update your settings to use {} priorities",app.mismatch)),("Ignore (keep both)".into(),"Leave the file as-is and continue with current settings".into())]};
            for (i,(label,description)) in options.into_iter().enumerate() {lines.push(Line::styled(format!("{} [{}] {}",if i==app.mismatch_index {">"} else {" "},i+1,label),Style::default().fg(if i==app.mismatch_index {c.highlight} else {c.text})));lines.push(Line::styled(format!("    {description}"),Style::default().fg(c.context)));}
            lines.push(Line::raw(""));lines.push(Line::styled("j/k or arrows to navigate, Enter to select, Esc to ignore",Style::default().fg(c.context)));
        },
        Screen::Main=>{}
    }
    let height=(lines.len() as u16).saturating_add(4).min(area.height);
    let widget=Paragraph::new(lines).wrap(Wrap {trim:false});
    if app.screen==Screen::Help {frame.render_widget(widget,area.inner(ratatui::layout::Margin {horizontal:1,vertical:1}));}
    else if app.screen==Screen::Mismatch {frame.render_widget(widget.block(block("",false,c).border_type(ratatui::widgets::BorderType::Double).padding(Padding::new(2,2,1,1))),Rect { height, ..area });}
    else {frame.render_widget(widget.block(block("",false,c).padding(Padding::uniform(1))),Rect { height, ..area });}
}
fn draw(frame: &mut Frame, app: &App<'_>) {
    let c=palette(&app.config.theme);
    if app.screen==Screen::Main {draw_main(frame,app,c);} else {draw_screen(frame,app,c);}
}

pub fn run(file: Option<&str>) -> Result<()> {
    let signals = crate::terminal_signals::TerminalSignals::new()?;
    let mut app=App::new(file)?;
    let result = ratatui::run(|terminal| -> Result<()> {
        loop {
            let now=Instant::now();
            if app.pending_search.as_ref().is_some_and(|(deadline,_)| *deadline<=now) {
                let (_,value)=app.pending_search.take().unwrap();
                app.search=value;
            }
            terminal.draw(|frame|draw(frame,&app))?;
            if app.quit {break;}
            let mut timeout=app.pending_search.as_ref().map(|(deadline,_)| deadline.saturating_duration_since(Instant::now()));
            if let Some(start)=app.logo_started {
                let elapsed=start.elapsed();
                if elapsed<Duration::from_millis(1950) {
                    let next=Duration::from_millis(((elapsed.as_millis()/150+1)*150) as u64);
                    let remaining=next.saturating_sub(elapsed);
                    timeout=Some(timeout.map_or(remaining,|t|t.min(remaining)));
                }
            }
            let ready=signals.poll(timeout)?;
            if signals.terminated() { break; }
            if ready {
                let event=event::read()?;
                if let Event::Key(key)=event {
                    let was_main=app.screen==Screen::Main;
                    app.key(key)?;
                    if was_main && app.screen!=Screen::Main {app.logo_started=None;}
                    else if !was_main && app.screen==Screen::Main {app.logo_started=Some(Instant::now());}
                }
            }
        }
        Ok(())
    });
    signals.exit_if_terminated();
    result
}
