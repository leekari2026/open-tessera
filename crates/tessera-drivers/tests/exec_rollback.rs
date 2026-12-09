//! 「语句失败时回滚 / 提交」设置在真实 MySQL 与 PostgreSQL 上的行为。
//!
//! `ScriptProcessor` 的单元测试用 FakeConnection 覆盖了分支；这里验证真实
//! 服务端事务确实按设置提交或回滚，避免「设置只在测试替身上生效」。

mod common;

use tessera_core::{
    CommitType, Connection, ErrorHandling, ExecOptions, QueryOptions, ScriptProcessor,
};

fn table_name() -> String {
    format!("exec_rollback_{}", std::process::id())
}

fn scalar(conn: &mut dyn Connection, sql: &str) -> String {
    let result = conn
        .query_with(sql, QueryOptions { max_rows: 1 })
        .unwrap_or_else(|error| panic!("查询失败：{error}\n{sql}"));
    result
        .rows
        .first()
        .and_then(|row| row.first())
        .map(tessera_core::Value::display)
        .unwrap_or_default()
}

fn run_case(conn: &mut dyn Connection, table: &str) {
    for sql in [
        format!("DROP TABLE IF EXISTS {table}"),
        format!("CREATE TABLE {table} (id INT PRIMARY KEY, v VARCHAR(20))"),
    ] {
        conn.query_with(&sql, QueryOptions { max_rows: 1 })
            .unwrap_or_else(|error| panic!("准备失败：{error}\n{sql}"));
    }

    let insert_one = format!("INSERT INTO {table} VALUES (1, 'first')");
    let duplicate = format!("INSERT INTO {table} VALUES (1, 'dup')");
    let insert_three = format!("INSERT INTO {table} VALUES (2, 'third')");
    let statements = vec![insert_one.clone(), duplicate.clone(), insert_three.clone()];

    // NoCommit 约定由会话层先开事务（见 `begin_if_manual`），
    // ScriptProcessor 只在事务内执行并按策略提交/回滚。
    conn.begin().expect("开启事务");
    // 停止并回滚：第一条插入必须消失。
    let outcome = ScriptProcessor::new(
        conn,
        ExecOptions {
            error_handling: ErrorHandling::StopRollback,
            commit_type: CommitType::NoCommit,
            max_rows: 1,
            statement_timeout: None,
        },
    )
    .run(&statements, |_| {}, || false);
    assert_eq!(outcome.executed, 1, "第二条失败后应停止");
    assert_eq!(outcome.failures.len(), 1);
    assert!(outcome.rolled_back, "StopRollback 应回滚：{outcome:?}");
    let count = scalar(conn, &format!("SELECT COUNT(*) FROM {table}"));
    assert_eq!(count, "0", "回滚后表应为空，实际 {count}");

    // 停止并提交：第一条插入保留，第三条不执行。
    conn.begin().expect("开启事务");
    let outcome = ScriptProcessor::new(
        conn,
        ExecOptions {
            error_handling: ErrorHandling::StopCommit,
            commit_type: CommitType::NoCommit,
            max_rows: 1,
            statement_timeout: None,
        },
    )
    .run(&statements, |_| {}, || false);
    assert_eq!(outcome.executed, 1);
    assert!(outcome.committed, "StopCommit 应提交：{outcome:?}");
    let count = scalar(conn, &format!("SELECT COUNT(*) FROM {table}"));
    assert_eq!(count, "1", "提交后应保留第一条插入，实际 {count}");

    conn.query_with(&format!("DROP TABLE {table}"), QueryOptions { max_rows: 1 })
        .expect("清理表");
}

#[test]
fn mysql_rolls_back_or_commits_on_error() {
    let Some(profile) = common::mysql(Some("shop")) else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };
    run_case(conn.as_mut(), &table_name());
    conn.close();
}

#[test]
fn postgres_rolls_back_or_commits_on_error() {
    let Some(profile) = common::postgres(Some("shop")) else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };
    run_case(conn.as_mut(), &table_name());
    conn.close();
}
