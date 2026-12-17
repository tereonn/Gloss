//! The files of the project as a tree of directories, with what gloss follows of each and what
//! the history keeps of it.
//!
//! Hides how the tree is kept and how the numbers of a directory are put together from its files.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::Path;

use crate::deps::storage::Kept;
use crate::path::RelPath;
use crate::rules::Rules;

/// Is the root of the project in the nodes; it is open and no row shows it.
const ROOT: usize = 0;

/// Is a file or a directory of the tree.
pub struct Node {
    /// Is the path from the project root.
    pub path: RelPath,
    /// Is the name as a person sees it.
    pub name: String,
    /// Is whether it is a directory.
    pub is_dir: bool,
    /// Is whether the rules leave it out, itself or with a directory above.
    pub ignored: bool,
    /// Is the numbers of the file, or of all files in the directory.
    pub totals: Totals,
    /// Is whether the directory is open: what lies in it has rows.
    pub open: bool,
    /// Is whether the file is in the project now; one the history only remembers is not.
    on_disk: bool,
    /// Is whether the history keeps something of the file.
    kept: bool,
    /// Is the directory it lies in; the root lies in itself.
    parent: usize,
    /// Is what lies in the directory, in the order of the rows.
    children: Vec<usize>,
}

/// Is the numbers of files.
#[derive(Clone, Copy, Default)]
pub struct Totals {
    /// Is how many files there are, on disk or in the history alone.
    pub files: usize,
    /// Is how many of them the rules do not leave out.
    pub followed: usize,
    /// Is how many of them the history keeps something of.
    pub kept: usize,
    /// Is how many bytes their contents take in the history.
    pub bytes: u64,
    /// Is how many dialogs are on them.
    pub dialogs: usize,
}

/// Is the tree. A node is named by its place in `nodes`, which never changes; a directory comes
/// before what lies in it.
pub struct Tree {
    /// Is the nodes, the root first.
    nodes: Vec<Node>,
}

/// Is a row: a node that lies in open directories only.
pub struct Row {
    /// Is the node.
    pub node: usize,
    /// Is how many directories it lies in.
    pub depth: usize,
}

impl Tree {
    /// Returns the tree of `files`, those in the project now, and of what the history keeps,
    /// `kept`, with `rules` applied. Directories come before files, each by name.
    pub fn new(files: Vec<RelPath>, kept: Vec<Kept>, rules: &Rules) -> Tree {
        let mut root = node(RelPath::from_bytes(Vec::new()), true, ROOT);
        root.open = true;
        let mut tree = Tree { nodes: vec![root] };
        let mut dirs = HashMap::new();
        let mut found: HashMap<RelPath, usize> = HashMap::new();

        for path in files {
            let file = tree.add_file(path.clone(), &mut dirs);
            tree.nodes[file].on_disk = true;
            found.insert(path, file);
        }
        for kept in kept {
            let file = match found.get(&kept.path) {
                Some(file) => *file,
                None => tree.add_file(kept.path, &mut dirs),
            };
            let node = &mut tree.nodes[file];
            node.kept = true;
            node.totals.bytes = kept.bytes;
            node.totals.dialogs = kept.dialogs;
        }

        for index in 0..tree.nodes.len() {
            let mut children = std::mem::take(&mut tree.nodes[index].children);
            children.sort_by_cached_key(|child| {
                let child = &tree.nodes[*child];
                (Reverse(child.is_dir), child.name.clone())
            });
            tree.nodes[index].children = children;
        }
        tree.apply(rules);

        tree
    }

    /// Returns the node `index`.
    pub fn node(&self, index: usize) -> &Node {
        &self.nodes[index]
    }

    /// Returns the numbers of all files.
    pub fn totals(&self) -> Totals {
        self.nodes[ROOT].totals
    }

    /// Returns the directory `index` lies in; `None` for what lies in the root.
    pub fn parent(&self, index: usize) -> Option<usize> {
        Some(self.nodes[index].parent).filter(|parent| *parent != ROOT)
    }

    /// Opens the directory `index`, or closes it when not `open`; a file stays as it is.
    pub fn set_open(&mut self, index: usize, open: bool) {
        let node = &mut self.nodes[index];
        node.open = open && node.is_dir;
    }

