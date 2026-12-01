use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::Utc;
use ratatui::{
    buffer::CellWidth,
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
struct Palette { high: Color, medium: Color, low: Color, success: Color, muted: Color, border: Color, highlight: Color, overdue: Color, project: Color, context: Color, date: Color, text: Color, dim: Color, background: Color }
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
    Palette { high:c[0], medium:c[1], low:c[2], success:c[3], muted:c[4], border:c[5], highlight:c[6], overdue:c[7], project:c[8], context:c[9], date:c[10], text:c[11], dim:c[12], background:Color::Reset }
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
struct Input {
    mode: InputMode,
    value: String,
    cursor: usize,
    search_before: Option<(String, usize)>,
    completion_index: usize,
    completion_dismissed: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen { Main, Help, Settings, Themes, Confirm, Mismatch, Archive }
struct App<'a> {
    file: Option<&'a str>, tasks: Vec<Task>, config: Config, selected: usize, panel: Panel, cursors: [usize;3],
    show_completed: bool, highlight_overdue: bool, sort: Sort, search: String, filter: Option<Filter>,
    pending_search: Option<(Instant, String)>, pending_priority: bool,
    input: Option<Input>, screen: Screen, menu: usize, theme_index: usize, pending_mode: String, archive_scroll: usize,
    mismatch: String, mismatch_index: usize, history: Vec<Vec<Task>>, redo: Vec<Vec<Task>>, yanked: Option<(Task, bool)>, log: Vec<String>, quit: bool,
}
impl<'a> App<'a> {
    fn new(file: Option<&'a str>) -> Result<Self> {
        let config = load_config(); let tasks = load_tasks(file)?;
        let has_letter = tasks.iter().any(|t| t.priority.as_deref().is_some_and(|p| p.len()==1 && p.as_bytes()[0].is_ascii_uppercase()));
        let has_number = tasks.iter().any(|t| t.priority.as_deref().is_some_and(|p| p.len()==1 && p.as_bytes()[0].is_ascii_digit()));
        let mismatch = match (has_letter, has_number) { (true,true)=>"mixed",(true,false) if config.priority_mode != "letter"=>"letter",(false,true) if config.priority_mode != "number"=>"number",_=>"" }.to_string();
        let theme_index = THEMES.iter().position(|t| *t == config.theme).unwrap_or(0);
        let screen = if mismatch.is_empty() { Screen::Main } else { Screen::Mismatch };
        Ok(Self { file, tasks, config, selected:0, panel:Panel::Tasks, cursors:[0;3], show_completed:false, highlight_overdue:false, sort:Sort::Priority, search:String::new(), filter:None, input:None, pending_search:None, pending_priority:false, screen, menu:0, theme_index, pending_mode:String::new(), archive_scroll:0, mismatch, mismatch_index:0, history:Vec::new(), redo:Vec::new(), yanked:None, log:Vec::new(), quit:false })
    }
    fn archive_line_count(&self) -> usize {
        let completed: Vec<_> = self.tasks.iter().filter(|task| task.completed).collect();
        let dates: BTreeSet<_> = completed.iter().map(|task| task.completion_date.as_deref().filter(|date| !date.is_empty())).collect();
        completed.len() + dates.len()
    }
    fn archive_max_scroll(&self) -> usize {
        let visible = ratatui::crossterm::terminal::size().map_or(1, |(_, height)| usize::from(height.saturating_sub(3)));
        self.archive_line_count().saturating_sub(visible)
    }
    fn priorities(&self) -> Vec<String> { let range = if self.config.priority_mode == "number" { b'0'..=b'4' } else { b'A'..=b'E' }; range.map(|b| (b as char).to_string()).collect() }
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
    fn snapshot(&mut self) { if self.history.len() == 50 { self.history.remove(0); } self.history.push(self.tasks.clone()); self.redo.clear(); }
    fn save(&self) -> Result<()> { if self.file.is_some_and(|p| !p.is_empty()) { save_tasks(&self.tasks, self.file)?; } Ok(()) }
    fn log(&mut self, msg: &str) { self.log.push(format!("{} {}", chrono::Local::now().format("%H:%M:%S"), msg)); if self.log.len()>100 { self.log.remove(0); } }
    fn open(&mut self, mode: InputMode, value: String) {
        let cursor = value.len();
        let search_before = (mode == InputMode::Search).then(|| (self.search.clone(), self.selected));
        self.input = Some(Input { mode, value, cursor, search_before, completion_index: 0, completion_dismissed: mode == InputMode::Edit });
    }
    fn completions(&self, input: &Input) -> Option<(usize, usize, Vec<String>)> {
        if input.completion_dismissed || !matches!(input.mode, InputMode::New | InputMode::Edit) {
            return None;
        }
        let before = &input.value[..input.cursor];
        let start = before.char_indices().rev().find(|(_, c)| c.is_whitespace())
            .map_or(0, |(index, c)| index + c.len_utf8());
        let token = &before[start..];
        let panel = match token.chars().next()? {
            '+' => Panel::Projects,
            '@' => Panel::Contexts,
            _ => return None,
        };
        let prefix = token[1..].to_lowercase();
        let tags: Vec<_> = self.tags(panel).into_iter()
            .filter(|tag| tag.to_lowercase().starts_with(&prefix))
            .collect();
        if tags.is_empty() { return None; }
        let end = input.cursor + input.value[input.cursor..].find(char::is_whitespace)
            .unwrap_or(input.value.len() - input.cursor);
        Some((start, end, tags))
    }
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
            Screen::Archive => match key {
                KeyCode::Esc | KeyCode::Char('q') => self.screen=Screen::Main,
                KeyCode::Up | KeyCode::Char('k') => self.archive_scroll=self.archive_scroll.saturating_sub(1),
                KeyCode::Down | KeyCode::Char('j') => self.archive_scroll=(self.archive_scroll+1).min(self.archive_max_scroll()),
                KeyCode::Char('g') | KeyCode::Home => self.archive_scroll=0,
                KeyCode::Char('G') | KeyCode::End => self.archive_scroll=self.archive_max_scroll(),
                _ => {}
            },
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
                "h"|"help"=>self.screen=Screen::Help,"setting"=>{self.menu=0;self.theme_index=THEMES.iter().position(|n|*n==self.config.theme).unwrap_or(0);self.screen=Screen::Settings;},
                "e"|"edit"|"e!"|"reload"=>self.log("reload file"),
                "sort priority"|"sort p"=>{self.sort=Sort::Priority;self.log("sort: priority");},"sort date"|"sort d"=>{self.sort=Sort::Date;self.log("sort: date");},"sort project"=>{self.sort=Sort::Project;self.log("sort: project");},"sort context"=>{self.sort=Sort::Context;self.log("sort: context");},
                "u"|"undo"=>self.undo()?,_ if cmd.starts_with("theme ")=>{ self.config.theme=value.trim()[6..].to_string();self.log(&format!("theme: {}",self.config.theme)); },_ if !cmd.is_empty()=>self.log(&format!("unknown: {cmd}")),_=>{} }
            },_=>{}
        } Ok(())
    }
    fn undo(&mut self) -> Result<()> {
        if let Some(previous) = self.history.pop() {
            self.redo.push(std::mem::replace(&mut self.tasks, previous));
            self.clamp();
            self.save()?;
        }
        Ok(())
    }
    fn redo(&mut self) -> Result<()> {
        if let Some(next) = self.redo.pop() {
            self.history.push(std::mem::replace(&mut self.tasks, next));
            self.clamp();
            self.save()?;
        }
        Ok(())
    }
    fn handle_input(&mut self, key: KeyEvent) -> Result<()> {
        let mut input=self.input.take().unwrap();
        if let Some((start, end, tags)) = self.completions(&input) {
            match key.code {
                KeyCode::Down | KeyCode::Tab if !key.modifiers.contains(KeyModifiers::SHIFT) => {
                    input.completion_index = (input.completion_index + 1) % tags.len();
                    self.input = Some(input);
                    return Ok(());
                }
                KeyCode::Up | KeyCode::BackTab | KeyCode::Tab => {
                    input.completion_index = (input.completion_index + tags.len() - 1) % tags.len();
                    self.input = Some(input);
                    return Ok(());
                }
                KeyCode::Enter => {
                    let prefix = &input.value[start..start + 1];
                    let replacement = format!("{prefix}{}", tags[input.completion_index.min(tags.len() - 1)]);
                    input.value.replace_range(start..end, &replacement);
                    input.cursor = start + replacement.len();
                    input.completion_dismissed = true;
                    self.input = Some(input);
                    return Ok(());
                }
                KeyCode::Esc => {
                    input.completion_dismissed = true;
                    self.input = Some(input);
                    return Ok(());
                }
                _ => {}
            }
        }
        if matches!(key.code, KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete | KeyCode::Left | KeyCode::Right | KeyCode::Home | KeyCode::End) {
            input.completion_index = 0;
            input.completion_dismissed = false;
        }
        let old_value = if input.mode==InputMode::Search {Some(input.value.clone())} else {None};
        match key.code {
            KeyCode::Enter=>{
                if input.mode==InputMode::Search {self.pending_search=None;}
                return self.submit(input);
            },
            KeyCode::Esc=>{
                if let Some((search, selected)) = input.search_before {
                    self.pending_search=None;
                    self.search=search;
                    self.selected=selected;
                    self.clamp();
                }
                return Ok(());
            },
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
        if self.pending_priority {
            match key.code {
                KeyCode::Esc => self.pending_priority = false,
                KeyCode::Char(c) if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && ((self.config.priority_mode == "letter" && ('A'..='E').contains(&c.to_ascii_uppercase()))
                        || (self.config.priority_mode == "number" && ('0'..='4').contains(&c))) => {
                    if let Some(i) = self.current() {
                        let priority = c.to_ascii_uppercase().to_string();
                        self.snapshot();
                        self.tasks[i].priority = Some(priority.clone());
                        save_tasks(&self.tasks, self.file)?;
                        if let Some(index) = self.indices().iter().position(|&task| task == i) {
                            self.selected = index;
                        } else {
                            self.clamp();
                        }
                        self.log(&format!("set priority ({priority})"));
                    }
                    self.pending_priority = false;
                }
                _ => {}
            }
            return Ok(());
        }
        if key.code == KeyCode::Char('r') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.redo()?;
            self.log("redo");
            return Ok(());
        }
        match key.code {
            KeyCode::Char('q') if key.modifiers.is_empty()=>self.quit=true,
            KeyCode::Char(':')=>self.open(InputMode::Command,String::new()),
            KeyCode::Esc=>{if self.panel!=Panel::Tasks {self.panel=Panel::Tasks;self.cursors[0]=0;} else if self.filter.is_some() || !self.search.is_empty() {self.filter=None;self.search.clear();self.pending_search=None;self.selected=0;}},
            KeyCode::BackTab | KeyCode::Tab if key.code == KeyCode::BackTab || key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.panel=match self.panel {Panel::Tasks=>Panel::Contexts,Panel::Priorities=>Panel::Tasks,Panel::Projects=>Panel::Priorities,Panel::Contexts=>Panel::Projects};self.cursors[0]=0;
            },
            KeyCode::Tab | KeyCode::Char('l') if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
                self.panel=match self.panel {Panel::Tasks=>Panel::Priorities,Panel::Priorities=>Panel::Projects,Panel::Projects=>Panel::Contexts,Panel::Contexts=>Panel::Tasks};self.cursors[0]=0;
            },
            KeyCode::Char('h') if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
                self.panel=match self.panel {Panel::Tasks=>Panel::Contexts,Panel::Priorities=>Panel::Tasks,Panel::Projects=>Panel::Priorities,Panel::Contexts=>Panel::Projects};self.cursors[0]=0;
            },
            KeyCode::Up|KeyCode::Char('k')=>self.set_cursor(self.cursor_index().saturating_sub(1)),
            KeyCode::Down|KeyCode::Char('j')=>self.set_cursor((self.cursor_index()+1).min(self.panel_len().saturating_sub(1))),
            KeyCode::Char('g')=>self.set_cursor(0),KeyCode::Char('G')=>self.set_cursor(self.panel_len().saturating_sub(1)),
            KeyCode::Enter=>{if self.panel==Panel::Tasks {if let Some(i)=self.current(){self.open(InputMode::Edit,self.tasks[i].text.clone());}} else {self.filter=match self.panel {Panel::Priorities=>self.priorities().get(self.cursors[0]).cloned().map(Filter::Priority),Panel::Projects=>self.tags(Panel::Projects).get(self.cursors[1]).cloned().map(Filter::Project),Panel::Contexts=>self.tags(Panel::Contexts).get(self.cursors[2]).cloned().map(Filter::Context),_=>None};self.panel=Panel::Tasks;self.selected=0;}},
            KeyCode::Char(' ') if self.panel==Panel::Tasks=>{let label=self.current().map(|i|self.tasks[i].text.chars().take(30).collect::<String>()).unwrap_or_else(||"task".into());self.log(&format!("toggle: {label}..."));if let Some(i)=self.current(){self.snapshot();let t=&mut self.tasks[i];t.completed=!t.completed;t.completion_date=if t.completed {Some(today())} else {None};self.save()?;}},
            KeyCode::Char('v')=>{self.show_completed=!self.show_completed;self.clamp();self.log("toggle show completed");},
            KeyCode::Char('D')=>{self.archive_scroll=0;self.screen=Screen::Archive;},
            KeyCode::Char('s')=>{self.sort=match self.sort {Sort::Priority=>Sort::Date,Sort::Date=>Sort::Project,Sort::Project=>Sort::Context,Sort::Context=>Sort::Priority};self.log("cycle sort mode");},
            KeyCode::Char('u')=>{self.undo()?;self.log("undo");},
            KeyCode::Char('r') if self.panel==Panel::Tasks && self.current().is_some()=>self.pending_priority=true,
            KeyCode::Char('n'|'a')=>{self.open(InputMode::New,String::new());self.log("new task");},
            KeyCode::Char('e'|'i') if self.panel==Panel::Tasks=>if let Some(i)=self.current(){self.open(InputMode::Edit,self.tasks[i].text.clone());self.log("edit task");},
            KeyCode::Char('/')=>{self.open(InputMode::Search,self.search.clone());self.log("search");},
            KeyCode::Char('d') if self.panel==Panel::Tasks=>{self.open(InputMode::Due,String::new());self.log("add due date");},
            KeyCode::Char('?')=>self.screen=Screen::Help,KeyCode::Char('o')=>self.highlight_overdue=!self.highlight_overdue,
            KeyCode::Char('y') if self.panel==Panel::Tasks=>{if let Some(i)=self.current(){self.yanked=Some((self.tasks[i].clone(), false));}self.log("yank task");},
            KeyCode::Char('x') if self.panel==Panel::Tasks=>{if let Some(i)=self.current(){self.snapshot();self.yanked=Some((self.tasks.remove(i), true));self.save()?;self.clamp();self.log("cut task");}},
            KeyCode::Char('p') if self.panel==Panel::Tasks=>{
                self.log("paste task");
                if let Some((mut task, cut))=self.yanked.clone() {
                    self.snapshot();
                    if !cut || self.tasks.iter().any(|existing| existing.id == task.id) {
                        task.id=self.tasks.iter().map(|t|t.id).max().unwrap_or(0)+1;
                    }
                    if !cut {task.completed=false;task.completion_date=None;task.creation_date=Some(today());}
                    let id=task.id;self.tasks.push(task);self.save()?;
                    if let Some(i)=self.indices().iter().position(|&i|self.tasks[i].id==id){self.selected=i;}
                }
            },
            KeyCode::Char(',')=>{self.menu=0;self.theme_index=THEMES.iter().position(|n|*n==self.config.theme).unwrap_or(0);self.screen=Screen::Settings;},_=>{}
        } Ok(())
    }
}

