//! The Commit tool window's change tree (pure): groups, repositories, directories,
//! inclusion check boxes and what a commit takes. Mirrors OpenIDEA's `changes.ts`.

use std::collections::HashMap;

/// One line of `git status --porcelain`: `path` is relative to repository `repo`.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub repo: usize,
    pub path: String,
    pub x: char,
    pub y: char,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Modified,
    Added,
    Deleted,
    Untracked,
    Conflicted,
    Renamed,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Modified => "Modified",
            Kind::Added => "Added",
            Kind::Deleted => "Deleted",
            Kind::Untracked => "Unversioned",
            Kind::Conflicted => "Merge conflict",
            Kind::Renamed => "Renamed",
        }
    }
}

impl Change {
    /// The change as the tree colours it (OpenIDEA's `effectiveKind`).
    pub fn kind(&self) -> Option<Kind> {
        let (x, y) = (self.x, self.y);
        if x == 'U' || y == 'U' || (x == 'A' && y == 'A') || (x == 'D' && y == 'D') {
            return Some(Kind::Conflicted);
        }
        if x == '?' {
            return Some(Kind::Untracked);
        }
        if x == '!' {
            return None;
        }
        if x == 'A' {
            return if y == 'D' { None } else { Some(Kind::Added) };
        }
        if x == 'D' || y == 'D' {
            return Some(Kind::Deleted);
        }
        if x == 'R' {
            return Some(Kind::Renamed);
        }
        if x != ' ' || y != ' ' { Some(Kind::Modified) } else { None }
    }
    pub fn group(&self) -> Option<Group> {
        match self.kind()? {
            Kind::Conflicted => Some(Group::Conflicts),
            Kind::Untracked => Some(Group::Unversioned),
            _ => Some(Group::Changes),
        }
    }
    /// Partially staged: the commit takes the staged part by default (not for a new file).
    pub fn commits_staged_part(&self) -> bool {
        self.x != ' ' && self.y != ' ' && self.x != '?' && self.x != 'A' && self.kind() != Some(Kind::Conflicted)
    }
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
    pub fn dir(&self) -> &str {
        self.path.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
    }
    /// Identity across refreshes.
    pub fn id(&self) -> String {
        format!("{}:{}", self.repo, self.path)
    }
}

/// Inclusion in the next commit: `All` takes the working-tree file, `Staged` only what is staged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    All,
    None,
    Staged,
}

pub fn initial_check(c: &Change) -> Check {
    // Unversioned files and unresolved conflicts are opt-in, as in IDEA.
    if c.group() != Some(Group::Changes) {
        return Check::None;
    }
    if c.commits_staged_part() { Check::Staged } else { Check::All }
}

pub fn check_of(c: &Change, checks: &HashMap<String, Check>) -> Check {
    checks.get(&c.id()).copied().unwrap_or_else(|| initial_check(c))
}

/// Check box of a set of files: (checked, indeterminate).
pub fn aggregate(files: &[usize], changes: &[Change], checks: &HashMap<String, Check>) -> (bool, bool) {
    let mut on = 0;
    let mut partial = false;
    for &i in files {
        let c = check_of(&changes[i], checks);
        if c != Check::None {
            on += 1;
        }
        partial |= c == Check::Staged;
    }
    (on > 0 && on == files.len() && !partial, (on > 0 && on < files.len()) || partial)
}

/// Clicking a check box: a single file flips; a group turns all on, or all off when all are on.
pub fn toggle(files: &[usize], changes: &[Change], checks: &mut HashMap<String, Check>) {
    if files.len() == 1 {
        let c = &changes[files[0]];
        let next = if check_of(c, checks) == Check::None { Check::All } else { Check::None };
        checks.insert(c.id(), next);
        return;
    }
    let (all, partial) = aggregate(files, changes, checks);
    let target = if all && !partial { Check::None } else { Check::All };
    for &i in files {
        checks.insert(changes[i].id(), target);
    }
}

/// The changes a commit takes, with how.
pub fn included(changes: &[Change], checks: &HashMap<String, Check>) -> Vec<(usize, Check)> {
    changes.iter().enumerate().filter_map(|(i, c)| Some((i, check_of(c, checks))).filter(|(_, k)| *k != Check::None)).collect()
}

