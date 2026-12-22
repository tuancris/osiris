//! Language server, debugger and Git integration for the Win32 workbench.

use super::app::{App, Focus, Tool};
use crate::model::dap::{self, Breakpoints, Dap};
use crate::model::editor::EditKind;
use crate::model::lsp::{self, Completion, Diag, Lsp};
use crate::model::run::{command_for, python_for};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub struct Comp {
    pub items: Vec<Completion>,
    pub shown: Vec<usize>,
    pub sel: usize,
    /// Char offset where the identifier being completed starts.
    pub start: usize,
}

#[derive(Default)]
pub struct Ide {
    pub lsp: HashMap<&'static str, Lsp>,
    pub lsp_failed: HashSet<&'static str>,
    pub diags: HashMap<PathBuf, Vec<Diag>>,
    pub comp: Option<Comp>,
    pub hover: Option<Vec<(bool, String)>>,
    /// Parameter Info shown above the caret while typing a call's arguments.
    pub signature: Option<lsp::Signature>,
    pub dap: Option<Dap>,
    pub background: Vec<(Dap,Option<(PathBuf,usize)>)>,
    pub breakpoints: Breakpoints,
    pub exec_line: Option<(PathBuf, usize)>,


    pub term_cwd: Option<PathBuf>,
    pub debug_sel: usize,
    pub var_keys: Vec<String>,
    /// Language server results for the code-navigation tool windows (Find Usages,
    /// Structure, Hierarchy, Documentation); drained by their `Panel::poll`.
    pub nav_events: Vec<lsp::Event>,
    /// Bookmarked lines per file (kept by the Bookmarks tool window, painted in the gutter).
    pub bookmarks: HashMap<PathBuf, std::collections::BTreeSet<usize>>,
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Runs a short git command and returns its stdout+stderr lines.
pub fn git(dir: &Path, args: &[&str]) -> (bool, Vec<String>) {
    let mut cmd = std::process::Command::new(crate::state::get("git.path").unwrap_or_else(|| "git".into()));
    cmd.args(args).current_dir(dir);
    #[cfg(windows)]
    {
        use crate::compat::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    match cmd.output() {
        Ok(o) => {
            let mut v: Vec<String> = String::from_utf8_lossy(&o.stdout).lines().map(str::to_owned).collect();
            v.extend(String::from_utf8_lossy(&o.stderr).lines().map(str::to_owned));
            (o.status.success(), v)
        }
        Err(e) => (false, vec![format!("git: {e}")]),
    }
}

impl App {
    // ------------------------------------------------------------------ LSP

    /// Starts the language server for the active file if needed and keeps it in sync.
    pub fn lsp_sync(&mut self) {
        if crate::state::get("power.save").as_deref()==Some("1"){return}
        let Some(project) = self.project.clone() else { return };
        let Some(od) = self.docs.get(self.active) else { return };
        let Some(path) = od.doc.path.clone() else { return };
        let Some(lang) = lsp::language_id(&path) else { return };
        if !self.ide.lsp.contains_key(lang) && !self.ide.lsp_failed.contains(lang) {
            match lsp::find_server(lang, &project).and_then(|spec| Lsp::start(spec, &project, self.notify()).map_err(|e| e.to_string())) {
                Ok(l) => {
                    self.ide.lsp.insert(lang, l);
                }
                Err(e) => {
                    self.ide.lsp_failed.insert(lang);
                    self.flash(format!("Language server unavailable: {e}"));
                    return;
                }
            }
        }
        let od = &self.docs[self.active];
        if let Some(l) = self.ide.lsp.get_mut(lang) {
            if l.is_open(&path) {
                l.sync(&path, &od.doc.rope, od.doc.version);
            } else {
                l.did_open(&path, lang, &od.doc.rope, od.doc.version);
            }
        }
    }

    fn with_lsp(&mut self, f: impl FnOnce(&mut Lsp, &Path, &ropey::Rope, usize)) {
        self.lsp_sync();
        let Some(od) = self.docs.get(self.active) else { return };
        let Some(path) = od.doc.path.clone() else { return };
        let Some(lang) = lsp::language_id(&path) else { return };
        if let Some(l) = self.ide.lsp.get_mut(lang) {
            f(l, &path, &od.doc.rope, od.doc.caret);
        }
    }

    pub fn request_completion(&mut self, trigger: Option<char>) {
        self.with_lsp(|l, p, r, c| l.completion(p, r, c, trigger));
    }

    pub fn hierarchy(&mut self,c:&str){
        self.with_lsp(|l,p,r,pos|l.hierarchy(p,r,pos,c));
    }
    pub fn navigate_lsp(&mut self, implementation: bool) {
        self.with_lsp(|l,p,r,c|l.navigate(p,r,c,implementation));
    }
    pub fn goto_definition(&mut self) {
        self.with_lsp(|l, p, r, c| l.definition(p, r, c));
    }

    pub fn find_usages(&mut self) -> bool {
        let mut sent=false;
        self.with_lsp(|l, p, r, c| {l.references(p, r, c);sent=true;});
        if !sent {self.flash("No language server for this file");}
        sent
    }

    /// Parameter Info (Ctrl+P), or a refresh while it is shown.
    pub fn parameter_info(&mut self, trigger: Option<char>) {
        self.lsp_sync();
        self.with_lsp(|l, p, r, c| l.signature_help(p, r, c, trigger));
    }

    pub fn quick_doc(&mut self) {
        self.with_lsp(|l, p, r, c| l.hover(p, r, c));
    }

    /// The language server of the active file (started if needed) and the file.
    fn active_lsp(&mut self) -> Option<(&'static str, PathBuf)> {
        self.lsp_sync();
        let path = self.doc()?.doc.path.clone()?;
        let lang = lsp::language_id(&path)?;
        self.ide.lsp.contains_key(lang).then_some((lang, path))
    }

    /// Asks for the outline of the active file; the server's name when sent.
    pub fn lsp_document_symbols(&mut self) -> Option<&'static str> {
        let (lang, path) = self.active_lsp()?;
        let l = self.ide.lsp.get_mut(lang)?;
        l.document_symbols(&path);
        Some(l.name)
    }

    /// Hover at the caret for the Documentation tool window.
    pub fn lsp_hover_doc(&mut self) -> bool {
        let mut sent = false;
        self.with_lsp(|l, p, r, c| {
            l.hover_doc(p, r, c);
            sent = true;
        });
        sent
    }

    /// `textDocument/prepareCallHierarchy` at the caret; Err explains why it can't run.
    pub fn lsp_prepare_call_hierarchy(&mut self) -> Result<&'static str, String> {
        let Some(path) = self.doc().and_then(|d| d.doc.path.clone()) else { return Err("Open a file and place the caret on a function".into()) };
        let Some((lang, _)) = self.active_lsp() else {
            return Err(format!("No language server for {}", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
        };
        let Some(od) = self.docs.get(self.active) else { return Err(String::new()) };
        let Some(l) = self.ide.lsp.get_mut(lang) else { return Err(String::new()) };
        if l.supports("callHierarchyProvider") == Some(false) {
            return Err(format!("{} doesn't support the call hierarchy", l.name));
        }
        l.prepare_call_hierarchy(&path, &od.doc.rope, od.doc.caret);
        Ok(l.name)
    }

    /// `callHierarchy/incomingCalls` for an item a server of `path`'s language returned.
    pub fn lsp_incoming_calls(&mut self, path: &Path, item: serde_json::Value, token: u64) -> bool {
        let Some(l) = lsp::language_id(path).and_then(|lang| self.ide.lsp.get_mut(lang)) else { return false };
        l.incoming_calls(item, token);
        true
    }

    pub fn lsp_saved(&mut self) {
        let paths: Vec<PathBuf> = self.docs.iter().filter_map(|d| d.doc.path.clone()).collect();
        for l in self.ide.lsp.values_mut() {
            for p in &paths {
                if l.is_open(p) {
                    l.did_save(p);
                }
            }
        }
    }

    /// Prefix start for completion at the caret.
    fn ident_start(&self) -> usize {
        let Some(od) = self.doc() else { return 0 };
        let mut p = od.doc.caret;
        while p > 0 && is_ident(od.doc.rope.char(p - 1)) {
            p -= 1;
        }
        p
    }

    pub fn refilter_completion(&mut self) {
        let start = self.ident_start();
        let Some(od) = self.docs.get(self.active) else { return };
        let caret = od.doc.caret;
        let Some(c) = self.ide.comp.as_mut() else { return };
        if caret < c.start || start != c.start {
            self.ide.comp = None;
            return;
        }
        let prefix: String = od.doc.rope.slice(c.start..caret).to_string();
        c.shown = lsp::filter_completions(&c.items, &prefix);
        c.sel = 0;
        if c.shown.is_empty() {
            self.ide.comp = None;
        }
    }

    pub fn accept_completion(&mut self) {
        let Some(c) = self.ide.comp.take() else { return };
        let Some(&i) = c.shown.get(c.sel) else { return };
        let text = c.items[i].insert.clone();
        if let Some(od) = self.doc_mut() {
            od.doc.anchor = c.start.min(od.doc.caret);
            od.doc.insert(&text, EditKind::Other);
        }
        self.after_edit();
    }

    /// Called after any keystroke that may have changed the buffer.
    pub fn after_edit(&mut self) {
        self.lsp_sync();
    }

    /// Typed-character hook: refilter or trigger completion.
    pub fn on_typed(&mut self, ch: char) {
        // Parameter Info opens on `(` and follows `,` / `)` while it is up, like IDEA's auto popup.
        if ch == '(' && crate::state::options().editor.completion.parameter_info || self.ide.signature.is_some() && matches!(ch, ',' | ')' | '(') {
            self.parameter_info(Some(ch));
        }
        if !crate::state::options().editor.completion.auto_popup && self.ide.comp.is_none() {
            self.lsp_sync();
            return;
        }
        let triggers = self.doc().and_then(|d| d.doc.path.as_deref()).and_then(lsp::language_id).and_then(|l| self.ide.lsp.get(l)).map(|l| l.triggers.clone()).unwrap_or_default();
        if triggers.contains(&ch) {
            self.ide.comp = None;
            self.lsp_sync();
            self.request_completion(Some(ch));
        } else if is_ident(ch) {
            if self.ide.comp.is_some() {
                self.refilter_completion();
                self.lsp_sync();
            } else {
                self.lsp_sync();
                // Auto-popup after the second identifier character, like the IntelliJ default.
                let start = self.ident_start();
                if self.doc().is_some_and(|d| d.doc.caret - start == 2) {
                    self.request_completion(None);
                }
            }
        } else {
            self.ide.comp = None;
            self.lsp_sync();
        }
    }

    pub fn goto(&mut self, path: &Path, line: usize, col: usize) {
        let origin = self.here();
        if self.doc().and_then(|d| d.doc.path.as_deref()) != Some(path) {
            self.open_without_history(path);
        }
        if let Some(od) = self.doc_mut() {
            if od.doc.path.as_deref() != Some(path) {
                return;
            }
            let line = line.min(od.doc.line_count().saturating_sub(1));
            let p = od.doc.pos(line, col);
            od.doc.caret = p;
            od.doc.anchor = p;
            od.doc.extra.clear();
            od.doc.scroll_line = (line as f32 - 10.0).max(0.0);
            if let Some(point) = origin && (point.path != path || point.pos != p) {
                self.nav.push(point);
            }
        }
        self.focus = Focus::Editor;
    }

    // ---------------------------------------------------------------- events

    /// Drains language server and debugger messages; called on every notify.
    pub fn poll_ide(&mut self) {
        let mut evs = Vec::new();
        let mut dead = Vec::new();
        for (k, l) in self.ide.lsp.iter_mut() {
            evs.extend(l.poll());
            if !l.alive() {
                dead.push(*k);
            }
        }
        for k in dead {
            self.ide.lsp.remove(k);
            self.ide.lsp_failed.insert(k);
        }
        self.ide.nav_events.clear();
        for e in evs {
            match e {
                lsp::Event::Workspace(query,items)=>{
                    if let Some(p)=&mut self.popup && p.semantic_query.as_ref()==Some(&query){
                        p.merge_symbols(items,self.project.as_deref(),true);
                        self.refilter_popup_keeping_selection();
                    }
                }
                lsp::Event::Symbols { .. } | lsp::Event::HoverDoc { .. } | lsp::Event::CallItems { .. } | lsp::Event::NavError { .. } => self.ide.nav_events.push(e),
                lsp::Event::Locations { kind: lsp::LocKind::References, items } => {
                    self.ide.nav_events.push(lsp::Event::Locations { kind: lsp::LocKind::References, items });
                    self.show_tool(Tool::FindUsages);
                }
                lsp::Event::Diagnostics { path, items } => {
                    self.ide.diags.insert(path, items);
                }
                lsp::Event::Completion { path, items, .. } => {
                    let items=super::actions::gaps::filter_completion(self,items);
                    if self.doc().and_then(|d| d.doc.path.as_deref()) == Some(path.as_path()) && !items.is_empty() {
                        let start = self.ident_start();
                        self.ide.comp = Some(Comp { items, shown: Vec::new(), sel: 0, start });
                        self.refilter_completion();
                    }
                }
                lsp::Event::Hover { path, pos, lines } => self.hover_answer(&path, pos, lines),
                lsp::Event::Locations { kind:lsp::LocKind::Definition, items } => {
                    if super::actions::gaps::on_definition(self,&items){continue}
                    if let Some(l)=items.first(){
                        self.goto(&l.path,l.line as usize,0);
                        if let Some(od)=self.doc_mut().filter(|d|d.doc.path.as_ref()==Some(&l.path)){
                            let p=lsp::from_lsp(&od.doc.rope,l.line,l.col);
                            od.doc.caret=p;
                            od.doc.anchor=p;
                        }
                    } else {self.flash("No definition found");}
                }
                lsp::Event::Edits { label, files } => self.apply_file_edits(&label, files),
                lsp::Event::CodeActions(items) => self.show_code_actions(items),
                lsp::Event::Signature { path, sig } => {
                    if self.doc().and_then(|d| d.doc.path.as_ref()) == Some(&path) {
                        self.ide.signature = sig;
                    }
                }
                lsp::Event::Message(m) => self.flash(m),
                lsp::Event::Progress(_) => {}
                lsp::Event::Exited(m) => self.flash(format!("Language server stopped: {m}")),
            }
        }
        let mut alerts=Vec::new();
        self.ide.background.retain_mut(|(d,loc)|{
            for event in d.poll(){
                match event {
                    dap::Event::Stopped{path,line}=>{*loc=path.map(|p|(p,line));alerts.push("Background debugger paused".to_owned());}
                    dap::Event::Continued=>*loc=None,
                    dap::Event::Error(e)|dap::Event::Info(e)=>alerts.push(e),
                    dap::Event::StepTargets(_)|dap::Event::FullValue(..)=>{}
                    dap::Event::Ended=>return false,
                }
            }
            d.is_active()
        });
        for msg in alerts {self.flash(msg);}
        let devs = self.ide.dap.as_mut().map(|d| d.poll()).unwrap_or_default();
        for e in devs {
            match e {
                dap::Event::Stopped { path, line } => {
                    super::actions::gaps_run::on_stopped(self, path.as_deref(), line);
                    if let Some(p) = path {
                        self.goto(&p, line, 0);
                        self.ide.exec_line = Some((p, line));
                    }
                    let opts=crate::state::options();
                    if opts.debugger.show_on_breakpoint { self.bottom_tool = Some(Tool::Debug); }
                    self.debug_stopped();
                    if opts.debugger.focus_app_on_breakpoint { self.raise(); }
                }
                dap::Event::Continued => self.ide.exec_line = None,
                dap::Event::Ended => {
                    self.ide.exec_line = None;
                    if crate::state::options().debugger.hide_on_termination && self.bottom_tool==Some(Tool::Debug) {
                        self.hide_tool(Tool::Debug);
                    }
                    self.flash("Debug session ended");
                }
                dap::Event::Error(m) | dap::Event::Info(m) => self.flash(m),
                dap::Event::FullValue(name, text, copy) => self.debug_full_value(name, text, copy),
                dap::Event::StepTargets(t) => super::actions::gaps_run::step_targets(self, t),
            }
        }
    }

    fn raise(&self) {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(self.hwnd);
        }
    }

    // ---------------------------------------------------------------- debug

    pub fn install_debug_as(&mut self,mut d:Dap,title:&str){
        d.title=title.to_owned();
        self.install_debug(d);
    }
    pub fn install_debug(&mut self,mut d:Dap){
        // Watches belong to the workbench, not to one session.
        if d.watches.is_empty(){d.watches=super::debug_view::saved_watches().into_iter().map(|w|(w,None)).collect();}
        if d.title.is_empty(){d.title=d.program().and_then(|p|p.file_name().map(|n|n.to_string_lossy().into_owned())).unwrap_or_else(||"Debug".into());}
        let line=self.ide.exec_line.take();
        if let Some(old)=self.ide.dap.replace(d) && old.is_active(){self.ide.background.push((old,line));}
    }
    pub fn switch_debug(&mut self,i:usize){
        if i>=self.ide.background.len(){return}
        let (d,line)=self.ide.background.remove(i);
        self.install_debug(d);
        if let Some((p,n))=&line{self.goto(p,*n,0);}
        self.ide.exec_line=line;
    }
    pub fn debugging(&self) -> bool {
        self.ide.dap.as_ref().is_some_and(|d| d.is_active())
    }

    pub fn debug_current(&mut self) {
        self.save_all();
        let Some(project) = self.project.clone() else {
            self.flash("Open a project first");
            return;
        };
        let file = self.doc().and_then(|d| d.doc.path.clone()).or_else(|| {
            let o = project.join("odoo-bin");
            o.is_file().then_some(o)
        });
        // Rust, C/C++ and Maven/Gradle Java are built with debug info first (off the UI thread).
        if let Some(path) = file.clone() {
            if self.build_then_debug(&path, &project) {
                return;
            }
        }
        if let Some(path)=file.as_ref().filter(|p|p.extension().is_some_and(|e|matches!(e.to_string_lossy().to_ascii_lowercase().as_str(),"go"|"dll"|"exe"|"rb"|"php"|"java"|"js"|"mjs"|"cjs"|"ts"|"mts"|"cts"))){
            
            match Dap::compiled(path,&[],&[],&project,self.ide.breakpoints.clone(),self.notify()){
                Ok(d)=>{self.install_debug(d);self.bottom_tool=Some(Tool::Debug);}
                Err(e)=>self.debug_failed(e, super::debugtools::Retry::Current),
            }
            return
        }
        let Some(file) = file.filter(|p| p.extension().is_some_and(|e| e == "py") || p.ends_with("odoo-bin")) else {
            self.flash("Open a Python, Java, JavaScript/TypeScript, Go, C#, Rust, C/C++, PHP or Ruby file to debug it");
            return;
        };
        let Some((_, mut args)) = command_for(&project, &file) else { return };
        if !args.is_empty() {
            args.remove(0);
        }
        
        let cwd = if file.ends_with("odoo-bin") { file.parent().unwrap_or(&project).to_path_buf() } else { project.clone() };
        match Dap::start_python(&python_for(&project), &file, &args, &cwd, self.ide.breakpoints.clone(), self.notify()) {
            Ok(d) => {
                self.install_debug(d);
                self.bottom_tool = Some(Tool::Debug);
            }
            Err(e) => self.debug_failed(e, super::debugtools::Retry::Current),
        }
    }

    pub fn toggle_breakpoint_at(&mut self, line: usize) {
        let Some(path) = self.doc().and_then(|d| d.doc.path.clone()) else { return };
        let set = self.ide.breakpoints.entry(path.clone()).or_default();
        if set.remove(&line) {
            crate::model::dap::set_condition(&path, line, None);
        } else {
            set.insert(line);
        }
        let set = set.clone();
        if set.is_empty() {
            self.ide.breakpoints.remove(&path);
        }
        for (d,_) in &mut self.ide.background{d.set_breakpoints(&path,&set);}
        if let Some(d) = self.ide.dap.as_mut() {
            d.set_breakpoints(&path, &set);
        }
    }

    /// Condition editor for the breakpoint on `line` (blank removes the condition).
    pub fn breakpoint_condition_dialog(&mut self, path: PathBuf, line: usize) {
        let current = crate::model::dap::condition(&path, line).unwrap_or_default();
        let title = format!("{}:{}", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), line + 1);
        self.open_dialog(Box::new(super::dialogs::InputDialog::new(&title, "Condition (stop only when true):", &current, move |app, cond| {
            crate::model::dap::set_condition(&path, line, Some(&cond));
            let set = app.ide.breakpoints.get(&path).cloned().unwrap_or_default();
            for (d, _) in &mut app.ide.background {
                d.set_breakpoints(&path, &set);
            }
            if let Some(d) = app.ide.dap.as_mut() {
                d.set_breakpoints(&path, &set);
            }
            app.flash(if cond.trim().is_empty() { "Breakpoint condition removed".to_owned() } else { format!("Breakpoint condition: {}", cond.trim()) });
        })));
    }

