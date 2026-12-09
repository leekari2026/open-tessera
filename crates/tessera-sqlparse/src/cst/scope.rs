//! 作用域解析：光标位置能看到哪些表。
//!
//! 补全、诊断、悬停都从这里取上下文。规则是**沿祖先链走**，
//! 而不是数括号层级：括号层级相同不代表作用域并列
//! （`(SELECT ...) UNION (SELECT ...)` 就是并列的），
//! 而 `WITH x AS (...) SELECT ... FROM x` 的 CTE 作用域也不是「越深越内」。
//!
//! 作用域边界只有三种节点：`Subquery`、`Cte`、`Statement`。
//! 其余节点只做传递。

use crate::cst::token::Punct;
use crate::cst::{Cst, NodeId, NodeKind};
use crate::StatementKind;

/// 一个可见的表引用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleTable {
    /// 表名（不含 schema）。
    pub name: String,
    /// schema / 库名。
    pub schema: Option<String>,
    /// 别名。
    pub alias: Option<String>,
    /// 作用域深度：0 是最内层。
    pub depth: u32,
    /// 该表引用在树里的节点。
    pub node: NodeId,
}

/// 光标位置的作用域。
#[derive(Debug, Clone)]
pub struct Scope {
    /// 光标所在的最深节点。
    pub node: NodeId,
    /// 光标所在语句的节点。
    pub statement: NodeId,
    /// 可见的表，按由内到外排列。
    pub tables: Vec<VisibleTable>,
    /// 光标是否处在期待表名的位置。
    pub expects_table: bool,
    /// 光标是否处在期待列名的位置。
    pub expects_column: bool,
    /// 光标前的限定符（`u` / `public.users`）。
    pub qualifier: Option<String>,
    /// 语句类别。
    pub kind: StatementKind,
}

/// 一条语法错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// 错误在原文中的字节区间。
    pub start: u32,
    pub end: u32,
    pub message: String,
}

impl Cst {
    /// 计算光标位置的作用域。
    pub fn scope_at(&self, offset: u32) -> Option<Scope> {
        let node = self.node_for_offset(offset)?;
        let statement = self
            .statement_of(node)
            .unwrap_or(node);

        let mut tables = Vec::new();
        let mut depth = 0u32;
        // 从光标节点往上走，每遇到一个作用域边界就加深一层。
        let mut current = Some(node);
        while let Some(id) = current {
            match self.kind(id) {
                NodeKind::Subquery | NodeKind::Cte => {
                    // 进入外层：内层的表不再可见，深度加一。
                    depth += 1;
                }
                NodeKind::From | NodeKind::TableRef | NodeKind::Join => {
                    for table in self.tables_in(id) {
                        tables.push(VisibleTable {
                            depth,
                            ..table
                        });
                    }
                }
                NodeKind::Statement => {
                    // 语句边界：收集本语句的 From，然后停。
                    if let Some(from) = self.find_child(id, NodeKind::From) {
                        for table in self.tables_in(from) {
                            tables.push(VisibleTable {
                                depth,
                                ..table
                            });
                        }
                    }
                    break;
                }
                _ => {}
            }
            current = self.ancestors(id).next();
        }

        // 去重：同一个表引用可能被 From / TableRef 各收集一次。
        tables.sort_by_key(|t| (t.depth, t.node));
        tables.dedup_by_key(|t| (t.depth, t.node));

        let qualifier = self.qualifier_before(offset);
        let (expects_table, expects_column) = self.expectation_at(offset, &tables);

        Some(Scope {
            node,
            statement,
            tables,
            expects_table,
            expects_column,
            qualifier,
            kind: self.statement_kind(statement),
        })
    }