fn block<'a>(title: &'a str, focused: bool, c: Palette) -> Block<'a> {
    let title_style = Style::default().fg(if focused { c.highlight } else { c.dim })
        .add_modifier(if focused { Modifier::BOLD } else { Modifier::empty() });
    Block::default().borders(Borders::ALL)
        .title(Line::styled(format!(" {title} "), title_style))
        .border_style(Style::default().fg(if focused { c.highlight } else { c.border }))
}

fn draw_tasks(frame: &mut Frame, area: Rect, app: &App<'_>, c: Palette) {
    let indices = app.indices();
    let mut title = format!("Tasks ({})", indices.len());
    if !app.search.is_empty() {
        title.push_str(&format!(" /{}", app.search));
    } else if let Some(filter) = &app.filter {
        let label = match filter {
            Filter::Priority(value) => value.clone(),
            Filter::Project(value) => format!("+{value}"),
            Filter::Context(value) => format!("@{value}"),
        };
        title.push_str(&format!(" [{label}]"));
    }
    let panel = block(&title, app.panel == Panel::Tasks, c);
    let inner = panel.inner(area);
    frame.render_widget(panel, area);
    if indices.is_empty() {
        frame.render_widget(Paragraph::new("No tasks. Press n to add one.").style(Style::default().fg(c.dim)), inner);
        return;
    }
    let height = usize::from(inner.height);
    let start = app.selected.saturating_sub(height.saturating_sub(1))
        .min(indices.len().saturating_sub(height));
    let rows: Vec<_> = indices.iter().enumerate().skip(start).take(height).map(|(index, &i)| {
        let task = &app.tasks[i];
        let selected = app.panel == Panel::Tasks && index == app.selected;
        let style = Style::default().add_modifier(if selected { Modifier::BOLD } else { Modifier::empty() });
        let due = task.metadata.get("due");
        let overdue = !task.completed && due.is_some_and(|d| d.as_str() <= today().as_str());
        let color = if app.highlight_overdue && overdue { c.overdue } else if task.completed { c.muted } else { c.text };
        let priority = task.priority.as_deref().map_or(String::new(), |p| format!("({p}) "));
        ListItem::new(Line::from(vec![
            Span::styled(if selected { "> " } else { "  " }, style.fg(c.highlight)),
            Span::styled(if task.completed { "✓ " } else { "○ " }, style.fg(if task.completed { c.success } else { c.dim })),
            Span::styled(priority, style.fg(priority_color(task.priority.as_deref(), c))),
            Span::styled(task.creation_date.as_deref().map_or(String::new(), |date| format!("{date} ")), style.fg(c.date)),
            Span::styled(task.text.clone(), style.fg(color)),
        ]))
    }).collect();
    frame.render_widget(List::new(rows), inner);
}

