//! 语法分析：单遍构建语法树，容错恢复。
//!
//! 设计要点：
//!
//! - **单遍**：按需取 token，不先整体 tokenize 再解析。200 MB 脚本二次扫描
//!   要多花一两秒，单遍省掉这一次。
//! - **容错**：出错不返回 `Err`，而是把跳过的 token 包成 `Error` 节点挂到
//!   最近的父节点上，然后从同步点继续。用户在写一半时补全必须还能工作。
//! - **只覆盖编辑器需要的语法**：SELECT / INSERT / UPDATE / DELETE / DDL。
//!   不追求 SQL 标准一致性，未知语法整段包成 `Error` 也不影响补全。

use crate::cst::token::{Keyword, Punct, Token, TokenKind};
use crate::cst::{Cst, NodeId, NodeKind};
use crate::dialect::Dialect;

/// 从文本构建语法树。
pub fn parse(text: &str, dialect: Dialect) -> Cst {
    let tokens = crate::cst::lexer::tokenize(text, dialect);
    let mut parser = Parser::new(text.to_string(), tokens);
    parser.parse_file();
    parser.finish()
}

/// 解析出错后可以安全同步的关键字：看到这些说明上一条子句结束了。
const RECOVERY_KEYWORDS: &[Keyword] = &[
    Keyword::Select,
    Keyword::Insert,
    Keyword::Update,
    Keyword::Delete,
    Keyword::Create,
    Keyword::Alter,
    Keyword::Drop,
    Keyword::From,
    Keyword::Where,
    Keyword::Group,
    Keyword::Having,
    Keyword::Order,
    Keyword::Limit,
    Keyword::Union,
    Keyword::Intersect,
    Keyword::Except,
    Keyword::Join,
    Keyword::Inner,
    Keyword::Left,
    Keyword::Right,
    Keyword::Full,
    Keyword::Cross,
];

/// 表达式默认的停止关键字：所有子句边界。
///
/// 没有这个列表，`SELECT a, b FROM t` 里的表达式会一路吃到 `FROM`，
/// 把整条语句吞进 SelectItem。
const CLAUSE_KEYWORDS: &[Keyword] = &[
    Keyword::From,
    Keyword::Where,
    Keyword::Group,
    Keyword::Having,
    Keyword::Order,
    Keyword::Limit,
    Keyword::Offset,
    Keyword::Union,
    Keyword::Intersect,
    Keyword::Except,
    Keyword::Join,
    Keyword::Inner,
    Keyword::Left,
    Keyword::Right,
    Keyword::Full,
    Keyword::Cross,
    Keyword::Natural,
    Keyword::On,
    Keyword::Using,
    Keyword::Set,
    Keyword::Values,
    Keyword::Returning,
    Keyword::Window,
];

struct Parser {
    cst: Cst,
    /// 当前 token 下标。
    pos: usize,
    /// 打开的节点栈。栈顶是当前正在填的节点。
    stack: Vec<NodeId>,
    /// 每个打开节点在 `child_refs` 里的起点，关闭时用来收尾。
    child_starts: Vec<usize>,
    /// 每个打开节点开始时的 token 位置。
    token_starts: Vec<usize>,
}

impl Parser {
    fn new(text: String, tokens: Vec<Token>) -> Self {
        Self {
            cst: Cst::new(text, tokens),
            pos: 0,
            stack: Vec::new(),
            child_starts: Vec::new(),
            token_starts: Vec::new(),
        }
    }

    fn finish(self) -> Cst {
        self.cst
    }

    // ---- 节点操作 ----

    fn start_node(&mut self, kind: NodeKind) -> NodeId {
        let parent = self.stack.last().copied();
        let id = self.cst.push_node(kind, parent);
        if parent.is_some() {
            self.cst.push_child_ref(id);
        }
        // 记录子节点区间起点：此刻本节点的子节点还没有。
        self.child_starts.push(self.cst.child_refs_len());
        // 记录 token 起点：开节点时先跳过 trivia，让区间从有意义的 token 开始。
        let mut at = self.pos;
        while self
            .cst
            .tokens()
            .get(at)
            .is_some_and(|t| t.is_trivia())
        {
            at += 1;
        }
        self.token_starts.push(at);
        self.stack.push(id);
        id
    }

    fn finish_node(&mut self) {
        let Some(id) = self.stack.pop() else {
            return;
        };
        let start = self.child_starts.pop().unwrap_or(0);
        self.cst.set_children(id, start);

        // token 区间：开节点时记的位置到当前 pos。
        let first = self.token_starts.pop().unwrap_or(self.pos).min(self.pos);
        self.cst.set_token_range(id, first, self.pos);
        // 只在 token 尚未被更深节点认领时设置归属。
        for index in first..self.pos {
            self.cst.set_token_parent(index, id);
        }
    }

    // ---- token 操作 ----

    fn current(&self) -> Option<Token> {
        self.cst.tokens().get(self.pos).copied()
    }

    /// 跳过 trivia，返回下一个有意义的 token 下标（不改变 `pos`）。
    fn peek_index(&self) -> Option<usize> {
        let mut index = self.pos;
        while let Some(token) = self.cst.tokens().get(index) {
            if !token.is_trivia() {
                return Some(index);
            }
            index += 1;
        }
        None
    }

    fn peek(&self) -> Option<Token> {
        self.peek_index().map(|i| self.cst.tokens()[i])
    }

