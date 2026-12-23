//! The explorer: folders read one by one, which of them are open, and the rows they make.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::order::natural;

/// Folders opened by themselves below one with a single folder in it.
const CHAIN: usize = 16;

/// A file or folder of a listing or a search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// From the top folder, with `/`.
    pub path: String,
    pub folder: bool,
    pub ignored: bool,
}

/// A row, with the rows under it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Item {
    /// The path. For folders drawn as one row, that of the last.
    pub path: String,
    /// The name, or the names of folders drawn as one row: `a/b/c`.
    pub label: String,
    pub folder: bool,
    pub children: Vec<Item>,
}

/// What a row says besides its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Row {
    pub folder: bool,
    pub ignored: bool,
    /// The folder is being read.
    pub loading: bool,
    /// The file, or a file in the folder, differs from the last commit.
    pub changed: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum Listing {
    Reading,
    Known,
    Failed(String),
}

#[derive(Debug, Clone)]
struct Folder {
    /// Kept while it is read again, so that a refresh does not blink.
    entries: Vec<Entry>,
    listing: Listing,
    truncated: bool,
}

#[derive(Debug, Clone, Default)]
struct Found {
    entries: Vec<Entry>,
    truncated: bool,
}

/// The state of one explorer.
#[derive(Debug, Default)]
pub struct Tree {
    folders: HashMap<String, Folder>,
    open: BTreeSet<String>,
    /// The hits of a search, which replace the folders on screen.
    found: Option<Found>,
    /// Folders closed while a search is on screen.
    shut: HashSet<String>,
    changed: HashSet<String>,
}

fn parent(path: &str) -> Option<&str> {
    if path.is_empty() {
        return None;
    }
    Some(path.rsplit_once('/').map_or("", |(parent, _)| parent))
}

fn name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

/// The folders above a path, the nearest first, without the top.
fn above(path: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(parent(path), |at| parent(at)).filter(|at| !at.is_empty())
}

fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| {
        b.folder
            .cmp(&a.folder)
            .then_with(|| natural(name(&a.path), name(&b.path)))
    });
}

impl Tree {
    /// A tree whose top folder has to be read first, with the folders that were open last time.
    #[must_use]
    pub fn new(open: impl IntoIterator<Item = String>) -> Self {
        Self {
            open: open.into_iter().filter(|path| !path.is_empty()).collect(),
            ..Self::default()
        }
    }

    /// The open folders, to remember them.
    pub fn open_folders(&self) -> impl Iterator<Item = &str> {
        self.open.iter().map(String::as_str)
    }

    /// Whether a folder's entries are on screen: it and every folder above it are open.
    fn visible(&self, folder: &str) -> bool {
        folder.is_empty()
            || (self.open.contains(folder) && above(folder).all(|at| self.open.contains(at)))
    }

    /// Folders to read now: open ones on screen that were never read. Each is given once.
    pub fn wanted(&mut self) -> Vec<String> {
        let mut wanted: Vec<String> = std::iter::once("")
            .chain(self.open.iter().map(String::as_str))
            .filter(|path| !self.folders.contains_key(*path) && self.visible(path))
            .map(str::to_owned)
            .collect();
        wanted.sort_by_key(|path| path.matches('/').count());
        for path in &wanted {
            self.reading(path);
        }
        wanted
    }

    /// Every folder on screen, and those that failed, to read them again.
    pub fn refresh(&mut self) -> Vec<String> {
        let again: Vec<String> = self
            .folders
            .iter()
            .filter(|(path, folder)| {
                self.visible(path) || matches!(folder.listing, Listing::Failed(_))
            })
            .map(|(path, _)| path.clone())
            .collect();
        // One that is closed is read when it opens the next time.
        self.folders.retain(|path, _| again.contains(path));
        for path in &again {
            self.reading(path);
        }
        again
    }

    fn reading(&mut self, path: &str) {
        self.folders
            .entry(path.to_owned())
            .and_modify(|folder| folder.listing = Listing::Reading)
            .or_insert(Folder {
                entries: Vec::new(),
                listing: Listing::Reading,
                truncated: false,
            });
    }