/// IDEA's commit legend: "1+2 added", "3 modified", "1 deleted".
pub fn legend(changes: &[Change], included: &[(usize, Check)]) -> Vec<(Kind, String)> {
    let (mut created, mut unversioned, mut modified, mut deleted) = (0, 0, 0, 0);
    for &(i, _) in included {
        match changes[i].kind() {
            Some(Kind::Untracked) => unversioned += 1,
            Some(Kind::Added) => created += 1,
            Some(Kind::Deleted) => deleted += 1,
            _ => modified += 1,
        }
    }
    let mut out = Vec::new();
    if created + unversioned > 0 {
        let n = if created > 0 && unversioned > 0 { format!("{created}+{unversioned}") } else { (created + unversioned).to_string() };
        out.push((Kind::Added, format!("{n} added")));
    }
    if modified > 0 {
        out.push((Kind::Modified, format!("{modified} modified")));
    }
    if deleted > 0 {
        out.push((Kind::Deleted, format!("{deleted} deleted")));
    }
    out
}

pub fn file_count(n: usize) -> String {
    if n == 1 { "1 file".into() } else { format!("{n} files") }
}

// --------------------------------------------------------------------- tree

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Conflicts,
    Changes,
    Unversioned,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Group::Conflicts => "Merge Conflicts",
            Group::Changes => "Changes",
            Group::Unversioned => "Unversioned Files",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum NodeKind {
    Group(Group),
    Repo(usize),
    Dir,
    File(usize),
}

#[derive(Clone, Debug)]
pub struct Node {
    pub key: String,
    pub kind: NodeKind,
    pub label: String,
    /// Changes below the node (the file itself for a file node).
    pub files: Vec<usize>,
    pub children: Vec<usize>,
    /// Flat mode: a file's folder; a repository's branch.
    pub detail: String,
}

#[derive(Clone, Debug, Default)]
pub struct RepoInfo {
    /// Path relative to the project, or the folder name of a repository that is not below it.
    pub label: String,
    /// Path relative to the project of a repository below it ("" for the project's own).
    pub prefix: String,
    pub branch: String,
}

#[derive(Default, Debug)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub roots: Vec<usize>,
}

#[derive(Default)]
struct Trie {
    dirs: Vec<(String, Trie)>,
    files: Vec<usize>,
}

impl Trie {
    fn all(&self, out: &mut Vec<usize>) {
        out.extend(&self.files);
        for (_, t) in &self.dirs {
            t.all(out);
        }
    }
}

fn lower_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b))
}

impl Tree {
    fn push(&mut self, n: Node) -> usize {
        self.nodes.push(n);
        self.nodes.len() - 1
    }

    /// `paths[i]` is the path shown for change `i` under this level (repository- or project-relative).
    fn children(&mut self, files: &[usize], changes: &[Change], paths: &dyn Fn(usize) -> String, by_dir: bool, scope: &str) -> Vec<usize> {
        if !by_dir {
            let mut sorted = files.to_vec();
            sorted.sort_by(|&a, &b| lower_cmp(changes[a].name(), changes[b].name()).then_with(|| paths(a).cmp(&paths(b))));
            return sorted
                .into_iter()
                .map(|i| {
                    let p = paths(i);
                    let detail = p.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
                    self.file_node(i, changes, scope, detail)
                })
                .collect();
        }
        let mut trie = Trie::default();
        for &i in files {
            let p = paths(i);
            let mut parts: Vec<&str> = p.split('/').collect();
            parts.pop();
            let mut t = &mut trie;
            for part in parts {
                let pos = match t.dirs.iter().position(|(n, _)| n == part) {
                    Some(k) => k,
                    None => {
                        t.dirs.push((part.to_string(), Trie::default()));
                        t.dirs.len() - 1
                    }
                };
                t = &mut t.dirs[pos].1;
            }
            t.files.push(i);
        }
        self.dir_nodes(trie, "", changes, scope)
    }

    fn file_node(&mut self, i: usize, changes: &[Change], scope: &str, detail: String) -> usize {
        let c = &changes[i];
        self.push(Node { key: format!("{scope}:{}", c.id()), kind: NodeKind::File(i), label: c.name().to_string(), files: vec![i], children: vec![], detail })
    }