fn draw_tags(frame: &mut Frame, area: Rect, app: &App<'_>, panel: Panel, c: Palette) {
    let focused = app.panel == panel;
    let cursor = if panel == Panel::Projects { app.cursors[1] } else { app.cursors[2] };
    let tags = app.tags(panel);
    let panel_block = block(panel.name(), focused, c);
    let inner = panel_block.inner(area);
    frame.render_widget(panel_block, area);
    let height = usize::from(inner.height);
    let start = cursor.saturating_sub(height.saturating_sub(1));
    let prefix = if panel == Panel::Projects { '+' } else { '@' };
    let color = if panel == Panel::Projects { c.project } else { c.context };
    let lines: Vec<_> = tags.iter().enumerate().skip(start).take(height).map(|(i, tag)| {
        let selected = focused && i == cursor;
        Line::styled(format!("{}{prefix}{tag}", if selected { "> " } else { "  " }),
            Style::default().fg(if selected { c.highlight } else { color })
                .add_modifier(if selected { Modifier::BOLD } else { Modifier::empty() }))
    }).collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_priorities(frame: &mut Frame, area: Rect, app: &App<'_>, c: Palette) {
    let focused = app.panel == Panel::Priorities;
    let panel = block("Priorities", focused, c);
    let inner = panel.inner(area);
    frame.render_widget(panel, area);
    let priorities = app.priorities();
    let height = usize::from(inner.height);
    let start = app.cursors[0].saturating_sub(height.saturating_sub(1));
    let lines: Vec<_> = priorities.iter().enumerate().skip(start).take(height).map(|(i, p)| {
        let count = app.tasks.iter().filter(|t| !t.completed && t.priority.as_ref() == Some(p)).count();
        let selected = focused && i == app.cursors[0];
        Line::styled(format!("{}({p})  {count}", if selected { "> " } else { "  " }),
            Style::default().fg(if selected { c.highlight } else { priority_color(Some(p), c) })
                .add_modifier(if selected { Modifier::BOLD } else { Modifier::empty() }))
    }).collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_main(frame: &mut Frame, app: &App<'_>, c: Palette) {
    let area = frame.area();
    if area.width < 30 || area.height < 8 {
        frame.render_widget(Paragraph::new("Terminal too small (minimum 30x8). Ctrl+C to quit."), area);
        return;
    }
    let footer_height = if app.input.as_ref().is_some_and(|input| input.mode != InputMode::Command) { 3 } else { 1 };
    let [body, footer] = Layout::vertical([Constraint::Min(0), Constraint::Length(footer_height)]).areas(area);
    if body.width < 70 {
        match app.panel {
            Panel::Tasks => draw_tasks(frame, body, app, c),
            Panel::Priorities => draw_priorities(frame, body, app, c),
            panel => draw_tags(frame, body, app, panel, c),
        }
    } else {
        let [sidebar, main] = Layout::horizontal([Constraint::Length(26), Constraint::Min(0)]).areas(body);
        let [priorities, projects, contexts] = Layout::vertical([
            Constraint::Percentage(34), Constraint::Percentage(33), Constraint::Percentage(33),
        ]).areas(sidebar);
        draw_priorities(frame, priorities, app, c);
        draw_tags(frame, projects, app, Panel::Projects, c);
        draw_tags(frame, contexts, app, Panel::Contexts, c);
        let history_height = if main.height >= 15 { 5 } else { 0 };
        let [tasks, history] = Layout::vertical([Constraint::Min(0), Constraint::Length(history_height)]).areas(main);
        draw_tasks(frame, tasks, app, c);
        if history_height > 0 {
            let panel = block("History", false, c);
            let inner = panel.inner(history);
            frame.render_widget(panel, history);
            let start = app.log.len().saturating_sub(usize::from(inner.height));
            let lines: Vec<_> = app.log.iter().skip(start).map(|s| Line::styled(s.clone(), Style::default().fg(c.dim))).collect();
            frame.render_widget(Paragraph::new(lines), inner);
        }
    }
    let hints = if app.pending_priority {
        if app.config.priority_mode == "letter" { "Priority: a-e | Esc cancel".to_owned() }
        else { "Priority: 0-4 | Esc cancel".to_owned() }
    } else if app.filter.is_some() || !app.search.is_empty() {
        format!("{} | Esc clear | D archive | r rank | q quit | ? help", app.panel.name())
    } else if area.width < 70 {
        format!("{} | D archive | r rank | x cut | p paste | q quit | ?", app.panel.name())
    } else {
        format!("{}  sort:{}  D archive  r rank  x cut  p paste  u undo  ^R redo  q quit  ?", app.panel.name(), app.sort.name())
    };
    frame.render_widget(Paragraph::new(hints).style(Style::default().fg(c.dim)), footer);
    if let Some(input) = &app.input {
        if input.mode == InputMode::Command {
            let width = area.width.saturating_sub(2).min(60);
            let popup = Rect::new(area.x + (area.width - width) / 2, area.y + 3.min(area.height - 4), width, 3);
            let border = Block::default().borders(Borders::ALL)
                .border_type(ratatui::widgets::BorderType::Rounded)
                .border_style(Style::default().fg(c.highlight));
            let inner = border.inner(popup);
            let cursor = input.value[..input.cursor].cell_width().saturating_add(1);
            let scroll = cursor.saturating_sub(inner.width.saturating_sub(1));
            let line = Line::from(vec![
                Span::styled(":", Style::default().fg(c.highlight)),
                Span::styled(input.value.as_str(), Style::default().fg(c.text)),
            ]);
            frame.render_widget(Clear, popup);
            frame.render_widget(border, popup);
            frame.render_widget(Paragraph::new(line).scroll((0, scroll)), inner);
            frame.set_cursor_position((inner.x + cursor - scroll, inner.y));
            return;
        }
        let prompt = match input.mode { InputMode::New => "New task", InputMode::Edit => "Edit task", InputMode::Search => "Search", InputMode::Due => "Due date (YYYY-MM-DD)", InputMode::Command => ":" };
        let line = Line::from(vec![
            Span::styled(format!("{prompt} "), Style::default().fg(c.highlight)),
            Span::styled(input.value[..input.cursor].to_string(), Style::default().fg(c.text)),
            Span::styled("█", Style::default().fg(c.highlight)),
            Span::styled(input.value[input.cursor..].to_string(), Style::default().fg(c.text)),
        ]);
        frame.render_widget(Paragraph::new(line).block(block("Input", true, c)), footer);
        if let Some((start, _, tags)) = app.completions(input) {
            let visible = tags.len().min(5).min(usize::from(footer.y.saturating_sub(area.y + 2)));
            if visible > 0 {
                let width = area.width.min(40);
                let height = visible as u16 + 2;
                let popup = Rect::new(area.x, footer.y.saturating_sub(height), width, height);
                let title = if input.value.as_bytes()[start] == b'+' { "Projects: ↑↓ Tab Enter" } else { "Contexts: ↑↓ Tab Enter" };
                let border = block(title, true, c);
                let inner = border.inner(popup);
                let selected = input.completion_index.min(tags.len() - 1);
                let first = selected.saturating_sub(visible - 1);
                let prefix = input.value.as_bytes()[start] as char;
                let lines: Vec<_> = tags.iter().enumerate().skip(first).take(visible).map(|(index, tag)| {
                    let active = index == selected;
                    Line::styled(format!("{}{prefix}{tag}", if active { "> " } else { "  " }),
                        Style::default().fg(if active { c.highlight } else { c.text })
                            .add_modifier(if active { Modifier::BOLD } else { Modifier::empty() }))
                }).collect();
                frame.render_widget(Clear, popup);
                frame.render_widget(border, popup);
                frame.render_widget(Paragraph::new(lines), inner);
            }
        }
    }
}
fn draw_screen(frame: &mut Frame, app: &App<'_>, c: Palette) {
    let area=frame.area(); frame.render_widget(Clear,area);
    frame.render_widget(Block::default().style(Style::default().fg(c.text).bg(c.background)),area);
    let mut lines:Vec<Line<'static>>=Vec::new();
    let heading=|s: String| Line::styled(s,Style::default().fg(c.highlight).add_modifier(Modifier::BOLD));
    match app.screen {
        Screen::Help=>{
            for s in ["Keyboard Shortcuts","","Navigation:","  j/k, Up/Down    Move up/down in list","  Tab/l           Next panel","  Shift+Tab/h     Previous panel","  g, G            Go to top/bottom","  q / :q          Quit","","Task Actions:","  space           Toggle task completion","  Enter, e, i     Edit task text","  r then a-e/0-4 Set priority (Esc cancels)","  n, a            Add new task","  x / y / p       Cut / Yank / Paste task","","View:","  v               Toggle completed tasks","  D               Completed tasks by date","  /               Search tasks","  s               Cycle sort mode","  u / Ctrl+R      Undo / Redo","","Commands:","  :w :write       Save file","  :wq :x          Save and quit","  :setting        Open settings","  :help           Show this help","","Press any key to close..."] {
                let style=if s=="Keyboard Shortcuts" {Style::default().fg(c.highlight).add_modifier(Modifier::BOLD)} else if matches!(s,"Navigation:"|"Task Actions:"|"View:"|"Commands:") {Style::default().fg(c.project).add_modifier(Modifier::BOLD)} else if s=="Press any key to close..." {Style::default().fg(c.muted)} else {Style::default().fg(c.text)};
                lines.push(Line::styled(s,style));
            }
            lines.remove(1);
        },
        Screen::Settings=>{
            lines.push(heading("Settings".into()));lines.push(Line::raw(""));
            let p=if app.config.priority_mode=="letter" {"Letter (A-E)"} else {"Number (0-4)"};
            for (i,s) in [format!("Priority Mode: {p}"),format!("Theme: {}",THEMES.iter().position(|n|*n==app.config.theme).map_or(app.config.theme.as_str(),|i|THEME_NAMES[i]))].into_iter().enumerate() {
                lines.push(Line::styled(format!("{}{}",if i==app.menu {"> "} else {"  "},s),Style::default().fg(if i==app.menu {c.highlight} else {c.text}).add_modifier(if i==app.menu {Modifier::BOLD} else {Modifier::empty()})));
            }
            lines.push(Line::raw(""));lines.push(Line::styled("↑/↓ Navigate • Enter Select • ESC/q Close",Style::default().fg(c.muted)));
        },
        Screen::Themes=>{
            lines.push(heading("Settings › Theme".into())); lines.push(Line::raw(""));lines.push(Line::styled("                Pri    UI   Tags   Base",Style::default().fg(c.muted)));lines.push(Line::raw(""));
            for (i,name) in THEMES.iter().enumerate() {
                let p=palette(name);let selected=i==app.theme_index;let mut spans=vec![Span::styled(format!("{}{:<14}",if selected {"> "} else {"  "},THEME_NAMES[i]),Style::default().fg(if selected {c.highlight} else {c.text}))];
                for (j,color) in [p.high,p.medium,p.low,p.success,p.highlight,p.project,p.context,p.date,p.text,p.border].into_iter().enumerate() {if matches!(j,3|5|8) {spans.push(Span::raw(" "));} spans.push(Span::styled("  ",Style::default().bg(color)));}
                lines.push(Line::from(spans).style(Style::default().add_modifier(if selected {Modifier::BOLD} else {Modifier::empty()})));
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
        Screen::Main | Screen::Archive=>{}
    }
    let height=(lines.len() as u16).saturating_add(4).min(area.height);
    let widget=Paragraph::new(lines).wrap(Wrap {trim:false});
    if app.screen==Screen::Help {frame.render_widget(widget,area.inner(ratatui::layout::Margin {horizontal:1,vertical:1}));}
    else if app.screen==Screen::Mismatch {frame.render_widget(widget.block(block("",false,c).border_type(ratatui::widgets::BorderType::Double).padding(Padding::new(2,2,1,1))),Rect { height, ..area });}
    else {frame.render_widget(widget.block(block("",false,c).padding(Padding::uniform(1))),Rect { height, ..area });}
}
fn draw_archive(frame: &mut Frame, app: &App<'_>, c: Palette) {
    let area = frame.area();
    let [body, footer] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(area);
    let panel = block("Completed by date", true, c);
    let inner = panel.inner(body);
    frame.render_widget(panel, body);
    let mut tasks: Vec<_> = app.tasks.iter().filter(|task| task.completed).collect();
    tasks.sort_by(|a, b| b.completion_date.cmp(&a.completion_date).then(a.id.cmp(&b.id)));
    let mut lines = Vec::new();
    let mut previous: Option<Option<&str>> = None;
    for task in tasks {
        let date = task.completion_date.as_deref().filter(|date| !date.is_empty());
        if previous != Some(date) {
            lines.push(Line::styled(date.unwrap_or("No completion date").to_owned(), Style::default().fg(c.highlight).add_modifier(Modifier::BOLD)));
            previous = Some(date);
        }
        let priority = task.priority.as_deref().map_or(String::new(), |priority| format!("({priority}) "));
        lines.push(Line::styled(format!("  ✓ {priority}{}", task.text), Style::default().fg(c.text)));
    }
    if lines.is_empty() { lines.push(Line::styled("No completed tasks yet.", Style::default().fg(c.dim))); }
    let scroll = app.archive_scroll.min(u16::MAX as usize) as u16;
    frame.render_widget(Paragraph::new(lines).scroll((scroll, 0)), inner);
    frame.render_widget(Paragraph::new("j/k scroll | g/G top/bottom | Esc/q back").style(Style::default().fg(c.dim)), footer);
}

fn draw(frame: &mut Frame, app: &App<'_>) {
    let c=palette(&app.config.theme);
    match app.screen {
        Screen::Main => draw_main(frame, app, c),
        Screen::Archive => draw_archive(frame, app, c),
        _ => draw_screen(frame, app, c),
    }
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
                app.selected=0;
            }
            terminal.draw(|frame|draw(frame,&app))?;
            if app.quit {break;}
            let timeout=app.pending_search.as_ref().map(|(deadline,_)| deadline.saturating_duration_since(Instant::now()));
            let ready=signals.poll(timeout)?;
            if signals.terminated() { break; }
            if ready {
                let event=event::read()?;
                if let Event::Key(key)=event {
                    app.key(key)?;
                }
            }
        }
        Ok(())
    });
    signals.exit_if_terminated();
    result
}