    /// Takes the answer for a folder. A folder that holds nothing but one folder opens it too.
    pub fn listed(&mut self, path: &str, answer: Result<(Vec<Entry>, bool), String>) {
        // Closed and forgotten since.
        let Some(folder) = self.folders.get_mut(path) else {
            return;
        };
        match answer {
            Err(error) => folder.listing = Listing::Failed(error),
            Ok((mut entries, truncated)) => {
                sort(&mut entries);
                *folder = Folder {
                    entries,
                    listing: Listing::Known,
                    truncated,
                };
                let gone: Vec<String> = self
                    .folders
                    .keys()
                    .filter(|known| parent(known) == Some(path) && !known.is_empty())
                    .filter(|known| !self.holds(path, known))
                    .cloned()
                    .collect();
                for folder in gone {
                    self.forget(&folder);
                }
                self.follow(path);
            }
        }
    }

    fn holds(&self, folder: &str, path: &str) -> bool {
        self.folders.get(folder).is_some_and(|folder| {
            folder
                .entries
                .iter()
                .any(|entry| entry.folder && entry.path == path)
        })
    }

    fn forget(&mut self, path: &str) {
        let under = format!("{path}/");
        self.folders
            .retain(|known, _| known != path && !known.starts_with(&under));
        self.open
            .retain(|known| known != path && !known.starts_with(&under));
    }

    /// The only entry of a known folder, when that is a folder which is not ignored.
    fn only_folder(&self, path: &str) -> Option<&Entry> {
        match self.folders.get(path)?.entries.as_slice() {
            [only] if only.folder && !only.ignored => Some(only),
            _ => None,
        }
    }

    /// Opens the chain of single folders under a folder that was just read.
    fn follow(&mut self, path: &str) {
        if path.is_empty() || !self.open.contains(path) {
            return;
        }
        let mut chain = 1;
        let mut at = path.to_owned();
        while chain < CHAIN
            && let Some(next) = self.only_folder(&at).map(|entry| entry.path.clone())
        {
            self.open.insert(next.clone());
            at = next;
            chain += 1;
        }
    }

    /// Opens or closes a folder.
    pub fn set_open(&mut self, path: &str, open: bool) {
        if self.found.is_some() {
            if open {
                self.shut.remove(path);
            } else {
                self.shut.insert(path.to_owned());
            }
            return;
        }
        if open {
            self.open.insert(path.to_owned());
            self.follow(path);
        } else {
            self.open.remove(path);
        }
    }

    /// Opens every folder that is known and not ignored; those under them follow as they are read.
    pub fn open_all(&mut self) {
        self.shut.clear();
        let all: Vec<String> = self
            .folders
            .values()
            .flat_map(|folder| &folder.entries)
            .filter(|entry| entry.folder && !entry.ignored)
            .map(|entry| entry.path.clone())
            .collect();
        self.open.extend(all);
    }

    pub fn close_all(&mut self) {
        if let Some(found) = &self.found {
            let folders = found.entries.iter().flat_map(|entry| above(&entry.path));
            self.shut.extend(folders.map(str::to_owned));
        } else {
            self.open.clear();
        }
    }

    /// Whether a folder on screen is still closed, for the button that opens or closes all.
    #[must_use]
    pub fn some_closed(&self) -> bool {
        if self.found.is_some() {
            return !self.shut.is_empty();
        }
        self.folders
            .iter()
            .filter(|(path, _)| self.visible(path))
            .flat_map(|(_, folder)| &folder.entries)
            .any(|entry| entry.folder && !entry.ignored && !self.open.contains(&entry.path))
    }

    /// Opens the folders above a path, so that its row shows.
    pub fn reveal(&mut self, path: &str) {
        let folders: Vec<String> = above(path).map(str::to_owned).collect();
        self.open.extend(folders);
    }

    /// Shows the hits of a search in place of the folders; `None` goes back to them.
    pub fn show_found(&mut self, found: Option<(Vec<Entry>, bool)>) {
        self.shut.clear();
        self.found = found.map(|(entries, truncated)| Found { entries, truncated });
    }

    /// The files that differ from the last commit. True when that changes a row.
    pub fn set_changed(&mut self, files: impl IntoIterator<Item = String>) -> bool {
        let mut changed = HashSet::new();
        for file in files {
            changed.extend(above(&file).map(str::to_owned));
            changed.insert(file);
        }
        let differs = changed != self.changed;
        self.changed = changed;
        differs
    }

    /// The failure of the top folder, or that some of the entries are missing.
    #[must_use]
    pub fn problem(&self) -> Option<&str> {
        match &self.folders.get("")?.listing {
            Listing::Failed(error) => Some(error),
            _ => None,
        }
    }