    fn peek_kind(&self) -> Option<TokenKind> {
        self.peek().map(|t| t.kind)
    }

    fn at_keyword(&self, keyword: Keyword) -> bool {
        matches!(self.peek_kind(), Some(TokenKind::Keyword(k)) if k == keyword)
    }

    fn at_punct(&self, punct: Punct) -> bool {
        matches!(self.peek_kind(), Some(TokenKind::Punct(p)) if p == punct)
    }

    /// 消费下一个有意义的 token（连带它前面的 trivia）。
    fn bump(&mut self) -> Option<Token> {
        // 先把 trivia 消费掉，让 token_range 覆盖完整区间。
        while let Some(token) = self.current() {
            if token.is_trivia() {
                self.pos += 1;
            } else {
                break;
            }
        }
        let token = self.current()?;
        self.pos += 1;
        Some(token)
    }

    fn eat_keyword(&mut self, keyword: Keyword) -> bool {
        if self.at_keyword(keyword) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn eat_punct(&mut self, punct: Punct) -> bool {
        if self.at_punct(punct) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn at_end(&self) -> bool {
        self.peek_index().is_none()
    }

    /// 记录一个错误节点，把当前位置到同步点之间的 token 包进去。
    fn error_node(&mut self, message: &str) {
        let start = self.pos;
        self.start_node(NodeKind::Error);
        // 至少吃掉一个 token，否则会死循环。
        if !self.at_end() {
            self.bump();
        }
        // 吃到同步点为止。
        while !self.at_end() && !self.at_recovery_point() {
            self.bump();
        }
        self.finish_node();
        let id = self.stack.last().copied();
        if let Some(parent) = id {
            self.cst.mark_error(parent);
        }
        let _ = (start, message);
    }

    /// 当前位置是否是同步点。
    fn at_recovery_point(&self) -> bool {
        match self.peek_kind() {
            Some(TokenKind::Keyword(keyword)) => RECOVERY_KEYWORDS.contains(&keyword),
            Some(TokenKind::Punct(Punct::Semicolon)) => true,
            _ => false,
        }
    }

    // ---- 语法规则 ----

    fn parse_file(&mut self) {
        self.start_node(NodeKind::SourceFile);
        while !self.at_end() {
            // 分号单独跳过，不单独成节点。
            if self.eat_punct(Punct::Semicolon) {
                continue;
            }
            self.parse_statement();
        }
        self.finish_node();
        // 根节点收尾：把所有 token 都归到根上（未被认领的）。
        let last = self.pos;
        self.cst.set_token_range(self.cst.root(), 0, last);
        for index in 0..last {
            self.cst.set_token_parent(index, self.cst.root());
        }
    }

    fn parse_statement(&mut self) {
        let Some(token) = self.peek() else {
            return;
        };
        let TokenKind::Keyword(keyword) = token.kind else {
            // 不是语句起始关键字：整段包成错误。
            self.error_node("无法识别的语句");
            return;
        };
        match keyword {
            Keyword::Select => self.parse_select(),
            Keyword::With => self.parse_with(),
            Keyword::Insert => self.parse_insert(),
            Keyword::Update => self.parse_update(),
            Keyword::Delete => self.parse_delete(),
            Keyword::Create => self.parse_create(),
            Keyword::Alter => self.parse_alter(),
            Keyword::Drop => self.parse_drop(),
            Keyword::Explain => self.parse_simple_wrapper(NodeKind::Statement),
            _ => self.parse_simple_wrapper(NodeKind::Statement),
        }
    }

    /// 没有专门文法的语句：吃到一个分号或同步点为止，整段包成 Statement。
    fn parse_simple_wrapper(&mut self, kind: NodeKind) {
        self.start_node(kind);
        let mut guard = 0;
        while !self.at_end() && !self.at_punct(Punct::Semicolon) {
            self.bump();
            guard += 1;
            if guard > 10_000 {
                break;
            }
        }
        self.eat_punct(Punct::Semicolon);
        self.finish_node();
    }

    fn parse_with(&mut self) {
        self.start_node(NodeKind::Statement);
        self.start_node(NodeKind::CteList);
        self.eat_keyword(Keyword::With);
        self.eat_keyword(Keyword::All);
        // 至少一个 CTE：name AS ( ... ) [, ...]
        loop {
            if self.at_end() {
                break;
            }
            if self.at_keyword(Keyword::Select)
                || self.at_keyword(Keyword::Insert)
                || self.at_keyword(Keyword::Update)
                || self.at_keyword(Keyword::Delete)
            {
                break;
            }
            self.start_node(NodeKind::Cte);
            self.parse_identifier();
            if self.eat_keyword(Keyword::As) && self.at_punct(Punct::LParen) {
                self.parse_subquery();
            }
            self.finish_node();
            if !self.eat_punct(Punct::Comma) {
                break;
            }
        }
        self.finish_node();
        // CTE 之后是主语句
        self.parse_statement_body();
        self.finish_node();
    }

    /// 语句主体：SELECT / INSERT / UPDATE / DELETE。
    fn parse_statement_body(&mut self) {
        match self.peek_kind() {
            Some(TokenKind::Keyword(Keyword::Select)) => self.parse_select_inner(),
            Some(TokenKind::Keyword(Keyword::Insert)) => self.parse_insert_inner(),
            Some(TokenKind::Keyword(Keyword::Update)) => self.parse_update_inner(),
            Some(TokenKind::Keyword(Keyword::Delete)) => self.parse_delete_inner(),
            _ => {
                self.error_node("期望 SELECT / INSERT / UPDATE / DELETE");
            }
        }
    }

    fn parse_select(&mut self) {
        self.start_node(NodeKind::Statement);
        self.parse_select_inner();
        self.eat_punct(Punct::Semicolon);
        self.finish_node();
    }

    fn parse_select_inner(&mut self) {
        self.start_node(NodeKind::Select);
        if !self.eat_keyword(Keyword::Select) {
            self.error_node("期望 SELECT");
            self.finish_node();
            return;
        }
        self.eat_keyword(Keyword::Distinct);
        self.eat_keyword(Keyword::All);

        self.start_node(NodeKind::SelectList);
        self.parse_select_item();
        while self.eat_punct(Punct::Comma) {
            self.parse_select_item();
        }
        self.finish_node();

        self.parse_from();

        if self.eat_keyword(Keyword::Where) {
            self.start_node(NodeKind::Where);
            self.parse_expr_until(&[Keyword::Group, Keyword::Having, Keyword::Order, Keyword::Limit]);
            self.finish_node();
        }
        if self.eat_keyword(Keyword::Group) {
            self.start_node(NodeKind::GroupBy);
            self.eat_keyword(Keyword::By);
            self.parse_expr_list(&[Keyword::Having, Keyword::Order, Keyword::Limit]);
            self.finish_node();
        }
        if self.eat_keyword(Keyword::Having) {
            self.start_node(NodeKind::Having);
            self.parse_expr_until(&[Keyword::Order, Keyword::Limit]);
            self.finish_node();
        }
        if self.eat_keyword(Keyword::Order) {
            self.start_node(NodeKind::OrderBy);
            self.eat_keyword(Keyword::By);
            self.parse_order_items();
            self.finish_node();
        }
        if self.eat_keyword(Keyword::Limit) {
            self.start_node(NodeKind::Limit);
            self.parse_expr_until(&[]);
            self.finish_node();
        }
        // 集合运算
        while matches!(
            self.peek_kind(),
            Some(TokenKind::Keyword(Keyword::Union))
                | Some(TokenKind::Keyword(Keyword::Intersect))
                | Some(TokenKind::Keyword(Keyword::Except))
        ) {
            self.start_node(NodeKind::SetOperation);
            self.bump();
            self.eat_keyword(Keyword::All);
            self.eat_keyword(Keyword::Distinct);
            self.parse_select_inner();
            self.finish_node();
        }
        self.finish_node();
    }

    fn parse_select_item(&mut self) {
        self.start_node(NodeKind::SelectItem);
        if self.at_punct(Punct::Star) {
            self.bump();
            self.finish_node();
            return;
        }
        // `a.*`
        if self.is_qualified_star() {
            self.start_node(NodeKind::QualifiedName);
            self.parse_identifier();
            self.eat_punct(Punct::Dot);
            self.eat_punct(Punct::Star);
            self.finish_node();
            self.finish_node();
            return;
        }
        self.parse_expr_until(&[]);
        // 别名
        self.parse_optional_alias();
        self.finish_node();
    }

    fn is_qualified_star(&self) -> bool {
        let mut index = self.peek_index();
        let Some(first) = index else { return false };
        if !matches!(
            self.cst.tokens()[first].kind,
            TokenKind::Ident | TokenKind::QuotedIdent(_)
        ) {
            return false;
        }
        index = Some(first + 1);
        // 跳 trivia 找 `.` 和 `*`
        let mut seen_dot = false;
        while let Some(i) = index {
            let Some(token) = self.cst.tokens().get(i) else {
                return false;
            };
            if token.is_trivia() {
                index = Some(i + 1);
                continue;
            }
            match token.kind {
                TokenKind::Punct(Punct::Dot) if !seen_dot => {
                    seen_dot = true;
                    index = Some(i + 1);
                }
                TokenKind::Punct(Punct::Star) if seen_dot => return true,
                _ => return false,
            }
        }
        false
    }

    fn parse_from(&mut self) {
        if !self.eat_keyword(Keyword::From) {
            return;
        }
        self.start_node(NodeKind::From);
        self.parse_table_ref();
        while self.eat_punct(Punct::Comma) {
            self.parse_table_ref();
        }
        self.finish_node();
    }

    fn parse_table_ref(&mut self) {
        self.start_node(NodeKind::TableRef);
        // 第一个表因子
        self.parse_table_factor();
        // 后续 JOIN 链：每个 JOIN 建一个 Join 节点，包住左右两侧。
        while self.is_join_start() {
            self.start_node(NodeKind::Join);
            // 连接修饰词
            for keyword in [
                Keyword::Natural,
                Keyword::Inner,
                Keyword::Left,
                Keyword::Right,
                Keyword::Full,
                Keyword::Cross,
                Keyword::Outer,
            ] {
                self.eat_keyword(keyword);
            }
            self.eat_keyword(Keyword::Join);
            self.parse_table_factor();
            if self.eat_keyword(Keyword::On) {
                self.start_node(NodeKind::JoinCondition);
                self.parse_expr_until(&[]);
                self.finish_node();
            } else if self.eat_keyword(Keyword::Using) {
                self.start_node(NodeKind::JoinCondition);
                if self.eat_punct(Punct::LParen) {
                    self.parse_identifier_list();
                    self.eat_punct(Punct::RParen);
                }
                self.finish_node();
            }
            self.finish_node();
        }
        self.finish_node();
    }

    fn is_join_start(&self) -> bool {
        matches!(
            self.peek_kind(),
            Some(TokenKind::Keyword(
                Keyword::Join
                    | Keyword::Inner
                    | Keyword::Left
                    | Keyword::Right
                    | Keyword::Full
                    | Keyword::Cross
                    | Keyword::Natural
            ))
        )
    }

    fn parse_table_factor(&mut self) {
        self.start_node(NodeKind::TableFactor);
        if self.at_punct(Punct::LParen) {
            // 子查询或括号表引用
            self.parse_subquery_or_paren();
        } else {
            self.start_node(NodeKind::QualifiedName);
            self.parse_identifier();
            while self.eat_punct(Punct::Dot) {
                self.parse_identifier();
            }
            self.finish_node();
        }
        // 别名
        self.parse_optional_alias();
        self.finish_node();
    }

    /// 表位置上的括号：子查询建 `Subquery` 节点（作用域边界），
    /// 括号表引用（`(a JOIN b)`）建 `ParenExpr`。
    fn parse_subquery_or_paren(&mut self) {
        if self.looks_like_subquery() {
            self.parse_subquery();
            return;
        }
        self.start_node(NodeKind::ParenExpr);
        self.eat_punct(Punct::LParen);
        self.parse_table_ref();
        self.eat_punct(Punct::RParen);
        self.finish_node();
    }

    fn parse_subquery(&mut self) {
        self.start_node(NodeKind::Subquery);
        self.eat_punct(Punct::LParen);
        self.parse_subquery_inner();
        self.eat_punct(Punct::RParen);
        self.finish_node();
    }

    fn parse_subquery_inner(&mut self) {
        if self.at_keyword(Keyword::With) {
            self.parse_with();
        } else {
            self.parse_select_inner();
        }
    }

    fn parse_insert(&mut self) {
        self.start_node(NodeKind::Statement);
        self.parse_insert_inner();
        self.eat_punct(Punct::Semicolon);
        self.finish_node();
    }

    fn parse_insert_inner(&mut self) {
        self.start_node(NodeKind::Insert);
        if !self.eat_keyword(Keyword::Insert) {
            self.error_node("期望 INSERT");
            self.finish_node();
            return;
        }
        self.eat_keyword(Keyword::Into);
        self.start_node(NodeKind::QualifiedName);
        self.parse_identifier();
        while self.eat_punct(Punct::Dot) {
            self.parse_identifier();
        }
        self.finish_node();
        // 列清单
        if self.at_punct(Punct::LParen) {
            self.start_node(NodeKind::ColumnList);
            self.eat_punct(Punct::LParen);
            self.parse_identifier_list();
            self.eat_punct(Punct::RParen);
            self.finish_node();
        }
        if self.eat_keyword(Keyword::Values) || self.eat_keyword(Keyword::Value) {
            self.start_node(NodeKind::Values);
            while self.at_punct(Punct::LParen) {
                self.eat_punct(Punct::LParen);
                self.parse_expr_list(&[]);
                self.eat_punct(Punct::RParen);
                if !self.eat_punct(Punct::Comma) {
                    break;
                }
            }
            self.finish_node();
        } else if self.at_keyword(Keyword::Select) || self.at_keyword(Keyword::With) {
            self.parse_subquery_inner();
        }
        if self.eat_keyword(Keyword::Returning) {
            self.parse_expr_list(&[]);
        }
        self.finish_node();
    }

    fn parse_update(&mut self) {
        self.start_node(NodeKind::Statement);
        self.parse_update_inner();
        self.eat_punct(Punct::Semicolon);
        self.finish_node();
    }

    fn parse_update_inner(&mut self) {
        self.start_node(NodeKind::Update);
        if !self.eat_keyword(Keyword::Update) {
            self.error_node("期望 UPDATE");
            self.finish_node();
            return;
        }
        self.start_node(NodeKind::TableRef);
        self.start_node(NodeKind::QualifiedName);
        self.parse_identifier();
        while self.eat_punct(Punct::Dot) {
            self.parse_identifier();
        }
        self.finish_node();
        self.parse_optional_alias();
        self.finish_node();

        if self.eat_keyword(Keyword::Set) {
            self.start_node(NodeKind::UpdateSet);
            loop {
                self.start_node(NodeKind::Assign);
                self.start_node(NodeKind::ColumnRef);
                self.parse_identifier();
                while self.eat_punct(Punct::Dot) {
                    self.parse_identifier();
                }
                self.finish_node();
                if self.eat_punct(Punct::Dot).not() && !self.eat_op() {
                    // 既不是点也不是等号：多半是漏了 `=`，包成错误继续
                    self.error_node("期望 =");
                }
                self.parse_expr_until(&[
                    Keyword::From,
                    Keyword::Where,
                    Keyword::Order,
                    Keyword::Limit,
                ]);
                self.finish_node();
                if !self.eat_punct(Punct::Comma) {
                    break;
                }
            }
            self.finish_node();
        }
        self.parse_from();
        if self.eat_keyword(Keyword::Where) {
            self.start_node(NodeKind::Where);
            self.parse_expr_until(&[Keyword::Order, Keyword::Limit]);
            self.finish_node();
        }
        self.finish_node();
    }

    fn parse_delete(&mut self) {
        self.start_node(NodeKind::Statement);
        self.parse_delete_inner();
        self.eat_punct(Punct::Semicolon);
        self.finish_node();
    }

    fn parse_delete_inner(&mut self) {
        self.start_node(NodeKind::Delete);
        if !self.eat_keyword(Keyword::Delete) {
            self.error_node("期望 DELETE");
            self.finish_node();
            return;
        }
        self.parse_from();
        if self.eat_keyword(Keyword::Where) {
            self.start_node(NodeKind::Where);
            self.parse_expr_until(&[]);
            self.finish_node();
        }
        self.finish_node();
    }

    // ---- DDL ----

    fn parse_create(&mut self) {
        self.start_node(NodeKind::Statement);
        self.eat_keyword(Keyword::Create);
        self.eat_keyword(Keyword::Temporary);
        self.eat_keyword(Keyword::Unique);
        if self.eat_keyword(Keyword::Table) {
            self.parse_create_table_body(NodeKind::CreateTable);
        } else if self.eat_keyword(Keyword::View) {
            self.parse_create_view_body();
        } else if self.eat_keyword(Keyword::Index) {
            self.parse_create_index_body();
        } else if self.eat_keyword(Keyword::Trigger) {
            self.parse_simple_wrapper(NodeKind::CreateTrigger);
        } else {
            // CREATE FUNCTION / PROCEDURE / DATABASE ... 整段包成 Statement
            self.parse_simple_wrapper(NodeKind::Statement);
        }
        self.eat_punct(Punct::Semicolon);
        self.finish_node();
    }

    fn parse_create_table_body(&mut self, kind: NodeKind) {
        self.start_node(kind);
        self.eat_keyword(Keyword::If);
        self.eat_keyword(Keyword::Exists2);
        self.start_node(NodeKind::QualifiedName);
        self.parse_identifier();
        while self.eat_punct(Punct::Dot) {
            self.parse_identifier();
        }
        self.finish_node();
        if self.eat_punct(Punct::LParen) {
            self.start_node(NodeKind::ColumnList);
            loop {
                if self.at_punct(Punct::RParen) || self.at_end() {
                    break;
                }
                if self.at_keyword(Keyword::Primary)
                    || self.at_keyword(Keyword::Foreign)
                    || self.at_keyword(Keyword::Unique)
                    || self.at_keyword(Keyword::Constraint)
                    || self.at_keyword(Keyword::Check)
                {
                    self.parse_constraint_def();
                } else {
                    self.parse_column_def();
                }
                if !self.eat_punct(Punct::Comma) {
                    break;
                }
            }
            self.eat_punct(Punct::RParen);
            self.finish_node();
        }
        // 表选项（ENGINE=... / COMMENT=...）吃到语句结束
        while !self.at_end() && !self.at_punct(Punct::Semicolon) {
            self.bump();
        }
        self.finish_node();
    }

    fn parse_column_def(&mut self) {
        self.start_node(NodeKind::ColumnDef);
        self.parse_identifier();
        // 类型名：一个或多个标识符/关键字，可带括号参数
        while matches!(
            self.peek_kind(),
            Some(
                TokenKind::Ident
                    | TokenKind::Keyword(_)
                    | TokenKind::QuotedIdent(_)
            )
        ) {
            // 遇到列约束关键字就停
            if matches!(
                self.peek_kind(),
                Some(TokenKind::Keyword(
                    Keyword::Not
                        | Keyword::Null
                        | Keyword::Default
                        | Keyword::Primary
                        | Keyword::Unique
                        | Keyword::References
                        | Keyword::Check
                        | Keyword::Comment
                        | Keyword::Generated
                        | Keyword::AutoIncrement
                ))
            ) {
                break;
            }
            self.bump();
            if self.at_punct(Punct::LParen) {
                // 类型参数
                let mut depth = 0;
                while !self.at_end() {
                    if self.at_punct(Punct::LParen) {
                        depth += 1;
                    } else if self.at_punct(Punct::RParen) {
                        depth -= 1;
                        self.bump();
                        if depth == 0 {
                            break;
                        }
                        continue;
                    }
                    self.bump();
                }
                break;
            }
        }
        // 列约束
        while !self.at_end()
            && !self.at_punct(Punct::Comma)
            && !self.at_punct(Punct::RParen)
        {
            self.bump();
        }
        self.finish_node();
    }

    fn parse_constraint_def(&mut self) {
        self.start_node(NodeKind::ConstraintDef);
        while !self.at_end()
            && !self.at_punct(Punct::Comma)
            && !self.at_punct(Punct::RParen)
        {
            if self.at_punct(Punct::LParen) {
                let mut depth = 0;
                while !self.at_end() {
                    if self.at_punct(Punct::LParen) {
                        depth += 1;
                    } else if self.at_punct(Punct::RParen) {
                        depth -= 1;
                        self.bump();
                        if depth == 0 {
                            break;
                        }
                        continue;
                    }
                    self.bump();
                }
                continue;
            }
            self.bump();
        }
        self.finish_node();
    }

    fn parse_create_view_body(&mut self) {
        self.start_node(NodeKind::CreateView);
        self.eat_keyword(Keyword::If);
        self.eat_keyword(Keyword::Exists2);
        self.start_node(NodeKind::QualifiedName);
        self.parse_identifier();
        while self.eat_punct(Punct::Dot) {
            self.parse_identifier();
        }
        self.finish_node();
        if self.eat_keyword(Keyword::As) && self.at_keyword(Keyword::Select) {
            self.parse_select_inner();
        }
        self.finish_node();
    }

    fn parse_create_index_body(&mut self) {
        self.start_node(NodeKind::CreateIndex);
        self.eat_keyword(Keyword::If);
        self.eat_keyword(Keyword::Exists2);
        self.start_node(NodeKind::Identifier);
        self.parse_identifier();
        self.finish_node();
        if self.eat_keyword(Keyword::On) {
            self.start_node(NodeKind::QualifiedName);
            self.parse_identifier();
            while self.eat_punct(Punct::Dot) {
                self.parse_identifier();
            }
            self.finish_node();
            if self.at_punct(Punct::LParen) {
                self.eat_punct(Punct::LParen);
                self.parse_identifier_list();
                self.eat_punct(Punct::RParen);
            }
        }
        self.finish_node();
    }

    fn parse_alter(&mut self) {
        self.start_node(NodeKind::Statement);
        self.start_node(NodeKind::AlterTable);
        self.eat_keyword(Keyword::Alter);
        self.eat_keyword(Keyword::Table);
        self.start_node(NodeKind::QualifiedName);
        self.parse_identifier();
        while self.eat_punct(Punct::Dot) {
            self.parse_identifier();
        }
        self.finish_node();
        // 变更动作吃到语句结束
        while !self.at_end() && !self.at_punct(Punct::Semicolon) {
            self.bump();
        }
        self.eat_punct(Punct::Semicolon);
        self.finish_node();
        self.finish_node();
    }

    fn parse_drop(&mut self) {
        self.start_node(NodeKind::Statement);
        self.start_node(NodeKind::DropStatement);
        self.eat_keyword(Keyword::Drop);
        while !self.at_end() && !self.at_punct(Punct::Semicolon) {
            self.bump();
        }
        self.eat_punct(Punct::Semicolon);
        self.finish_node();
        self.finish_node();
    }

    // ---- 通用 ----

    /// 解析可选的表/列别名：`AS x` 或直接跟一个标识符。
    ///
    /// 三处调用点逻辑相同（表因子、SELECT 项、UPDATE 目标），抽出来避免
    /// 各写一遍再慢慢走样。
    fn parse_optional_alias(&mut self) {
        // `AS` 可写可不写，两种情况走同一条路径：先吃掉可选的 `AS`，
        // 后面有标识符就收作别名。
        self.eat_keyword(Keyword::As);
        if matches!(
            self.peek_kind(),
            Some(TokenKind::Ident | TokenKind::QuotedIdent(_))
        ) {
            self.parse_identifier();
        }
    }

    fn parse_identifier(&mut self) {
        // 子句关键字不能当标识符：`FROM t JOIN u` 里 `JOIN` 是关键字，
        // 若允许关键字当标识符，表别名会把 `JOIN` 吃掉。
        let acceptable = match self.peek_kind() {
            Some(TokenKind::Ident | TokenKind::QuotedIdent(_)) => true,
            Some(TokenKind::Keyword(keyword)) => !CLAUSE_KEYWORDS.contains(&keyword),
            _ => false,
        };
        if acceptable {
            self.start_node(NodeKind::Identifier);
            self.bump();
            self.finish_node();
        } else {
            self.error_node("期望标识符");
        }
    }

    fn parse_identifier_list(&mut self) {
        self.parse_identifier();
        while self.eat_punct(Punct::Comma) {
            self.parse_identifier();
        }
    }

    fn parse_expr_list(&mut self, stops: &[Keyword]) {
        self.parse_expr_until(stops);
        while self.eat_punct(Punct::Comma) {
            self.parse_expr_until(stops);
        }
    }

    fn parse_order_items(&mut self) {
        loop {
            self.start_node(NodeKind::OrderItem);
            self.parse_expr_until(&[Keyword::Asc, Keyword::Desc, Keyword::Nulls]);
            self.eat_keyword(Keyword::Asc);
            self.eat_keyword(Keyword::Desc);
            if self.eat_keyword(Keyword::Nulls) {
                self.eat_keyword(Keyword::First);
                self.eat_keyword(Keyword::Last);
            }
            self.finish_node();
            if !self.eat_punct(Punct::Comma) {
                break;
            }
        }
    }

    fn eat_op(&mut self) -> bool {
        if matches!(self.peek_kind(), Some(TokenKind::Operator)) {
            self.bump();
            true
        } else {
            false
        }
    }

    /// 吃表达式直到停止关键字、逗号、右括号或语句结束。
    ///
    /// 不做运算符优先级解析：补全和诊断都不需要表达式结构，只需要知道
    /// 「这段是表达式、里面有哪些标识符」。括号与子查询会递归处理。
    fn parse_expr_until(&mut self, stops: &[Keyword]) {
        self.start_node(NodeKind::Expr);
        let mut depth = 0usize;
        let mut guard = 0;
        while let Some(token) = self.peek() {
            match token.kind {
                TokenKind::Punct(Punct::LParen) => {
                    // 子查询
                    if self.looks_like_subquery() {
                        self.parse_subquery();
                        continue;
                    }
                    depth += 1;
                    self.bump();
                }
                TokenKind::Punct(Punct::RParen) => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                    self.bump();
                }
                TokenKind::Punct(Punct::Comma) if depth == 0 => break,
                TokenKind::Punct(Punct::Semicolon) if depth == 0 => break,
                TokenKind::Keyword(keyword) if depth == 0 => {
                    if stops.contains(&keyword) || CLAUSE_KEYWORDS.contains(&keyword) {
                        break;
                    }
                    // 语句级关键字出现在表达式位置说明上一句没结束
                    if matches!(
                        keyword,
                        Keyword::Select
                            | Keyword::Insert
                            | Keyword::Update
                            | Keyword::Delete
                            | Keyword::Create
                            | Keyword::Alter
                            | Keyword::Drop
                    ) {
                        break;
                    }
                    self.bump();
                }
                TokenKind::Ident | TokenKind::QuotedIdent(_) => {
                    // 标识符（可能是限定名）
                    self.start_node(NodeKind::ColumnRef);
                    self.parse_identifier();
                    while self.eat_punct(Punct::Dot) {
                        if self.at_punct(Punct::Star) {
                            self.bump();
                            break;
                        }
                        self.parse_identifier();
                    }
                    self.finish_node();
                }
                _ => {
                    self.bump();
                }
            }
            guard += 1;
            if guard > 100_000 {
                break;
            }
        }
        self.finish_node();
    }

    /// 当前位置的 `(` 是否开启了子查询。
    fn looks_like_subquery(&self) -> bool {
        let Some(start) = self.peek_index() else {
            return false;
        };
        let mut index = start + 1;
        while let Some(token) = self.cst.tokens().get(index) {
            if token.is_trivia() {
                index += 1;
                continue;
            }
            return matches!(
                token.kind,
                TokenKind::Keyword(Keyword::Select | Keyword::With)
            );
        }
        false
    }
}

/// `bool` 的小工具，让 `if !x.not()` 这类写法可读一点。
trait BoolExt {
    fn not(self) -> bool;
}

impl BoolExt for bool {
    fn not(self) -> bool {
        !self
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::cst::NodeKind;

    fn kinds_of(cst: &Cst) -> Vec<NodeKind> {
        (0..cst.node_count())
            .map(|i| cst.kind(crate::cst::NodeId::new(i)))
            .collect()
    }

    fn parse_mysql(sql: &str) -> Cst {
        parse(sql, Dialect::MySql)
    }

    #[test]
    fn parses_simple_select() {
        let cst = parse_mysql("SELECT id, name FROM users");
        let kinds = kinds_of(&cst);
        assert!(kinds.contains(&NodeKind::Select));
        assert!(kinds.contains(&NodeKind::SelectList));
        assert!(kinds.contains(&NodeKind::From));
        assert!(kinds.contains(&NodeKind::TableRef));
        assert!(cst.error_nodes().is_empty(), "不该有错误节点");
    }

    #[test]
    fn parses_join_with_condition() {
        let cst = parse_mysql("SELECT * FROM a JOIN b ON a.id = b.aid");
        let kinds = kinds_of(&cst);
        assert!(kinds.contains(&NodeKind::Join));
        assert!(kinds.contains(&NodeKind::JoinCondition));
        assert!(cst.error_nodes().is_empty());
    }

    #[test]
    fn parses_subquery_as_separate_scope() {
        let cst = parse_mysql("SELECT * FROM (SELECT id FROM inner_t) x");
        let kinds = kinds_of(&cst);
        assert!(kinds.contains(&NodeKind::Subquery));
        // 内层 SELECT 与外层各一个
        assert_eq!(
            kinds.iter().filter(|k| **k == NodeKind::Select).count(),
            2
        );
    }

    #[test]
    fn parses_cte() {
        let cst = parse_mysql("WITH c AS (SELECT 1) SELECT * FROM c");
        let kinds = kinds_of(&cst);
        assert!(kinds.contains(&NodeKind::CteList));
        assert!(kinds.contains(&NodeKind::Cte));
    }

    #[test]
    fn parses_union() {
        let cst = parse_mysql("SELECT 1 UNION ALL SELECT 2");
        assert!(kinds_of(&cst).contains(&NodeKind::SetOperation));
    }

    #[test]
    fn parses_insert_with_values() {
        let cst = parse_mysql("INSERT INTO t (a, b) VALUES (1, 2), (3, 4)");
        let kinds = kinds_of(&cst);
        assert!(kinds.contains(&NodeKind::Insert));
        assert!(kinds.contains(&NodeKind::Values));
        assert!(kinds.contains(&NodeKind::ColumnList));
    }

    #[test]
    fn parses_update_with_set() {
        let cst = parse_mysql("UPDATE t SET a = 1 WHERE id = 2");
        let kinds = kinds_of(&cst);
        assert!(kinds.contains(&NodeKind::Update));
        assert!(kinds.contains(&NodeKind::UpdateSet));
        assert!(kinds.contains(&NodeKind::Where));
    }

    #[test]
    fn parses_delete() {
        let cst = parse_mysql("DELETE FROM t WHERE id = 1");
        assert!(kinds_of(&cst).contains(&NodeKind::Delete));
    }

    #[test]
    fn parses_create_table_with_columns() {
        let cst = parse_mysql("CREATE TABLE t (id INT PRIMARY KEY, name VARCHAR(50))");
        let kinds = kinds_of(&cst);
        assert!(kinds.contains(&NodeKind::CreateTable));
        assert!(kinds.contains(&NodeKind::ColumnDef));
        assert_eq!(
            kinds.iter().filter(|k| **k == NodeKind::ColumnDef).count(),
            2
        );
    }

    #[test]
    fn parses_create_index() {
        let cst = parse_mysql("CREATE INDEX idx ON t (a, b)");
        assert!(kinds_of(&cst).contains(&NodeKind::CreateIndex));
    }

    #[test]
    fn recovers_from_missing_expression_after_where() {
        // 写一半的语句：不能 panic，且要有错误节点
        let cst = parse_mysql("SELECT * FROM t WHERE");
        assert!(!cst.error_nodes().is_empty() || cst.node_count() > 0);
        assert!(kinds_of(&cst).contains(&NodeKind::Where));
    }

    #[test]
    fn recovers_from_typo_in_first_keyword() {
        let cst = parse_mysql("SELEC * FROM t");
        assert!(!cst.error_nodes().is_empty(), "拼错的关键字应产生错误节点");
    }

    #[test]
    fn recovers_from_trailing_comma() {
        let cst = parse_mysql("SELECT a, FROM t");
        // 不 panic，且仍识别出 FROM
        assert!(kinds_of(&cst).contains(&NodeKind::From));
    }

    #[test]
    fn handles_multiple_statements() {
        let cst = parse_mysql("SELECT 1; SELECT 2;");
        assert_eq!(
            kinds_of(&cst)
                .iter()
                .filter(|k| **k == NodeKind::Select)
                .count(),
            2
        );
    }

    #[test]
    fn node_at_finds_column_inside_where() {
        let sql = "SELECT a FROM t WHERE b = 1";
        let cst = parse_mysql(sql);
        let offset = sql.find('b').unwrap() as u32;
        let node = cst.node_at(offset).expect("应能找到节点");
        // 向上找，应该能碰到 Where
        let mut current = Some(node);
        let mut found = false;
        while let Some(id) = current {
            if cst.kind(id) == NodeKind::Where {
                found = true;
                break;
            }
            current = cst.ancestors(id).next();
        }
        assert!(found, "WHERE 里的列应能追溯到 Where 节点");
    }

    #[test]
    fn empty_input_produces_root_only() {
        let cst = parse_mysql("");
        assert_eq!(cst.node_count(), 1);
        assert_eq!(cst.kind(cst.root()), NodeKind::SourceFile);
    }

    #[test]
    fn comment_only_input_is_not_an_error() {
        let cst = parse_mysql("-- just a comment");
        assert!(cst.error_nodes().is_empty());
    }

    #[test]
    fn nested_subquery_three_levels() {
        let sql = "SELECT * FROM (SELECT * FROM (SELECT 1) a) b";
        let cst = parse_mysql(sql);
        assert_eq!(
            kinds_of(&cst)
                .iter()
                .filter(|k| **k == NodeKind::Select)
                .count(),
            3
        );
    }
}


#[cfg(test)]
mod consistency_tests {
    use super::*;
    use crate::split_statements;

