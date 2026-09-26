use std::collections::BTreeMap;
use std::fmt;

use crate::Graph;

/// One module of a [`ModuleTree`]: a leaf holding nodes, or an internal module holding
/// submodules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Module<K> {
    Leaf(Vec<K>),
    Internal(Vec<Module<K>>),
}

impl<K: Ord + Clone> Module<K> {
    /// Every node in this module's subtree, ascending.
    pub fn members(&self) -> Vec<K> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out.sort();
        out
    }

    fn collect(&self, out: &mut Vec<K>) {
        match self {
            Self::Leaf(keys) => out.extend(keys.iter().cloned()),
            Self::Internal(children) => children.iter().for_each(|c| c.collect(out)),
        }
    }
}

/// A validated hierarchical partition of a graph's nodes.
///
/// The root is implicit and is not a module: it holds the top-level modules. Every graph node
/// sits in exactly one leaf, no module is empty, members ascend by key and children ascend by
/// their smallest member, so two trees describing the same partition compare equal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleTree<K> {
    children: Vec<Module<K>>,
}

impl<K: Ord + Clone> ModuleTree<K> {
    /// Validates `children` against `graph` and puts it in canonical order.
    ///
    /// A graph of zero total strength is refused: visit rates are strength over total strength,
    /// so there is no flow to describe.
    pub fn new(graph: &Graph<K>, children: Vec<Module<K>>) -> Result<Self, TreeError<K>> {
        let index = to_index(graph, &children)?;
        Ok(Self::from_index(graph, index))
    }

    /// Every node in one module.
    pub fn one_module(graph: &Graph<K>) -> Result<Self, TreeError<K>> {
        Self::new(graph, vec![Module::Leaf(graph.nodes().to_vec())])
    }

    /// A two-level tree: one leaf module per distinct label.
    pub fn from_labels<L: Ord>(
        graph: &Graph<K>,
        labels: impl IntoIterator<Item = (K, L)>,
    ) -> Result<Self, TreeError<K>> {
        let mut groups: BTreeMap<L, Vec<K>> = BTreeMap::new();
        for (key, label) in labels {
            groups.entry(label).or_default().push(key);
        }
        Self::new(graph, groups.into_values().map(Module::Leaf).collect())
    }

    /// Top-level modules.
    pub fn children(&self) -> &[Module<K>] {
        &self.children
    }

    pub(crate) fn to_index(&self, graph: &Graph<K>) -> Result<Vec<Node>, TreeError<K>> {
        to_index(graph, &self.children)
    }

    pub(crate) fn from_index(graph: &Graph<K>, mut index: Vec<Node>) -> Self {
        canonicalize(&mut index);
        Self {
            children: index.iter().map(|n| to_module(graph, n)).collect(),
        }
    }
}

impl<K: Ord + Clone + fmt::Display> ModuleTree<K> {
    /// One line per module in preorder, the root emitting none. A line is the module's path of
    /// zero-based child positions (`0`, `0.1`, ...), its member count, then each member of its
    /// whole subtree as `byte-length:key`, ascending. Length prefixes keep any key content from
    /// colliding with a delimiter, and no float appears, so equal trees give equal bytes.
    pub fn to_canonical_string(&self) -> String {
        let mut out = String::new();
        for (i, child) in self.children.iter().enumerate() {
            write_module(&mut out, &i.to_string(), child);
        }
        out
    }
}

fn write_module<K: Ord + Clone + fmt::Display>(out: &mut String, path: &str, module: &Module<K>) {
    let members = module.members();
    out.push_str(path);
    out.push(' ');
    out.push_str(&members.len().to_string());
    for key in &members {
        let text = key.to_string();
        out.push(' ');
        out.push_str(&text.len().to_string());
        out.push(':');
        out.push_str(&text);
    }
    out.push('\n');
    if let Module::Internal(children) = module {
        for (i, child) in children.iter().enumerate() {
            write_module(out, &format!("{path}.{i}"), child);
        }
    }
}

/// Index form of a module: node indices into the graph, whose order is key order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Node {
    Leaf(Vec<usize>),
    Internal(Vec<Node>),
}

impl Node {
    pub(crate) fn members(&self) -> Vec<usize> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out.sort_unstable();
        out
    }

    fn collect(&self, out: &mut Vec<usize>) {
        match self {
            Self::Leaf(m) => out.extend_from_slice(m),
            Self::Internal(children) => children.iter().for_each(|c| c.collect(out)),
        }
    }

    fn min_member(&self) -> usize {
        match self {
            Self::Leaf(m) => m.iter().copied().min().unwrap_or(usize::MAX),
            Self::Internal(children) => children
                .iter()
                .map(Node::min_member)
                .min()
                .unwrap_or(usize::MAX),
        }
    }
}

pub(crate) fn canonicalize(nodes: &mut [Node]) {
    for node in nodes.iter_mut() {
        match node {
            Node::Leaf(m) => m.sort_unstable(),
            Node::Internal(children) => canonicalize(children),
        }
    }
    nodes.sort_by_key(Node::min_member);
}