    /// 找光标所在节点。
    ///
    /// `node_at` 只在节点区间内命中；光标停在语句末尾（分号之后、下一句之前）
    /// 时可能落到父节点上。这里回退一步：取光标之前最后一个非 trivia token，
    /// 用它的节点作为上下文。用户敲完 `FROM users` 接着按补全时正是这个场景。
    fn node_for_offset(&self, offset: u32) -> Option<NodeId> {
        if let Some(node) = self.node_at(offset) {
            // 命中根或语句容器时，继续往下找更具体的
            if !matches!(
                self.kind(node),
                NodeKind::SourceFile | NodeKind::Statement
            ) {
                return Some(node);
            }
            if let Some(found) = self.innermost_statement_node(offset) {
                return Some(found);
            }
            return Some(node);
        }
        // 光标在末尾之外：用最后一个 token
        let last = self.tokens().iter().rev().find(|t| !t.is_trivia())?;
        self.node_at(last.start)
    }

    /// 光标落在某条语句的区间内（含末尾）时，返回该语句下最深的节点。
    fn innermost_statement_node(&self, offset: u32) -> Option<NodeId> {
        let statement = (0..self.node_count())
            .map(NodeId::new)
            .filter(|id| self.kind(*id) == NodeKind::Statement)
            .find(|id| {
                let range = self.byte_range(*id);
                range.start as u32 <= offset && offset <= range.end as u32
            })?;
        // 取该语句下覆盖 offset 的最深节点；没有就用语句本身。
        let mut node = statement;
        loop {
            let next = self
                .children(node)
                .iter()
                .copied()
                .find(|child| {
                    let range = self.byte_range(*child);
                    range.start as u32 <= offset && offset <= range.end as u32
                });
            match next {
                Some(child) => node = child,
                None => return Some(node),
            }
        }
    }

    /// 找到节点所属的语句节点。
    fn statement_of(&self, node: NodeId) -> Option<NodeId> {
        if self.kind(node) == NodeKind::Statement {
            return Some(node);
        }
        self.ancestors(node)
            .find(|id| self.kind(*id) == NodeKind::Statement)
    }

    /// 收集某个节点下的所有表引用。
    fn tables_in(&self, node: NodeId) -> Vec<VisibleTable> {
        let mut out = Vec::new();
        self.collect_tables(node, &mut out);
        out
    }

    /// 收集某个节点下的表引用，跳过子查询内部。
    ///
    /// 判定「在子查询内」用祖先链，不用递归跳过：树里 `Subquery` 可能嵌在
    /// 多层节点下，逐层判断容易漏。对每个 `TableFactor` 直接问一句
    /// 「你上面有 Subquery 吗」，答案确定。
    fn collect_tables(&self, node: NodeId, out: &mut Vec<VisibleTable>) {
        for id in 0..self.node_count() {
            let id = NodeId::new(id);
            if self.kind(id) != NodeKind::TableFactor {
                continue;
            }
            // 只收本节点子树内的
            if !self.is_descendant_or_self(id, node) {
                continue;
            }
            // 跳过子查询内部的表
            if self.inside_subquery(id, node) {
                continue;
            }
            if let Some(table) = self.table_of_factor(id) {
                out.push(table);
            }
        }
    }

    fn is_descendant_or_self(&self, id: NodeId, ancestor: NodeId) -> bool {
        if id == ancestor {
            return true;
        }
        self.ancestors(id).any(|a| a == ancestor)
    }

    /// `id` 到 `stop` 之间是否隔着 Subquery / Cte。
    fn inside_subquery(&self, id: NodeId, stop: NodeId) -> bool {
        self.ancestors(id).take_while(|a| *a != stop).any(|a| {
            matches!(self.kind(a), NodeKind::Subquery | NodeKind::Cte)
        })
    }