    /// The top folder was never read yet.
    #[must_use]
    pub fn loading(&self) -> bool {
        self.folders
            .get("")
            .is_none_or(|top| top.listing == Listing::Reading && top.entries.is_empty())
    }

    /// Folders are being read.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.folders
            .values()
            .any(|folder| folder.listing == Listing::Reading)
    }

    /// The answer on screen is not everything there is.
    #[must_use]
    pub fn truncated(&self) -> bool {
        match &self.found {
            Some(found) => found.truncated,
            None => self
                .folders
                .iter()
                .any(|(path, folder)| folder.truncated && self.visible(path)),
        }
    }

    /// The rows on screen, those of closed folders left out.
    #[must_use]
    pub fn items(&self) -> Vec<Item> {
        match &self.found {
            Some(found) => found_items(&found.entries),
            None => self.items_of(""),
        }
    }

    fn items_of(&self, path: &str) -> Vec<Item> {
        let Some(folder) = self.folders.get(path) else {
            return Vec::new();
        };
        folder
            .entries
            .iter()
            .map(|entry| self.item(entry))
            .collect()
    }

    fn item(&self, entry: &Entry) -> Item {
        let mut path = entry.path.as_str();
        let mut label = name(path).to_owned();
        if entry.folder {
            while let Some(only) = self.only_folder(path) {
                path = &only.path;
                label.push('/');
                label.push_str(name(path));
            }
        }
        Item {
            path: path.to_owned(),
            label,
            folder: entry.folder,
            children: if entry.folder && self.open.contains(path) {
                self.items_of(path)
            } else {
                Vec::new()
            },
        }
    }

    /// The paths of the open rows, as `items` names them.
    #[must_use]
    pub fn open_rows(&self) -> Vec<String> {
        fn add(items: &[Item], open: &dyn Fn(&str) -> bool, to: &mut Vec<String>) {
            for item in items.iter().filter(|item| item.folder) {
                if open(&item.path) {
                    to.push(item.path.clone());
                    add(&item.children, open, to);
                }
            }
        }
        let mut rows = Vec::new();
        if self.found.is_some() {
            add(&self.items(), &|path| !self.shut.contains(path), &mut rows);
        } else {
            add(&self.items(), &|path| self.open.contains(path), &mut rows);
        }
        rows
    }

    /// The path of the row that shows `path`: a folder drawn in one row with others has theirs.
    #[must_use]
    pub fn row_of(&self, path: &str) -> String {
        let mut at = path;
        if self.found.is_none() {
            while let Some(only) = self.only_folder(at) {
                at = &only.path;
            }
        }
        at.to_owned()
    }

    /// What a row says.
    #[must_use]
    pub fn row(&self, path: &str) -> Row {
        let changed = self.changed.contains(path);
        if let Some(found) = &self.found {
            let hit = found.entries.iter().find(|entry| entry.path == path);
            return Row {
                folder: hit.is_none_or(|entry| entry.folder),
                ignored: hit.is_some_and(|entry| entry.ignored),
                loading: false,
                changed,
            };
        }
        let entry = parent(path)
            .and_then(|folder| self.folders.get(folder))
            .and_then(|folder| folder.entries.iter().find(|entry| entry.path == path));
        Row {
            folder: entry.is_some_and(|entry| entry.folder),
            ignored: entry.is_some_and(|entry| entry.ignored),
            loading: self.folders.get(path).is_some_and(|folder| {
                folder.listing == Listing::Reading && folder.entries.is_empty()
            }),
            changed,
        }
    }

    /// The failure of a folder that is open.
    #[must_use]
    pub fn failure(&self, path: &str) -> Option<&str> {
        match &self.folders.get(path)?.listing {
            Listing::Failed(error) => Some(error),
            _ => None,
        }
    }
}

/// Files as a tree, folders that hold nothing but one folder drawn as one row with it.
#[must_use]
pub fn of_files<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<Item> {
    fn join(mut item: Item) -> Item {
        while let [only] = item.children.as_mut_slice()
            && only.folder
        {
            let only = std::mem::take(only);
            item = Item {
                label: format!("{}/{}", item.label, only.label),
                ..only
            };
        }
        item.children = item.children.into_iter().map(join).collect();
        item
    }
    let entries: Vec<Entry> = paths
        .into_iter()
        .map(|path| Entry {
            path: path.to_owned(),
            folder: false,
            ignored: false,
        })
        .collect();
    found_items(&entries).into_iter().map(join).collect()
}

