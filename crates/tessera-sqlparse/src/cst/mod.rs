//! 语法树：扁平数组 + 索引，不递归。
//!
//! 为什么不用 `Box<Node>` 递归：
//! - 深度几百的嵌套查询会撑爆栈
//! - 指针追逐对缓存不友好，遍历慢一个量级
//! - 递归结构没法平铺传给前端
//!
//! 这里节点存在 `Vec<Node>` 里，子节点引用存在单独的 `child_refs` 数组，
//! 每个节点记自己的子节点区间。这样 `Node` 只有 16 字节，
//! 一百万个节点占 16 MB。

pub mod lexer;
pub mod parser;
pub mod scope;
pub mod token;

use token::Token;

/// 节点 id。索引进 `Cst::nodes`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(u32);

impl NodeId {
    pub fn index(self) -> usize {
        self.0 as usize
    }

    pub(crate) fn new(index: usize) -> Self {
        Self(index as u32)
    }
}

/// 节点种类。
///
/// 只收语法分析真正产出的那些。补全、诊断、悬停按这些种类做判断，
/// 不再二次解析文本。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    /// 整段 SQL。
    SourceFile,
    /// 一条语句。
    Statement,

    // 查询
    Select,
    SelectList,
    SelectItem,
    From,
    TableRef,
    TableFactor,
    Join,
    JoinCondition,
    Where,
    GroupBy,
    Having,
    OrderBy,
    OrderItem,
    Limit,
    Subquery,
    Cte,
    CteList,
    SetOperation,
    Values,
    Insert,
    Update,
    Delete,
    UpdateSet,
    Assign,

    // 表达式
    Expr,
    ColumnRef,
    QualifiedName,
    FunctionCall,
    ArgList,
    Literal,
    CaseExpr,
    ParenExpr,

    // DDL
    CreateTable,
    CreateView,
    CreateIndex,
    CreateTrigger,
    AlterTable,
    DropStatement,
    ColumnDef,
    ColumnList,
    ConstraintDef,
    IndexDef,
    ForeignKeyDef,

    /// 标识符（表名、列名、别名）。
    Identifier,
    /// 无法归约的片段。语法分析遇到错误时把跳过的 token 包进这里。
    Error,
}

/// 一个节点。
#[derive(Debug, Clone, Copy)]
pub struct Node {
    pub kind: NodeKind,
    pub parent: Option<NodeId>,
    /// 在 `child_refs` 里的区间。
    children: (u32, u32),
    /// 该节点（含子孙）是否包含错误。
    pub has_error: bool,
}

impl Node {
    fn new(kind: NodeKind, parent: Option<NodeId>) -> Self {
        Self {
            kind,
            parent,
            children: (0, 0),
            has_error: false,
        }
    }
}

/// 语法树。
pub struct Cst {
    text: String,
    tokens: Vec<Token>,
    nodes: Vec<Node>,
    child_refs: Vec<NodeId>,
    /// 每个 token 归属的最深节点，下标与 `tokens` 对齐。
    token_parent: Vec<NodeId>,
    /// 每个节点在 `tokens` 里的区间 `[first, last)`。
    token_range: Vec<(u32, u32)>,
}