fn to_module<K: Clone>(graph: &Graph<K>, node: &Node) -> Module<K> {
    match node {
        Node::Leaf(m) => Module::Leaf(m.iter().map(|&i| graph.key(i).clone()).collect()),
        Node::Internal(children) => {
            Module::Internal(children.iter().map(|c| to_module(graph, c)).collect())
        }
    }
}

fn to_index<K: Ord + Clone>(
    graph: &Graph<K>,
    children: &[Module<K>],
) -> Result<Vec<Node>, TreeError<K>> {
    if graph.total() <= 0.0 {
        return Err(TreeError::NoFlow);
    }
    if children.is_empty() {
        return Err(TreeError::EmptyModule);
    }
    let mut seen = vec![false; graph.len()];
    let out = children
        .iter()
        .map(|c| index_module(graph, c, &mut seen))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(i) = seen.iter().position(|s| !s) {
        return Err(TreeError::MissingNode {
            key: graph.key(i).clone(),
        });
    }
    Ok(out)
}

fn index_module<K: Ord + Clone>(
    graph: &Graph<K>,
    module: &Module<K>,
    seen: &mut [bool],
) -> Result<Node, TreeError<K>> {
    match module {
        Module::Leaf(keys) => {
            if keys.is_empty() {
                return Err(TreeError::EmptyModule);
            }
            let mut out = Vec::with_capacity(keys.len());
            for key in keys {
                let i = graph
                    .index_of(key)
                    .ok_or_else(|| TreeError::UnknownNode { key: key.clone() })?;
                if seen[i] {
                    return Err(TreeError::DuplicateNode { key: key.clone() });
                }
                seen[i] = true;
                out.push(i);
            }
            Ok(Node::Leaf(out))
        }
        Module::Internal(children) => {
            if children.is_empty() {
                return Err(TreeError::EmptyModule);
            }
            Ok(Node::Internal(
                children
                    .iter()
                    .map(|c| index_module(graph, c, seen))
                    .collect::<Result<_, _>>()?,
            ))
        }
    }
}

/// Why a tree could not be built or scored against a graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeError<K> {
    /// The graph's total strength is zero, so no visit rate is defined.
    NoFlow,
    EmptyModule,
    UnknownNode {
        key: K,
    },
    DuplicateNode {
        key: K,
    },
    MissingNode {
        key: K,
    },
}

impl<K: fmt::Debug> fmt::Display for TreeError<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoFlow => write!(
                f,
                "graph has zero total edge weight, so it carries no flow to partition"
            ),
            Self::EmptyModule => write!(f, "a module holds no nodes"),
            Self::UnknownNode { key } => write!(f, "node {key:?} is not in the graph"),
            Self::DuplicateNode { key } => write!(f, "node {key:?} is in more than one module"),
            Self::MissingNode { key } => write!(f, "node {key:?} is in no module"),
        }
    }
}

impl<K: fmt::Debug> std::error::Error for TreeError<K> {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Weight;

    fn graph() -> Graph<u32> {
        let w = Weight::new(1.0).expect("valid");
        Graph::build(vec![1, 2, 3], vec![(1, 2, w), (2, 3, w)]).expect("valid")
    }

    #[test]
    fn tree_refuses_malformed_partitions() {
        let g = graph();
        use Module::Leaf;
        assert_eq!(
            ModuleTree::new(&g, vec![Leaf(vec![1, 2])]),
            Err(TreeError::MissingNode { key: 3 })
        );
        assert_eq!(
            ModuleTree::new(&g, vec![Leaf(vec![1, 2, 3]), Leaf(vec![2])]),
            Err(TreeError::DuplicateNode { key: 2 })
        );
        assert_eq!(
            ModuleTree::new(&g, vec![Leaf(vec![1, 2, 3]), Leaf(vec![])]),
            Err(TreeError::EmptyModule)
        );
        assert_eq!(
            ModuleTree::new(&g, vec![Leaf(vec![1, 2, 3, 4])]),
            Err(TreeError::UnknownNode { key: 4 })
        );
        let edgeless = Graph::build(vec![1, 2], Vec::<(u32, u32, Weight)>::new()).expect("valid");
        assert_eq!(ModuleTree::one_module(&edgeless), Err(TreeError::NoFlow));
    }

    #[test]
    fn tree_is_canonical_whatever_the_input_order() {
        let g = graph();
        use Module::{Internal, Leaf};
        let a = ModuleTree::new(&g, vec![Leaf(vec![3]), Internal(vec![Leaf(vec![2, 1])])])
            .expect("valid");
        let b = ModuleTree::from_labels(&g, [(3, 'z'), (1, 'a'), (2, 'a')]).expect("valid");
        assert_eq!(
            a.children(),
            &[Internal(vec![Leaf(vec![1, 2])]), Leaf(vec![3])]
        );
        assert_eq!(b.children(), &[Leaf(vec![1, 2]), Leaf(vec![3])]);
        assert_eq!(
            a.to_canonical_string(),
            "0 2 1:1 1:2\n0.0 2 1:1 1:2\n1 1 1:3\n"
        );
    }
}