    /// 从一个 `TableFactor` 取出表名与别名。
    fn table_of_factor(&self, node: NodeId) -> Option<VisibleTable> {
        let mut name = None;
        let mut schema = None;
        let mut alias = None;

        let mut is_subquery = false;
        for child in self.children(node) {
            match self.kind(*child) {
                NodeKind::QualifiedName => {
                    let parts = self.qualified_parts(*child);
                    match parts.len() {
                        0 => {}
                        1 => name = parts.into_iter().next(),
                        _ => {
                            let mut parts = parts;
                            name = parts.pop();
                            schema = parts.pop();
                        }
                    }
                }
                NodeKind::Subquery | NodeKind::ParenExpr => {
                    // 子查询自身没有表名，只有别名。
                    is_subquery = true;
                }
                NodeKind::Identifier => {
                    // 直接跟在表名后的标识符是别名。
                    alias = Some(unquote(self.node_text(*child)));
                }
                _ => {}
            }
        }

        // 子查询用别名当可见的「表名」；没有别名就没法被引用，跳过。
        let name = if is_subquery {
            alias.clone()?
        } else {
            name?
        };

        Some(VisibleTable {
            name,
            schema,
            alias,
            depth: 0,
            node,
        })
    }

    /// 限定名的各级名称。
    fn qualified_parts(&self, node: NodeId) -> Vec<String> {
        self.children(node)
            .iter()
            .filter(|id| self.kind(**id) == NodeKind::Identifier)
            .map(|id| unquote(self.node_text(*id)))
            .collect()
    }

    fn find_child(&self, node: NodeId, kind: NodeKind) -> Option<NodeId> {
        self.children(node)
            .iter()
            .copied()
            .find(|id| self.kind(*id) == kind)
    }

    /// 光标前紧邻的限定符：`u.` 里的 `u`，`public.users.` 里的 `public.users`。
    pub fn qualifier_before(&self, offset: u32) -> Option<String> {
        let text = self.text();
        let bytes = text.as_bytes();
        let mut end = (offset as usize).min(bytes.len());
        // 偏移落在多字节字符中间时先退到边界，否则下面切出的子串不是合法 UTF-8。
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        // 向前跳过空白
        while end > 0 && bytes[end - 1].is_ascii_whitespace() {
            end -= 1;
        }
        if end == 0 || bytes[end - 1] != b'.' {
            return None;
        }
        // 点之前是标识符链
        let mut start = end - 1;
        while start > 0 {
            let c = bytes[start - 1];
            if c.is_ascii_alphanumeric() || c == b'_' || c == b'.' || c == b'"' || c == b'`' || c >= 0x80
            {
                start -= 1;
            } else {
                break;
            }
        }
        let raw = &text[start..end - 1];
        let cleaned = unquote(raw.trim());
        if cleaned.is_empty() {
            None
        } else {
            Some(cleaned)
        }
    }

    /// 光标位置在期待什么：表名还是列名。
    fn expectation_at(&self, offset: u32, tables: &[VisibleTable]) -> (bool, bool) {
        // 光标前最近的关键字决定期待什么。
        let before = prefix_at(self.text(), offset);
        let last_keyword = last_word(before);

        match last_keyword.to_ascii_uppercase().as_str() {
            // 表位置
            "FROM" | "JOIN" | "INTO" | "UPDATE" | "TABLE" | "TRUNCATE" | "DESCRIBE" => {
                (true, false)
            }
            // 列位置
            "SELECT" | "WHERE" | "AND" | "OR" | "ON" | "HAVING" | "SET" | "BY" | "USING"
            | "GROUP" | "ORDER" => (false, true),
            _ => {
                // 没有决定性的关键字：有表就都可以给。
                (tables.is_empty(), !tables.is_empty())
            }
        }
    }

    /// 语句类别。
    fn statement_kind(&self, statement: NodeId) -> StatementKind {
        let mut current = Some(statement);
        while let Some(id) = current {
            match self.kind(id) {
                NodeKind::Select | NodeKind::SetOperation => return StatementKind::Query,
                NodeKind::Insert | NodeKind::Update | NodeKind::Delete => {
                    return StatementKind::Dml
                }
                NodeKind::CreateTable
                | NodeKind::CreateView
                | NodeKind::CreateIndex
                | NodeKind::CreateTrigger
                | NodeKind::AlterTable
                | NodeKind::DropStatement => return StatementKind::Ddl,
                _ => {}
            }
            // 往下找第一个语句体节点
            current = self
                .children(id)
                .iter()
                .copied()
                .find(|child| {
                    matches!(
                        self.kind(*child),
                        NodeKind::Select
                            | NodeKind::Insert
                            | NodeKind::Update
                            | NodeKind::Delete
                            | NodeKind::CreateTable
                            | NodeKind::CreateView
                            | NodeKind::CreateIndex
                            | NodeKind::CreateTrigger
                            | NodeKind::AlterTable
                            | NodeKind::DropStatement
                            | NodeKind::SetOperation
                    )
                });
        }
        StatementKind::Unknown
    }