    fn dir_nodes(&mut self, mut trie: Trie, prefix: &str, changes: &[Change], scope: &str) -> Vec<usize> {
        let mut out = Vec::new();
        trie.dirs.sort_by(|a, b| lower_cmp(&a.0, &b.0));
        for (name, sub) in trie.dirs {
            // Compact chains of folders that only hold one folder ("src/main/kotlin").
            let mut label = name.clone();
            let mut rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            let mut node = sub;
            while node.files.is_empty() && node.dirs.len() == 1 {
                let (n, s) = node.dirs.pop().unwrap();
                label = format!("{label}/{n}");
                rel = format!("{rel}/{n}");
                node = s;
            }
            let mut files = Vec::new();
            node.all(&mut files);
            let children = self.dir_nodes(node, &rel, changes, scope);
            out.push(self.push(Node { key: format!("{scope}:dir:{rel}"), kind: NodeKind::Dir, label, files, children, detail: String::new() }));
        }
        trie.files.sort_by(|&a, &b| lower_cmp(changes[a].name(), changes[b].name()));
        for i in trie.files {
            out.push(self.file_node(i, changes, scope, String::new()));
        }
        out
    }

    /// Merge Conflicts / Changes / Unversioned Files, each grouped by repository when there are
    /// several (`by_repo`), then by folder (`by_dir`) or flat with the folder after the name.
    pub fn build(changes: &[Change], repos: &[RepoInfo], by_dir: bool, by_repo: bool, unversioned_separately: bool) -> Tree {
        let mut t = Tree::default();
        let mut groups: Vec<(Group, Vec<usize>)> = vec![(Group::Conflicts, vec![]), (Group::Changes, vec![]), (Group::Unversioned, vec![])];
        for (i, c) in changes.iter().enumerate() {
            let Some(mut g) = c.group() else { continue };
            if g == Group::Unversioned && !unversioned_separately {
                g = Group::Changes;
            }
            groups.iter_mut().find(|(k, _)| *k == g).unwrap().1.push(i);
        }
        let project_path = |i: usize| {
            let c = &changes[i];
            match repos.get(c.repo).map(|r| r.prefix.as_str()).filter(|l| !l.is_empty()) {
                Some(l) => format!("{l}/{}", c.path),
                _ => c.path.clone(),
            }
        };
        for (g, files) in groups {
            if files.is_empty() {
                continue;
            }
            let scope = format!("{g:?}");
            let children = if by_repo && repos.len() > 1 {
                let mut out = Vec::new();
                for (r, info) in repos.iter().enumerate() {
                    let own: Vec<usize> = files.iter().copied().filter(|&i| changes[i].repo == r).collect();
                    if own.is_empty() {
                        continue;
                    }
                    let rscope = format!("{scope}@{r}");
                    let kids = t.children(&own, changes, &|i| changes[i].path.clone(), by_dir, &rscope);
                    out.push(t.push(Node { key: format!("{scope}:repo:{r}"), kind: NodeKind::Repo(r), label: info.label.clone(), files: own, children: kids, detail: info.branch.clone() }));
                }
                out
            } else {
                t.children(&files, changes, &project_path, by_dir, &scope)
            };
            let root = t.push(Node { key: format!("group:{scope}"), kind: NodeKind::Group(g), label: g.label().into(), files, children, detail: String::new() });
            t.roots.push(root);
        }
        t
    }