    pub fn toggle_breakpoint(&mut self) {
        if let Some(od) = self.doc() {
            let line = od.doc.rope.char_to_line(od.doc.caret);
            self.toggle_breakpoint_at(line);
        }
    }

    /// Run to Cursor (Alt+F9): continue the paused session up to the caret line of the active file.
    pub fn run_to_cursor(&mut self) {
        let Some((path, line)) = self.doc().and_then(|d| Some((d.doc.path.clone()?, d.doc.line_col(d.doc.caret).0))) else { return };
        let paused = self.ide.dap.as_ref().is_some_and(|d| d.state == crate::model::dap::State::Stopped);
        if !paused {
            self.flash("Run to Cursor needs a paused debug session");
            return;
        }
        self.debug_cmd(|d| d.run_to_line(&path, line));
    }

    /// Stops the foreground debug session only (the Stop button of the Debug tool window).
    pub fn stop_debug(&mut self) {
        if let Some(d) = self.ide.dap.as_mut() {
            d.stop();
        }
        self.ide.exec_line = None;
    }

    pub fn debug_cmd(&mut self, f: impl FnOnce(&mut Dap)) {
        if let Some(d) = self.ide.dap.as_mut() {
            let n:Vec<String>=d.watches.iter().map(|w|w.0.clone()).collect();
            f(d);
            if d.watches.len()!=n.len()||d.watches.iter().zip(&n).any(|(w,o)|w.0!=*o){super::debug_view::save_watches(d.watches.iter().map(|w|w.0.as_str()));}
        }
    }