/// The hits as a tree: every folder above a hit has a row.
fn found_items(entries: &[Entry]) -> Vec<Item> {
    #[derive(Default)]
    struct Node {
        /// It is a hit itself, or something under it is.
        folder: bool,
        children: Vec<(String, Node)>,
    }
    fn place(node: &mut Node, rest: &str, folder: bool) {
        let (head, tail) = match rest.split_once('/') {
            Some((head, tail)) => (head, Some(tail)),
            None => (rest, None),
        };
        let at = node
            .children
            .iter()
            .position(|(name, _)| name == head)
            .unwrap_or_else(|| {
                node.children.push((head.to_owned(), Node::default()));
                node.children.len() - 1
            });
        let child = &mut node.children[at].1;
        child.folder |= folder || tail.is_some();
        if let Some(tail) = tail {
            place(child, tail, folder);
        }
    }
    fn items(node: Node, above: &str) -> Vec<Item> {
        let mut children = node.children;
        children.sort_by(|(a, x), (b, y)| y.folder.cmp(&x.folder).then_with(|| natural(a, b)));
        children
            .into_iter()
            .map(|(label, node)| {
                let path = if above.is_empty() {
                    label.clone()
                } else {
                    format!("{above}/{label}")
                };
                Item {
                    folder: node.folder,
                    children: items(node, &path),
                    label,
                    path,
                }
            })
            .collect()
    }
    let mut top = Node::default();
    for entry in entries {
        place(&mut top, &entry.path, entry.folder);
    }
    items(top, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str) -> Entry {
        let folder = path.ends_with('/');
        Entry {
            path: path.trim_end_matches('/').to_owned(),
            folder,
            ignored: path.contains("node_modules") || path.contains("target"),
        }
    }

    fn list(tree: &mut Tree, folder: &str, paths: &[&str]) {
        tree.listed(
            folder,
            Ok((paths.iter().map(|path| entry(path)).collect(), false)),
        );
    }

    /// The rows as text: two spaces per level, `+` before a closed folder, `-` before an open one.
    fn shown(tree: &Tree) -> Vec<String> {
        fn add(items: &[Item], depth: usize, open: &[String], to: &mut Vec<String>) {
            for item in items {
                let sign = match (item.folder, open.contains(&item.path)) {
                    (false, _) => " ",
                    (true, true) => "-",
                    (true, false) => "+",
                };
                to.push(format!("{}{sign}{}", "  ".repeat(depth), item.label));
                add(&item.children, depth + 1, open, to);
            }
        }
        let mut rows = Vec::new();
        add(&tree.items(), 0, &tree.open_rows(), &mut rows);
        rows
    }

    #[test]
    fn folders_come_first_and_are_read_when_they_open() {
        let mut tree = Tree::new([]);
        assert!(tree.loading());
        assert_eq!(tree.wanted(), [""]);
        assert!(tree.wanted().is_empty());
        list(
            &mut tree,
            "",
            &["b.txt", "src/", "a10.txt", "a2.txt", "node_modules/"],
        );
        assert_eq!(
            shown(&tree),
            ["+node_modules", "+src", " a2.txt", " a10.txt", " b.txt"]
        );
        assert!(tree.row("node_modules").ignored);

        tree.set_open("src", true);
        assert_eq!(tree.wanted(), ["src"]);
        assert!(tree.row("src").loading);
        list(&mut tree, "src", &["src/main.rs", "src/lib/"]);
        assert_eq!(shown(&tree)[1..4], ["-src", "  +lib", "   main.rs"]);
    }

    #[test]
    fn a_chain_of_single_folders_is_one_row() {
        let mut tree = Tree::new([]);
        tree.wanted();
        list(&mut tree, "", &["java/"]);
        tree.set_open("java", true);
        assert_eq!(tree.wanted(), ["java"]);
        list(&mut tree, "java", &["java/com/"]);
        assert_eq!(tree.wanted(), ["java/com"]);
        list(&mut tree, "java/com", &["java/com/app/"]);
        assert_eq!(tree.wanted(), ["java/com/app"]);
        list(
            &mut tree,
            "java/com/app",
            &["java/com/app/A.java", "java/com/app/B.java"],
        );
        assert_eq!(shown(&tree), ["-java/com/app", "   A.java", "   B.java"]);
        assert_eq!(tree.row_of("java"), "java/com/app");

        tree.set_open("java/com/app", false);
        assert_eq!(shown(&tree), ["+java/com/app"]);
        tree.set_open("java/com/app", true);
        assert_eq!(shown(&tree).len(), 3);
        assert!(tree.wanted().is_empty());
    }

    #[test]
    fn an_ignored_folder_is_not_opened_by_a_chain_or_by_open_all() {
        let mut tree = Tree::new([]);
        tree.wanted();
        list(&mut tree, "", &["rust/", "docs/"]);
        tree.set_open("rust", true);
        tree.wanted();
        list(&mut tree, "rust", &["rust/target/"]);
        assert_eq!(shown(&tree), ["+docs", "-rust", "  +target"]);
        assert!(tree.some_closed());
        tree.open_all();
        assert_eq!(tree.wanted(), ["docs"]);
        assert!(!tree.some_closed());
        tree.close_all();
        assert_eq!(shown(&tree), ["+docs", "+rust"]);
    }

    #[test]
    fn a_refresh_keeps_the_rows_and_drops_what_is_gone() {
        let mut tree = Tree::new(["src".to_owned(), "src/old".to_owned()]);
        assert_eq!(tree.wanted(), ["", "src", "src/old"]);
        list(&mut tree, "", &["src/", "x"]);
        list(&mut tree, "src", &["src/old/", "src/a"]);
        list(&mut tree, "src/old", &["src/old/z", "src/old/y"]);
        let before = shown(&tree);
        let mut again = tree.refresh();
        again.sort();
        assert_eq!(again, ["", "src", "src/old"]);
        assert!(tree.busy() && !tree.loading());
        assert_eq!(shown(&tree), before);
        list(&mut tree, "src", &["src/a", "src/b"]);
        list(&mut tree, "", &["src/", "x"]);
        assert_eq!(shown(&tree), ["-src", "   a", "   b", " x"]);
        assert_eq!(tree.open_folders().collect::<Vec<_>>(), ["src"]);
    }

    #[test]
    fn a_failed_folder_says_so_and_is_read_again() {
        let mut tree = Tree::new([]);
        tree.wanted();
        tree.listed("", Err("No access.".to_owned()));
        assert_eq!(tree.problem(), Some("No access."));
        assert_eq!(tree.refresh(), [""]);
        assert_eq!(tree.problem(), None);
    }

    #[test]
    fn the_file_on_screen_is_found_in_the_tree() {
        let mut tree = Tree::new([]);
        tree.wanted();
        list(&mut tree, "", &["src/"]);
        tree.reveal("src/deep/file.rs");
        assert_eq!(tree.wanted(), ["src", "src/deep"]);
        list(&mut tree, "src", &["src/deep/", "src/x"]);
        list(&mut tree, "src/deep", &["src/deep/file.rs"]);
        assert_eq!(shown(&tree), ["-src", "  -deep", "     file.rs", "   x"]);
    }

    #[test]
    fn a_search_shows_the_hits_under_their_folders() {
        let mut tree = Tree::new([]);
        tree.wanted();
        list(&mut tree, "", &["src/"]);
        tree.show_found(Some((
            vec![
                entry("src/ui/button.tsx"),
                entry("src/button/"),
                entry("button.md"),
            ],
            true,
        )));
        assert_eq!(
            shown(&tree),
            [
                "-src",
                "  -button",
                "  -ui",
                "     button.tsx",
                " button.md"
            ]
        );
        assert!(tree.truncated());
        tree.set_open("src/ui", false);
        assert_eq!(tree.open_rows(), ["src", "src/button"]);
        tree.show_found(None);
        assert_eq!(shown(&tree), ["+src"]);
    }

    #[test]
    fn a_change_marks_the_folders_above_it() {
        let mut tree = Tree::new([]);
        tree.wanted();
        list(&mut tree, "", &["src/", "x"]);
        assert!(tree.set_changed(["src/a/b.rs".to_owned()]));
        assert!(!tree.set_changed(["src/a/b.rs".to_owned()]));
        assert!(tree.row("src").changed && tree.row("src/a").changed);
        assert!(!tree.row("x").changed);
    }

    #[test]
    fn files_make_a_tree_with_joined_folders() {
        let tree = of_files(["src/ui/deep/b.ts", "a.md", "src/ui/deep/a.ts"]);
        let labels: Vec<_> = tree.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(labels, ["src/ui/deep", "a.md"]);
        assert_eq!(tree[0].path, "src/ui/deep");
        assert_eq!(tree[0].children[0].path, "src/ui/deep/a.ts");
    }
}
