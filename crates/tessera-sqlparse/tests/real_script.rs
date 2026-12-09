//! 用真实迁移脚本的形态做回归：整段注释（含注释掉的语句）不能变成语句。
//!
//! 故障现场：ClickHouse 迁移脚本末尾是「回滚（如需）」的整段注释，
//! 编辑器执行时被当成一条语句下发，服务端剥成空串后报
//! `Code: 62. DB::Exception: Empty query. (SYNTAX_ERROR)`。

use tessera_sqlparse::{split_statements, Dialect, StatementKind};

const SCRIPT: &str = r#"-- sql/v3.0.0/3.0.0_clickhouse_provider_model_id.sql
-- token_usage 新增 provider_model_id 列 —— 对应 REQ-0049
-- ============================================================

SELECT database, table, name, type
FROM system.columns
WHERE database = 'kld_ai_metrics'
  AND table = 'token_usage'
  AND name IN ('provider_id', 'model_id', 'provider_model_id');

ALTER TABLE kld_ai_metrics.token_usage
    ADD COLUMN IF NOT EXISTS provider_model_id Int DEFAULT 0
    COMMENT '供应源模型ID → MySQL provider_model.id（0=未记录/历史行）';

SELECT name, type, default_kind, default_expression, comment
FROM system.columns
WHERE database = 'kld_ai_metrics'
  AND table = 'token_usage'
  AND name = 'provider_model_id';

-- SELECT timestamp, model, provider_id, provider_model_id, total_tokens
-- FROM kld_ai_metrics.token_usage
-- WHERE provider_id > 0
-- ORDER BY timestamp DESC
-- LIMIT 20;

-- SELECT
--     provider_id,
--     provider_model_id,
--     sum(total_tokens) AS tok
-- FROM kld_ai_metrics.token_usage
-- WHERE model_id = 1
-- GROUP BY provider_id, provider_model_id;

-- ───────────────────────────────────────────────────────────
-- 回滚（如需）：
--   先回滚插件（列清单移除 provider_model_id），再删列。
--   直接删列会让新插件的 INSERT 报错。
-- ───────────────────────────────────────────────────────────
-- ALTER TABLE kld_ai_metrics.token_usage DROP COLUMN IF EXISTS provider_model_id;
"#;

#[test]
fn migration_script_yields_only_real_statements() {
    let statements = split_statements(SCRIPT, Dialect::ClickHouse);
    assert_eq!(statements.len(), 3, "只有 3 条真语句，注释段不能算");

    assert_eq!(statements[0].kind, StatementKind::Query);
    assert!(statements[0].sql.contains("system.columns"));

    assert_eq!(statements[1].kind, StatementKind::Ddl);
    assert!(statements[1].sql.starts_with("ALTER TABLE"));
    assert!(
        statements[1].sql.contains("COMMENT '供应源模型ID → MySQL provider_model.id（0=未记录/历史行）'"),
        "中文字符串字面量必须原样保留"
    );

    assert_eq!(statements[2].kind, StatementKind::Query);

    // 关键回归点：没有任何一条语句是「剥掉注释后为空」的。
    for statement in &statements {
        let code = tessera_sqlparse::code_only(&statement.sql, Dialect::ClickHouse);
        assert!(
            !code.trim().is_empty(),
            "第 {} 行的语句剥完注释是空的，会被服务端报 Empty query",
            statement.start_line
        );
    }
}

/// 末尾整段注释单独执行时，应当一条语句都不产出（而不是产出一条空语句）。
#[test]
fn trailing_comment_block_alone_produces_nothing() {
    let tail = r#"-- ───────────────────────────────────────────────────────────
-- 回滚（如需）：
--   先回滚插件（列清单移除 provider_model_id），再删列。
-- ───────────────────────────────────────────────────────────
-- ALTER TABLE kld_ai_metrics.token_usage DROP COLUMN IF EXISTS provider_model_id;
"#;
    assert!(split_statements(tail, Dialect::ClickHouse).is_empty());
}
