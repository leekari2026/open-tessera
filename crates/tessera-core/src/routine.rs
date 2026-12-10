//! 函数 / 存储过程的目录与源码。
//!
//! 目前只有 PostgreSQL 实现（调试器依赖它的 `pg_proc`），但类型放在 core：
//! 桌面端和前端按这些类型工作，不直接依赖某个驱动。

/// 函数还是存储过程。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoutineKind {
    Function,
    Procedure,
}

impl RoutineKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RoutineKind::Function => "function",
            RoutineKind::Procedure => "procedure",
        }
    }
}

/// 目录里的一条函数 / 存储过程。
#[derive(Debug, Clone, PartialEq)]
pub struct RoutineInfo {
    pub name: String,
    /// 驱动内唯一标识，用于取源码。
    ///
    /// PostgreSQL 用 `oid` 的十进制串；MySQL 同一库里函数和过程是两个命名
    /// 空间，用 `function:name` / `procedure:name`。
    pub key: String,
    pub kind: RoutineKind,
    /// 实现语言（`plpgsql` / `sql` …）。只有 `plpgsql` 可以逐行调试。
    pub language: String,
    /// 输入参数签名，例如 `a integer, b text`。
    pub arguments: String,
    /// 返回类型；存储过程没有。
    pub return_type: Option<String>,
    pub comment: Option<String>,
    /// 服务器上的对象 id（PostgreSQL 的 `pg_proc.oid`）。MySQL 没有对应概念，为 0。
    pub oid: u64,
}

/// 函数 / 存储过程的源码。
#[derive(Debug, Clone, PartialEq)]
pub struct RoutineSource {
    /// 完整的定义语句（`CREATE OR REPLACE FUNCTION …`），用于显示和复制。
    pub ddl: String,
    /// 函数体正文（PostgreSQL 的 `prosrc`）。调试器的行号以它为准：第 1 行是正文的第一行。
    pub body: String,
    /// 正文第一行在 `ddl` 里是第几行（从 0 数），即 `ddl 行号 = body_line_offset + 调试行号`。
    pub body_line_offset: usize,
}

/// 统一换行符：服务端可能原样保存了从 Windows 客户端粘贴进去的 `\r\n`。
pub fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// 找出函数体在完整定义里从哪一行开始。
///
/// 定义语句的头部（`CREATE … AS $function$`）占若干行，正文紧跟在美元引用的
/// 开头之后。把正文原样在定义里定位一次，数一数前面有几个换行即可；
/// 正文第一个字符与 `AS $…$` 在同一行时，那一行就是正文的第 1 行。
///
/// 取最后一次出现的位置：正文在定义的最后，头部里即使出现同样的文字
/// （比如某个默认值表达式）也不会被当成正文。定位不到（服务端改写过正文）时
/// 退回经验值：以 `AS $` 开头的最后一行的行号。
pub fn body_line_offset(ddl: &str, body: &str) -> usize {
    let ddl = normalize_newlines(ddl);
    let body = normalize_newlines(body);
    if !body.trim().is_empty() {
        if let Some(position) = ddl.rfind(body.as_str()) {
            return count_lines(&ddl[..position]);
        }
    }
    let lines: Vec<&str> = ddl.lines().collect();
    let fallback = lines
        .iter()
        .rposition(|line| line.trim_start().starts_with("AS $"))
        .map(|index| index + 1);
    fallback.unwrap_or_else(|| count_lines(&ddl))
}

fn count_lines(text: &str) -> usize {
    text.bytes().filter(|byte| *byte == b'\n').count()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DDL: &str = "CREATE OR REPLACE FUNCTION public.add(a integer, b integer)\n \
                       RETURNS integer\n LANGUAGE plpgsql\nAS $function$\nBEGIN\n  \
                       RETURN a + b;\nEND;\n$function$\n";

    #[test]
    fn body_starts_after_the_dollar_quote_header() {
        let body = "BEGIN\n  RETURN a + b;\nEND;\n";
        assert_eq!(body_line_offset(DDL, body), 4);
    }

    #[test]
    fn body_on_the_same_line_as_the_dollar_quote() {
        let ddl = "CREATE FUNCTION public.one() RETURNS integer LANGUAGE sql AS $x$SELECT 1;$x$";
        assert_eq!(body_line_offset(ddl, "SELECT 1;"), 0);
    }

    #[test]
    fn crlf_in_either_side_does_not_shift_the_offset() {
        let ddl = DDL.replace('\n', "\r\n");
        assert_eq!(body_line_offset(&ddl, "BEGIN\r\n  RETURN a + b;\r\nEND;\r\n"), 4);
    }

    #[test]
    fn earlier_mention_of_the_body_text_does_not_win() {
        // 头部的默认值里出现了与正文相同的文字：正文在定义的最后，取最后一次出现的位置。
        let ddl = "CREATE FUNCTION public.f(a text DEFAULT 'SELECT 1') RETURNS text LANGUAGE sql\n\
                   AS $x$SELECT 1;$x$";
        assert_eq!(body_line_offset(ddl, "SELECT 1;"), 1);
    }

    #[test]
    fn missing_body_falls_back_to_the_last_dollar_quote_line() {
        assert_eq!(body_line_offset(DDL, ""), 4);
        assert_eq!(body_line_offset("SELECT 1", ""), 0);
    }
}