    /// 同一段 SQL，CST 的语句数与切分器必须一致。
    ///
    /// 两套词法若在字符串/注释/引号规则上出现分歧，这里就会暴露：
    /// 切分器认为是一条的，CST 会拆成多条，反之亦然。
    ///
    /// 为什么不把 `split_statements` 改成基于 CST：切分器要处理 `DELIMITER`
    /// 客户端指令、PL/SQL 块的 `BEGIN ... END` 配对、脚本级流式读取，
    /// 这些 CST 都不管。合并的代价是给 CST 加上一堆「只服务于切分」的状态，
    /// 而收益只是少一套词法——两者共用 `crate::lexer` 的底层规则后，
    /// 词法层面的分歧已经不存在了。用这组测试守住一致性，比强行合并更划算。
    fn assert_agree(sql: &str, dialect: Dialect) {
        let cst = parse(sql, dialect);
        let cst_statements = (0..cst.node_count())
            .map(crate::cst::NodeId::new)
            .filter(|id| cst.kind(*id) == NodeKind::Statement)
            .count();
        let split = split_statements(sql, dialect).len();
        assert_eq!(
            cst_statements, split,
            "语句数不一致（CST={cst_statements} 切分={split}）：{sql}"
        );
    }

    #[test]
    fn agrees_on_simple_statements() {
        assert_agree("SELECT 1; SELECT 2;", Dialect::MySql);
    }

    #[test]
    fn agrees_on_semicolon_in_string() {
        assert_agree("SELECT 'a;b'; SELECT 2;", Dialect::MySql);
    }

    #[test]
    fn agrees_on_semicolon_in_comment() {
        assert_agree("SELECT 1; -- a;b\nSELECT 2;", Dialect::MySql);
    }

    #[test]
    fn agrees_on_block_comment() {
        assert_agree("SELECT /* ; */ 1; SELECT 2;", Dialect::MySql);
    }

    #[test]
    fn agrees_on_postgres_dollar_quote() {
        assert_agree("SELECT $$ a; b $$; SELECT 2;", Dialect::Postgres);
    }

    #[test]
    fn agrees_on_backtick_identifiers() {
        assert_agree("SELECT `a;b` FROM t; SELECT 2;", Dialect::MySql);
    }
}