    /// Returns the rows from the top; a node without files left has none.
    pub fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        // What is still to come, the next one last.
        let mut coming = vec![Row {
            node: ROOT,
            depth: 0,
        }];
        while let Some(row) = coming.pop() {
            let node = &self.nodes[row.node];
            if node.totals.files == 0 {
                continue;
            }
            if node.open {
                let depth = if row.node == ROOT { 0 } else { row.depth + 1 };
                let children = node.children.iter().rev();
                coming.extend(children.map(|child| Row {
                    node: *child,
                    depth,
                }));
            }
            if row.node != ROOT {
                rows.push(row);
            }
        }

        rows
    }

    /// Returns the files in `index`, or itself when it is a file, that the history keeps
    /// something of.
    pub fn kept_in(&self, index: usize) -> Vec<RelPath> {
        self.files_in(index)
            .into_iter()
            .map(|file| &self.nodes[file])
            .filter(|node| node.kept)
            .map(|node| node.path.clone())
            .collect()
    }

    /// Notes that the history keeps nothing of `index` any more. A file that is not on disk
    /// leaves the tree.
    pub fn forget(&mut self, index: usize) {
        for file in self.files_in(index) {
            let node = &mut self.nodes[file];
            node.kept = false;
            node.totals.bytes = 0;
            node.totals.dialogs = 0;
        }
        self.sum_up();
    }

    /// Sets what `rules` leave out, as the walk over the project does: what lies in a directory
    /// that is left out is not looked at.
    pub fn apply(&mut self, rules: &Rules) {
        for index in ROOT + 1..self.nodes.len() {
            let node = &self.nodes[index];
            let ignored = self.nodes[node.parent].ignored
                || rules.ignores(&node.path.to_abs(Path::new("")), node.is_dir);
            self.nodes[index].ignored = ignored;
        }
        self.sum_up();
    }

    /// Returns the files in `index`, or itself when it is a file.
    fn files_in(&self, index: usize) -> Vec<usize> {
        let mut files = Vec::new();
        let mut coming = vec![index];
        while let Some(index) = coming.pop() {
            let node = &self.nodes[index];
            if node.is_dir {
                coming.extend(&node.children);
            } else {
                files.push(index);
            }
        }

        files
    }

    /// Adds the file `path` with the directories it lies in and returns it; `dirs` is the
    /// directories added before, by path.
    fn add_file(&mut self, path: RelPath, dirs: &mut HashMap<RelPath, usize>) -> usize {
        let parent = self.dir_of(&path, dirs);

        self.add(node(path, false, parent))
    }

    /// Returns the directory `path` lies in, added with those above it when it is not among
    /// `dirs`.
    fn dir_of(&mut self, path: &RelPath, dirs: &mut HashMap<RelPath, usize>) -> usize {
        let Some(dir) = path.parent() else {
            return ROOT;
        };
        if let Some(index) = dirs.get(&dir) {
            return *index;
        }

        let parent = self.dir_of(&dir, dirs);
        let index = self.add(node(dir.clone(), true, parent));
        dirs.insert(dir, index);

        index
    }

    /// Adds `node` to the directory it lies in and returns it.
    fn add(&mut self, node: Node) -> usize {
        let index = self.nodes.len();
        self.nodes[node.parent].children.push(index);
        self.nodes.push(node);

        index
    }

    /// Puts together the numbers of the directories from those of the files.
    fn sum_up(&mut self) {
        for node in &mut self.nodes {
            if node.is_dir {
                node.totals = Totals::default();
            } else {
                let there = node.on_disk || node.kept;
                node.totals.files = usize::from(there);
                node.totals.followed = usize::from(there && !node.ignored);
                node.totals.kept = usize::from(node.kept);
            }
        }
        // What lies in a directory comes after it: from the end, its numbers are ready first.
        for index in (ROOT + 1..self.nodes.len()).rev() {
            let Node { parent, totals, .. } = self.nodes[index];
            let sum = &mut self.nodes[parent].totals;
            sum.files += totals.files;
            sum.followed += totals.followed;
            sum.kept += totals.kept;
            sum.bytes += totals.bytes;
            sum.dialogs += totals.dialogs;
        }
    }
}

/// Returns the node of `path`, a directory when `is_dir`, that lies in `parent`: closed, with
/// nothing known of it yet.
fn node(path: RelPath, is_dir: bool, parent: usize) -> Node {
    Node {
        name: path.dir_and_name().1,
        path,
        is_dir,
        ignored: false,
        totals: Totals::default(),
        open: false,
        on_disk: false,
        kept: false,
        parent,
        children: Vec::new(),
    }
}