    pub fn stop_all(&mut self) {
        self.stop_runs();
        self.stop_debug_sessions();
    }

    /// Ends the foreground debug session and every background one (IDE exit, project
    /// switch or close, Stop All): their adapters and debuggees must not outlive them.
    pub fn stop_debug_sessions(&mut self) {
        if let Some(d) = self.ide.dap.as_mut() {
            d.stop();
        }
        for (mut d, _) in self.ide.background.drain(..) {
            d.stop();
        }
        self.ide.exec_line = None;
    }

    // ------------------------------------------------------------------ git

    /// Long-running git commands stream into the terminal.
    pub fn git_stream(&mut self, args: &[&str]) {
        if self.terminal.is_running(){self.flash("Another terminal operation is active");return}
        let Some(p) = self.vcs_root.clone().or_else(|| self.project.clone()) else { return };
        let git = crate::state::get("git.path").unwrap_or_else(|| "git".into());
        self.terminal.start(format!("git {}", args.join(" ")), git.into(), args.iter().map(|s| s.to_string()).collect(), &p, self.notify());
        self.panel::<super::terminal::Terminal,_>(Tool::Terminal,|p,_|p.git_output()); self.bottom_tool = Some(Tool::Terminal);
    }

    pub fn terminal_cwd(&self) -> PathBuf {
        self.ide.term_cwd.clone().or_else(|| self.project.clone()).unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
    }
}