    /// 所有语法错误，转成可展示的诊断。
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        self.error_nodes()
            .into_iter()
            .map(|id| {
                let range = self.byte_range(id);
                let text = self.node_text(id).trim();
                Diagnostic {
                    start: range.start as u32,
                    end: range.end.max(range.start + 1) as u32,
                    message: if text.is_empty() {
                        String::from("无法解析的语法")
                    } else {
                        format!("无法解析：{}", truncate(text, 40))
                    },
                }
            })
            .collect()
    }

    /// 某张表在某作用域里可见的列名来源：返回该表的节点。
    pub fn resolve_qualifier(&self, scope: &Scope, qualifier: &str) -> Vec<NodeId> {
        scope
            .tables
            .iter()
            .filter(|table| {
                table.alias.as_deref() == Some(qualifier)
                    || table.name == qualifier
                    || table.schema.as_deref() == Some(qualifier)
            })
            .map(|table| table.node)
            .collect()
    }
}

/// 去掉标识符的引号。
fn unquote(text: &str) -> String {
    let trimmed = text.trim();
    for (open, close) in [('"', '"'), ('`', '`'), ('[', ']')] {
        if trimmed.starts_with(open) && trimmed.ends_with(close) && trimmed.len() >= 2 {
            return trimmed[1..trimmed.len() - 1].to_string();
        }
    }
    trimmed.to_string()
}

/// 取 `offset` 之前的文本，且保证落在字符边界上。
///
/// 调用方给的偏移来自前端编辑器，可能是 UTF-16 码元计数，也可能因为
/// 文档刚被改短而越界。直接 `&text[..offset]` 会在多字节字符中间或末尾
/// 之外 panic，而这里跑在命令边界内，panic 会让整个进程退出。
fn prefix_at(text: &str, offset: u32) -> &str {
    let mut end = (offset as usize).min(text.len());
    // 往回退到最近的字符边界。多字节字符最多 4 字节，退几步就够。
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// 文本末尾的最后一个单词。
fn last_word(text: &str) -> String {
    let mut end = text.len();
    let bytes = text.as_bytes();
    while end > 0 && !bytes[end - 1].is_ascii_alphanumeric() && bytes[end - 1] != b'_' {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }
    text[start..end].to_string()
}

fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let cut: String = text.chars().take(limit).collect();
    format!("{cut}…")
}