    /// Visible rows `(node, depth)` with the collapsed keys folded.
    pub fn rows(&self, collapsed: &std::collections::HashSet<String>) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        fn walk(t: &Tree, n: usize, depth: usize, collapsed: &std::collections::HashSet<String>, out: &mut Vec<(usize, usize)>) {
            out.push((n, depth));
            if !collapsed.contains(&t.nodes[n].key) {
                for &c in &t.nodes[n].children {
                    walk(t, c, depth + 1, collapsed, out);
                }
            }
        }
        for &r in &self.roots {
            walk(self, r, 0, collapsed, &mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn ch(repo: usize, path: &str, xy: &str) -> Change {
        let mut c = xy.chars();
        Change { repo, path: path.into(), x: c.next().unwrap(), y: c.next().unwrap() }
    }

    fn labels(t: &Tree, rows: &[(usize, usize)]) -> Vec<String> {
        rows.iter().map(|&(n, d)| format!("{}{}", "  ".repeat(d), t.nodes[n].label)).collect()
    }

    #[test]
    fn groups_and_compacts_directories() {
        let changes = vec![ch(0, "src/main/kotlin/A.kt", " M"), ch(0, "src/main/kotlin/B.kt", "A "), ch(0, "README.md", " D"), ch(0, "new.txt", "??"), ch(0, "conf.py", "UU")];
        let t = Tree::build(&changes, &[RepoInfo::default()], true, true, true);
        let rows = t.rows(&HashSet::new());
        assert_eq!(
            labels(&t, &rows),
            vec!["Merge Conflicts", "  conf.py", "Changes", "  src/main/kotlin", "    A.kt", "    B.kt", "  README.md", "Unversioned Files", "  new.txt"]
        );
        let changes_root = t.roots[1];
        assert_eq!(t.nodes[changes_root].files.len(), 3);
    }

    #[test]
    fn flat_mode_shows_folder_and_unversioned_can_join_changes() {
        let changes = vec![ch(0, "b/x.py", " M"), ch(0, "a/y.py", "??")];
        let t = Tree::build(&changes, &[RepoInfo::default()], false, true, false);
        let rows = t.rows(&HashSet::new());
        assert_eq!(labels(&t, &rows), vec!["Changes", "  x.py", "  y.py"]);
        assert_eq!(t.nodes[rows[1].0].detail, "b");
    }

    #[test]
    fn repositories_get_their_own_node_with_branch() {
        let repos = vec![
            RepoInfo { label: "proj".into(), prefix: String::new(), branch: "main".into() },
            RepoInfo { label: "odoo15/odoo".into(), prefix: "odoo15/odoo".into(), branch: "15.0".into() },
        ];
        let changes = vec![ch(1, "requirements.txt", " M"), ch(0, "a.txt", " M")];
        let t = Tree::build(&changes, &repos, true, true, true);
        let rows = t.rows(&HashSet::new());
        assert_eq!(labels(&t, &rows), vec!["Changes", "  proj", "    a.txt", "  odoo15/odoo", "    requirements.txt"]);
        assert_eq!(t.nodes[rows[3].0].detail, "15.0");
        // Collapsing a repository hides its files.
        let collapsed: HashSet<String> = [t.nodes[rows[3].0].key.clone()].into();
        assert_eq!(t.rows(&collapsed).len(), 4);
        // Without grouping by repository, the nested repository's files sit under its folder.
        let t = Tree::build(&changes, &repos, true, false, true);
        assert_eq!(labels(&t, &t.rows(&HashSet::new())), vec!["Changes", "  odoo15/odoo", "    requirements.txt", "  a.txt"]);
    }

    #[test]
    fn check_boxes_propagate_and_default_like_idea() {
        let changes = vec![ch(0, "d/a", " M"), ch(0, "d/b", "MM"), ch(0, "c", "??")];
        let mut checks = HashMap::new();
        assert_eq!(check_of(&changes[0], &checks), Check::All);
        assert_eq!(check_of(&changes[1], &checks), Check::Staged);
        assert_eq!(check_of(&changes[2], &checks), Check::None);
        // A partially staged file makes its folder indeterminate.
        assert_eq!(aggregate(&[0, 1], &changes, &checks), (false, true));
        // Toggling the folder includes everything, then excludes everything.
        toggle(&[0, 1], &changes, &mut checks);
        assert_eq!(aggregate(&[0, 1], &changes, &checks), (true, false));
        toggle(&[0, 1], &changes, &mut checks);
        assert_eq!(aggregate(&[0, 1], &changes, &checks), (false, false));
        // One file back in: the parent is indeterminate.
        toggle(&[0], &changes, &mut checks);
        assert_eq!(aggregate(&[0, 1], &changes, &checks), (false, true));
        toggle(&[2], &changes, &mut checks);
        let inc = included(&changes, &checks);
        assert_eq!(inc, vec![(0, Check::All), (2, Check::All)]);
        assert_eq!(legend(&changes, &inc), vec![(Kind::Added, "1 added".to_string()), (Kind::Modified, "1 modified".to_string())]);
    }

    #[test]
    fn kinds() {
        assert_eq!(ch(0, "a", "AM").kind(), Some(Kind::Added));
        assert_eq!(ch(0, "a", "AD").kind(), None);
        assert_eq!(ch(0, "a", "D ").kind(), Some(Kind::Deleted));
        assert_eq!(ch(0, "a", "UU").kind(), Some(Kind::Conflicted));
        assert!(!ch(0, "a", "AM").commits_staged_part());
        assert!(ch(0, "a", "MM").commits_staged_part());
    }
}