impl Cst {
    pub(crate) fn new(text: String, tokens: Vec<Token>) -> Self {
        Self {
            text,
            token_parent: vec![NodeId::new(0); tokens.len()],
            tokens,
            nodes: Vec::new(),
            child_refs: Vec::new(),
            token_range: Vec::new(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn tokens(&self) -> &[Token] {
        &self.tokens
    }

    pub fn root(&self) -> NodeId {
        NodeId::new(0)
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.index()]
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// 节点的子节点。
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        let (start, end) = self.nodes[id.index()].children;
        &self.child_refs[start as usize..end as usize]
    }

    /// 节点的 token 区间（下标）。
    pub fn token_range(&self, id: NodeId) -> std::ops::Range<usize> {
        let (start, end) = self.token_range[id.index()];
        start as usize..end as usize
    }

    /// 节点覆盖的字节区间。
    pub fn byte_range(&self, id: NodeId) -> std::ops::Range<usize> {
        let range = self.token_range(id);
        if range.is_empty() {
            // 空节点（比如缺省子句）落在它前面那个 token 的末尾。
            let at = range.start.min(self.tokens.len());
            let pos = if at == 0 {
                0
            } else {
                self.tokens[at - 1].end() as usize
            };
            return pos..pos;
        }
        let start = self.tokens[range.start].start as usize;
        let end = self.tokens[range.end - 1].end() as usize;
        start..end
    }

    /// 节点对应的原文。
    pub fn node_text(&self, id: NodeId) -> &str {
        &self.text[self.byte_range(id)]
    }

    /// 节点种类。
    pub fn kind(&self, id: NodeId) -> NodeKind {
        self.nodes[id.index()].kind
    }

    /// 祖先链，从父节点开始往上。
    pub fn ancestors(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let mut current = self.nodes[id.index()].parent;
        std::iter::from_fn(move || {
            let node = current?;
            current = self.nodes[node.index()].parent;
            Some(node)
        })
    }

    /// 覆盖某个字节偏移的最深节点。
    ///
    /// 先在 token 上二分找到该偏移所在的 token，再用 `token_parent` 直接
    /// 拿到节点，最后向下找覆盖该偏移的最深子节点。
    pub fn node_at(&self, offset: u32) -> Option<NodeId> {
        let index = self.token_index_at(offset)?;
        let mut node = self.token_parent[index];
        loop {
            let next = self
                .children(node)
                .iter()
                .copied()
                .find(|child| self.covers(*child, offset));
            match next {
                Some(child) => node = child,
                None => return Some(node),
            }
        }
    }

    /// 节点是否覆盖该偏移。空节点不算覆盖。
    pub fn covers(&self, id: NodeId, offset: u32) -> bool {
        let range = self.byte_range(id);
        !range.is_empty() && range.start as u32 <= offset && offset < range.end as u32
    }

    /// 找该偏移所在的 token 下标。
    fn token_index_at(&self, offset: u32) -> Option<usize> {
        if self.tokens.is_empty() {
            return None;
        }
        // token 按 start 有序，二分找最后一个 start <= offset 的。
        let index = match self
            .tokens
            .binary_search_by(|token| token.start.cmp(&offset))
        {
            Ok(exact) => exact,
            Err(0) => 0,
            Err(next) => next - 1,
        };
        Some(index)
    }

    /// 所有含错误的节点。
    pub fn error_nodes(&self) -> Vec<NodeId> {
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.kind == NodeKind::Error)
            .map(|(index, _)| NodeId::new(index))
            .collect()
    }

    // ---- 构建期用的内部方法 ----

    pub(crate) fn push_node(&mut self, kind: NodeKind, parent: Option<NodeId>) -> NodeId {
        let id = NodeId::new(self.nodes.len());
        self.nodes.push(Node::new(kind, parent));
        self.token_range.push((0, 0));
        id
    }

    /// 关闭节点：子节点区间从 `start` 到当前 `child_refs` 末尾。
    pub(crate) fn set_children(&mut self, id: NodeId, start: usize) {
        let end = self.child_refs.len();
        self.nodes[id.index()].children = (start as u32, end as u32);
    }

    pub(crate) fn push_child_ref(&mut self, child: NodeId) {
        self.child_refs.push(child);
    }

    /// 当前 `child_refs` 的长度。parser 用它记录子节点区间起点。
    pub(crate) fn child_refs_len(&self) -> usize {
        self.child_refs.len()
    }

    pub(crate) fn set_token_range(&mut self, id: NodeId, start: usize, end: usize) {
        self.token_range[id.index()] = (start as u32, end as u32);
    }

    pub(crate) fn set_token_parent(&mut self, token: usize, node: NodeId) {
        if token < self.token_parent.len() {
            self.token_parent[token] = node;
        }
    }

    pub(crate) fn mark_error(&mut self, id: NodeId) {
        let mut current = Some(id);
        while let Some(node) = current {
            let entry = &mut self.nodes[node.index()];
            if entry.has_error {
                break;
            }
            entry.has_error = true;
            current = entry.parent;
        }
    }

    /// 该节点区间内是否有任何 token 是非 trivia 的。
    pub fn has_code(&self, id: NodeId) -> bool {
        let range = self.token_range(id);
        self.tokens[range]
            .iter()
            .any(|token| !token.is_trivia())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cst::lexer::tokenize;
    use crate::dialect::Dialect;

    /// 手工搭一棵最小的树：SourceFile > Statement > Identifier。
    fn sample() -> Cst {
        let text = "SELECT 1";
        let tokens = tokenize(text, Dialect::MySql);
        let mut cst = Cst::new(String::from(text), tokens);
        let root = cst.push_node(NodeKind::SourceFile, None);
        let stmt = cst.push_node(NodeKind::Statement, Some(root));
        let ident = cst.push_node(NodeKind::Identifier, Some(stmt));

        cst.set_children(root, 0);
        cst.push_child_ref(stmt);
        cst.set_children(root, 0);

        cst.set_children(stmt, 1);
        cst.push_child_ref(ident);
        cst.set_children(stmt, 1);

        cst.set_children(ident, 2);
        cst.set_children(ident, 2);

        cst.set_token_range(root, 0, 3);
        cst.set_token_range(stmt, 0, 3);
        cst.set_token_range(ident, 2, 3);
        for index in 0..3 {
            cst.set_token_parent(index, if index >= 2 { ident } else { stmt });
        }
        cst
    }

    #[test]
    fn node_at_returns_deepest_node() {
        let cst = sample();
        // "1" 在偏移 7
        let node = cst.node_at(7).unwrap();
        assert_eq!(cst.kind(node), NodeKind::Identifier);
        // "SELECT" 在偏移 0
        let node = cst.node_at(0).unwrap();
        assert_eq!(cst.kind(node), NodeKind::Statement);
    }

    #[test]
    fn byte_range_covers_node_text() {
        let cst = sample();
        let node = cst.node_at(7).unwrap();
        assert_eq!(cst.node_text(node), "1");
    }

    #[test]
    fn ancestors_walk_up() {
        let cst = sample();
        let ident = cst.node_at(7).unwrap();
        let chain: Vec<_> = cst.ancestors(ident).map(|id| cst.kind(id)).collect();
        assert_eq!(chain, vec![NodeKind::Statement, NodeKind::SourceFile]);
    }

    #[test]
    fn offset_past_end_clamps_to_last_token() {
        let cst = sample();
        assert!(cst.node_at(999).is_some());
    }

    #[test]
    fn empty_text_has_no_node_at() {
        let cst = Cst::new(String::new(), Vec::new());
        assert!(cst.node_at(0).is_none());
    }
}