/// 判断一个 token 是否是标点。给测试和上层用。
pub fn is_punct(cst: &Cst, offset: u32, punct: Punct) -> bool {
    cst.tokens()
        .iter()
        .find(|token| token.start <= offset && offset < token.end())
        .is_some_and(|token| token.kind == crate::cst::token::TokenKind::Punct(punct))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cst::parser::parse;
    use crate::dialect::Dialect;

    fn scope_at(sql: &str, offset: usize) -> Scope {
        let cst = parse(sql, Dialect::MySql);
        cst.scope_at(offset as u32).expect("应能算出作用域")
    }

    #[test]
    fn simple_from_is_visible() {
        let sql = "SELECT id FROM users";
        let scope = scope_at(sql, 7);
        assert_eq!(scope.tables.len(), 1);
        assert_eq!(scope.tables[0].name, "users");
    }

    #[test]
    fn alias_is_recorded() {
        let sql = "SELECT u.id FROM users u";
        let scope = scope_at(sql, 7);
        assert_eq!(scope.tables[0].alias.as_deref(), Some("u"));
    }

    #[test]
    fn subquery_tables_are_not_visible_outside() {
        let sql = "SELECT * FROM (SELECT id FROM inner_t) x JOIN outer_t o ON 1=1";
        // 光标在末尾（外层）
        let scope = scope_at(sql, sql.len());
        let names: Vec<_> = scope.tables.iter().map(|t| t.name.as_str()).collect();
        assert!(names.contains(&"x") || names.contains(&"outer_t"), "{names:?}");
        assert!(!names.contains(&"inner_t"), "内层表不该在外层可见：{names:?}");
    }

    #[test]
    fn inner_scope_sees_inner_table() {
        let sql = "SELECT * FROM (SELECT id FROM inner_t) x";
        let offset = sql.find("FROM inner_t").unwrap() + 5;
        let scope = scope_at(sql, offset);
        let names: Vec<_> = scope.tables.iter().map(|t| t.name.as_str()).collect();
        assert!(names.contains(&"inner_t"), "{names:?}");
    }

    #[test]
    fn cte_name_is_visible() {
        let sql = "WITH c AS (SELECT 1) SELECT * FROM c";
        let scope = scope_at(sql, sql.len());
        let names: Vec<_> = scope.tables.iter().map(|t| t.name.as_str()).collect();
        assert!(names.contains(&"c"), "{names:?}");
    }

    #[test]
    fn qualifier_before_dot() {
        let sql = "SELECT u. FROM users u";
        let offset = sql.find("u.").unwrap() + 2;
        let cst = parse(sql, Dialect::MySql);
        assert_eq!(cst.qualifier_before(offset as u32).as_deref(), Some("u"));
    }

    #[test]
    fn schema_qualified_table() {
        let sql = "SELECT * FROM public.users";
        let scope = scope_at(sql, sql.len());
        assert_eq!(scope.tables[0].schema.as_deref(), Some("public"));
        assert_eq!(scope.tables[0].name, "users");
    }

    #[test]
    fn join_collects_both_tables() {
        let sql = "SELECT * FROM a JOIN b ON a.id = b.id";
        let scope = scope_at(sql, sql.len());
        let names: Vec<_> = scope.tables.iter().map(|t| t.name.as_str()).collect();
        assert!(names.contains(&"a"), "{names:?}");
        assert!(names.contains(&"b"), "{names:?}");
    }

    #[test]
    fn statement_kind_is_query() {
        let scope = scope_at("SELECT 1", 3);
        assert_eq!(scope.kind, StatementKind::Query);
    }

    #[test]
    fn statement_kind_is_ddl() {
        let scope = scope_at("CREATE TABLE t (id INT)", 3);
        assert_eq!(scope.kind, StatementKind::Ddl);
    }

    #[test]
    fn diagnostics_report_errors() {
        let cst = parse("SELEC * FROM t", Dialect::MySql);
        let diags = cst.diagnostics();
        assert!(!diags.is_empty());
        assert!(diags[0].end > diags[0].start);
    }

    #[test]
    fn clean_sql_has_no_diagnostics() {
        let cst = parse("SELECT id FROM users WHERE id = 1", Dialect::MySql);
        assert!(cst.diagnostics().is_empty());
    }
}

#[cfg(test)]
mod offset_robustness_tests {
    use crate::cst::parser::parse;
    use crate::dialect::Dialect;

    /// 偏移落在多字节字符中间时不能 panic。
    ///
    /// 真实崩溃：前端把 CodeMirror 的 UTF-16 光标位置直接当字节偏移传过来，
    /// 文档里有 `─` 这类 3 字节字符时就切在字符中间，panic 跨过命令边令
    /// 边界后变成 abort，用户看到的是闪退而不是报错。
    #[test]
    fn offset_inside_multibyte_char_does_not_panic() {
        let sql = "SELECT '─' FROM users";
        let cst = parse(sql, Dialect::MySql);
        // `─` 是 U+2500，占 8..11 三字节，9 落在它中间。
        let scope = cst.scope_at(9).expect("落在字符中间的偏移也要能算作用域");
        assert!(!scope.tables.is_empty(), "应仍能识别出 users");
    }

    /// 偏移超出文本长度时不能 panic。
    #[test]
    fn offset_past_end_does_not_panic() {
        let cst = parse("SELECT 1", Dialect::MySql);
        let _ = cst.scope_at(9999);
    }

    /// 中文标识符/注释里的偏移同样安全。
    #[test]
    fn chinese_text_offsets_are_safe() {
        let sql = "SELECT * FROM users WHERE name = '中文中文中文'";
        let cst = parse(sql, Dialect::MySql);
        // 遍历每个字节位置，一个都不能 panic。
        for offset in 0..=sql.len() as u32 {
            let _ = cst.scope_at(offset);
        }
        // UTF-16 长度当偏移传进来也是合法输入（错但不应崩）。
        let utf16_len = sql.encode_utf16().count() as u32;
        let _ = cst.scope_at(utf16_len);
    }

    /// 限定符解析也要扛住非边界偏移。
    #[test]
    fn qualifier_before_handles_mid_char_offset() {
        let sql = "SELECT '─'. FROM users";
        let cst = parse(sql, Dialect::MySql);
        for offset in 0..=sql.len() as u32 {
            let _ = cst.qualifier_before(offset);
        }
    }
}

#[cfg(test)]
mod end_to_end_offset_tests {
    use crate::cst::parser::parse;
    use crate::dialect::Dialect;

    /// 模拟前端：把 UTF-16 光标位置换算成字节偏移后调 scope_at。
    /// 换算逻辑与 ui/src/rustScope.ts 的 utf16ToByteOffset 一致。
    fn utf16_to_bytes(text: &str, pos: usize) -> usize {
        text.chars()
            .take(pos)
            .map(|ch| ch.len_utf8())
            .sum()
    }

    /// 复现崩溃的原始场景：带框线字符的 SQL，光标在中间。
    ///
    /// 崩溃日志里是 offset=3267 落在 `─` 中间。这里用同样的字符，
    /// 走「前端换算 + 后端解析」的完整路径，确认不再 panic。
    #[test]
    fn framed_document_with_cursor_anywhere_is_safe() {
        let sql = "-- ┌─────────┐\n\
                   -- │ 用户报表 │\n\
                   -- └─────────┘\n\
                   SELECT u.id, u.name\n\
                   FROM users u\n\
                   WHERE u.name = '张三';";
        let cst = parse(sql, Dialect::MySql);
        // 逐个 UTF-16 位置换算后调用，全部不能 panic。
        let utf16_len = sql.encode_utf16().count();
        for pos in 0..=utf16_len {
            let byte = utf16_to_bytes(sql, pos);
            let _ = cst.scope_at(byte as u32);
        }
    }

    /// 换算后的偏移必须能算出正确的作用域。
    #[test]
    fn converted_offset_gives_correct_scope() {
        let sql = "-- 中文注释 ───\nSELECT u.id FROM users u WHERE u.";
        // 光标停在最后的 `u.` 之后
        let pos = sql.encode_utf16().count();
        let byte = utf16_to_bytes(sql, pos);
        let cst = parse(sql, Dialect::MySql);
        let scope = cst.scope_at(byte as u32).expect("应能算出作用域");
        let names: Vec<_> = scope.tables.iter().map(|t| t.name.as_str()).collect();
        assert!(names.contains(&"users"), "应识别出 users，实际 {names:?}");
        assert_eq!(scope.qualifier.as_deref(), Some("u"), "应识别出限定符 u");
    }

    /// 未换算的 UTF-16 偏移传进去也不崩（防御性：旧版本前端）。
    #[test]
    fn raw_utf16_offset_never_panics() {
        let sql = "-- ── 中文 ──\nSELECT * FROM t";
        let cst = parse(sql, Dialect::MySql);
        let utf16_len = sql.encode_utf16().count();
        for pos in 0..=utf16_len {
            let _ = cst.scope_at(pos as u32);
        }
    }
}
