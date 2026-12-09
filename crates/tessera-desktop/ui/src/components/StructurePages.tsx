import { useMemo, useState } from "react";
import { t } from "../i18n";
import type {
  CheckConstraint,
  IndexColumn,
  ReferentialAction,
  SchemaForeignKey,
  SchemaIndex,
  SchemaTrigger,
  TableOptions,
  TablePartition,
  UniqueConstraint,
} from "../types";

/**
 * 设计器的「索引 / 外键 / 约束 / 触发器 / 表属性」页。
 *
 * 列页由 `TableDesigner` 自己管（它的草稿模型比较复杂），
 * 这里只处理结构对象：增删改都在本地草稿上做，保存时由外层 diff 成
 * `TableDiff`。
 */

export type StructureTab =
  | "indexes"
  | "foreignKeys"
  | "constraints"
  | "triggers"
  | "partitions"
  | "options";

/** 可被外键引用的表和它的键（主键 / 唯一约束）。 */
export type ReferenceTable = {
  name: string;
  keys: { name: string; columns: string[] }[];
};

type Props = {
  tab: StructureTab;
  tableName: string;
  driver: string;
  indexes: SchemaIndex[];
  foreignKeys: SchemaForeignKey[];
  uniques: UniqueConstraint[];
  checks: CheckConstraint[];
  triggers: SchemaTrigger[];
  partitions: TablePartition[];
  options: TableOptions;
  comment: string | null;
  /** 当前表的列名，用于下拉候选。 */
  columnNames: string[];
  /** 可被引用的表，用于外键页。 */
  referenceTables: ReferenceTable[];
  onChange: (next: {
    indexes?: SchemaIndex[];
    foreignKeys?: SchemaForeignKey[];
    uniques?: UniqueConstraint[];
    checks?: CheckConstraint[];
    triggers?: SchemaTrigger[];
    options?: TableOptions;
    comment?: string | null;
  }) => void;
};

export function StructurePages({
  tab,
  tableName,
  driver,
  indexes,
  foreignKeys,
  uniques,
  checks,
  triggers,
  partitions,
  options,
  comment,
  columnNames,
  referenceTables,
  onChange,
}: Props) {
  if (tab === "indexes") {
    return (
      <IndexPage
        tableName={tableName}
        indexes={indexes}
        columnNames={columnNames}
        onChange={(next) => onChange({ indexes: next })}
      />
    );
  }
  if (tab === "foreignKeys") {
    return (
      <ForeignKeyPage
        tableName={tableName}
        foreignKeys={foreignKeys}
        columnNames={columnNames}
        referenceTables={referenceTables}
        onChange={(next) => onChange({ foreignKeys: next })}
      />
    );
  }
  if (tab === "constraints") {
    return (
      <ConstraintPage
        tableName={tableName}
        uniques={uniques}
        checks={checks}
        columnNames={columnNames}
        onChange={(next) => onChange(next)}
      />
    );
  }
  if (tab === "triggers") {
    return (
      <TriggerPage
        triggers={triggers}
        onChange={(next) => onChange({ triggers: next })}
      />
    );
  }
  if (tab === "partitions") {
    return <PartitionPage partitions={partitions} />;
  }
  return (
    <OptionsPage
      driver={driver}
      options={options}
      comment={comment}
      onChange={(next) => onChange(next)}
    />
  );
}

// ---------------------------------------------------------------- 通用

/** 默认名字：表名 + 类型后缀；重名追加序号（DBeaver 的 ConstraintNameGenerator）。 */
export function defaultName(
  prefix: string,
  table: string,
  existing: string[],
): string {
  const base = `${table}_${prefix}`;
  if (!existing.includes(base)) return base;
  for (let index = 2; index < 1000; index += 1) {
    const candidate = `${base}${index}`;
    if (!existing.includes(candidate)) return candidate;
  }
  return `${base}_${Date.now()}`;
}

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <label className="settings-row">
      <span className="settings-label">{label}</span>
      <span className="settings-control">{children}</span>
    </label>
  );
}

// ---------------------------------------------------------------- 索引

function IndexPage({
  tableName,
  indexes,
  columnNames,
  onChange,
}: {
  tableName: string;
  indexes: SchemaIndex[];
  columnNames: string[];
  onChange: (next: SchemaIndex[]) => void;
}) {
  const [active, setActive] = useState(0);
  const current = indexes[active];

  const update = (patch: Partial<SchemaIndex>) => {
    if (!current) return;
    const next = indexes.slice();
    next[active] = { ...current, ...patch };
    onChange(next);
  };

  const add = () => {
    const next = indexes.concat({
      name: defaultName(
        "idx",
        tableName,
        indexes.map((index) => index.name),
      ),
      unique: false,
      columns: [{ name: columnNames[0] ?? "", descending: null, prefixLen: null }],
      method: null,
      predicate: null,
      comment: null,
    });
    onChange(next);
    setActive(next.length - 1);
  };

  const remove = () => {
    if (!current) return;
    onChange(indexes.filter((_, index) => index !== active));
    setActive(Math.max(0, active - 1));
  };

  const updateColumn = (index: number, patch: Partial<IndexColumn>) => {
    if (!current) return;
    const columns = current.columns.slice();
    columns[index] = { ...columns[index], ...patch };
    update({ columns });
  };

  return (
    <div className="structure-page">
      <div className="structure-list">
        {indexes.map((index, at) => (
          <button
            key={`${index.name}-${at}`}
            className={`structure-item${at === active ? " active" : ""}`}
            onClick={() => setActive(at)}
          >
            {index.unique ? t("唯一 · ") : ""}
            {index.name}
          </button>
        ))}
        <button className="btn btn-small" onClick={add}>
          {t("＋ 新建索引")}
        </button>
      </div>

      <div className="structure-form">
        {!current ? (
          <div className="side-panel-empty">{t("还没有索引")}</div>
        ) : (
          <>
            <Row label={t("名称")}>
              <input
                value={current.name}
                onChange={(event) => update({ name: event.target.value })}
              />
            </Row>
            <Row label={t("唯一")}>
              <input
                type="checkbox"
                checked={current.unique}
                onChange={(event) => update({ unique: event.target.checked })}
              />
            </Row>
            <Row label={t("索引列")}>
              <div className="structure-columns">
                {current.columns.map((column, at) => (
                  <div key={at} className="structure-column-row">
                    <select
                      value={column.name}
                      onChange={(event) =>
                        updateColumn(at, { name: event.target.value })
                      }
                    >
                      {columnNames.map((name) => (
                        <option key={name} value={name}>
                          {name}
                        </option>
                      ))}
                    </select>
                    <select
                      value={
                        column.descending === null
                          ? "default"
                          : column.descending
                            ? "desc"
                            : "asc"
                      }
                      onChange={(event) => {
                        const value = event.target.value;
                        updateColumn(at, {
                          descending:
                            value === "default" ? null : value === "desc",
                        });
                      }}
                    >
                      <option value="default">{t("默认")}</option>
                      <option value="asc">{t("升序")}</option>
                      <option value="desc">{t("降序")}</option>
                    </select>
                    <button
                      className="link-btn danger"
                      onClick={() =>
                        update({
                          columns: current.columns.filter((_, i) => i !== at),
                        })
                      }
                    >
                      {t("移除")}
                    </button>
                  </div>
                ))}
                <button
                  className="btn btn-small"
                  onClick={() =>
                    update({
                      columns: current.columns.concat({
                        name: columnNames[0] ?? "",
                        descending: null,
                        prefixLen: null,
                      }),
                    })
                  }
                >
                  {t("＋ 加一列")}
                </button>
              </div>
            </Row>
            <div className="structure-actions">
              <button className="btn btn-small danger" onClick={remove}>
                {t("删除此索引")}
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- 外键

function ForeignKeyPage({
  tableName,
  foreignKeys,
  columnNames,
  referenceTables,
  onChange,
}: {
  tableName: string;
  foreignKeys: SchemaForeignKey[];
  columnNames: string[];
  referenceTables: ReferenceTable[];
  onChange: (next: SchemaForeignKey[]) => void;
}) {
  const [active, setActive] = useState(0);
  const current = foreignKeys[active];
  const datalistId = useMemo(() => `fk-ref-tables-${tableName}`, [tableName]);

  const update = (patch: Partial<SchemaForeignKey>) => {
    if (!current) return;
    const next = foreignKeys.slice();
    next[active] = { ...current, ...patch };
    onChange(next);
  };

  const add = () => {
    const next = foreignKeys.concat({
      name: defaultName(
        "fk",
        tableName,
        foreignKeys.map((fk) => fk.name ?? ""),
      ),
      columns: [columnNames[0] ?? ""],
      refTable: "",
      refNamespace: null,
      refColumns: [""],
      onDelete: "noAction" as ReferentialAction,
      onUpdate: "noAction" as ReferentialAction,
      deferrable: false,
    });
    onChange(next);
    setActive(next.length - 1);
  };

  /** 选引用表：默认选第一把键，并按列名把本表同名列对应过去。 */
  const chooseRefTable = (name: string) => {
    const table = referenceTables.find((item) => item.name === name);
    if (!table) {
      update({ refTable: name, refColumns: current?.refColumns ?? [""] });
      return;
    }
    const key = table.keys[0];
    if (!key) {
      update({ refTable: name, refColumns: [""] });
      return;
    }
    applyKey(table, key);
  };

  const applyKey = (table: ReferenceTable, key: { name: string; columns: string[] }) => {
    if (!current) return;
    // 按列名自动对应；找不到同名时保留本表当前选择（第一列兜底）。
    const columns = key.columns.map((refColumn, index) => {
      const sameName = columnNames.find(
        (name) => name.toLowerCase() === refColumn.toLowerCase(),
      );
      return sameName ?? current.columns[index] ?? columnNames[0] ?? "";
    });
    update({
      refTable: table.name,
      columns,
      refColumns: key.columns.slice(),
    });
  };

  const updatePair = (index: number, patch: { column?: string; refColumn?: string }) => {
    if (!current) return;
    const columns = current.columns.slice();
    const refColumns = current.refColumns.slice();
    if (patch.column !== undefined) columns[index] = patch.column;
    if (patch.refColumn !== undefined) refColumns[index] = patch.refColumn;
    update({ columns, refColumns });
  };

  const addPair = () => {
    if (!current) return;
    const used = new Set(current.columns);
    const nextColumn = columnNames.find((name) => !used.has(name)) ?? columnNames[0] ?? "";
    update({
      columns: current.columns.concat(nextColumn),
      refColumns: current.refColumns.concat(""),
    });
  };

  const removePair = (index: number) => {
    if (!current) return;
    update({
      columns: current.columns.filter((_, at) => at !== index),
      refColumns: current.refColumns.filter((_, at) => at !== index),
    });
  };

  const actions: { value: ReferentialAction; label: string }[] = [
    { value: "noAction", label: "NO ACTION" },
    { value: "restrict", label: "RESTRICT" },
    { value: "cascade", label: "CASCADE" },
    { value: "setNull", label: "SET NULL" },
    { value: "setDefault", label: "SET DEFAULT" },
  ];

  const refTable = referenceTables.find(
    (table) => table.name.toLowerCase() === current?.refTable.toLowerCase(),
  );

  return (
    <div className="structure-page">
      <div className="structure-list">
        {foreignKeys.map((fk, at) => (
          <button
            key={`${fk.name ?? at}-${at}`}
            className={`structure-item${at === active ? " active" : ""}`}
            onClick={() => setActive(at)}
          >
            {fk.name ?? t("(未命名)")} → {fk.refTable || "?"}
          </button>
        ))}
        <button className="btn btn-small" onClick={add}>
          {t("＋ 新建外键")}
        </button>
      </div>

      <div className="structure-form">
        {!current ? (
          <div className="side-panel-empty">{t("还没有外键")}</div>
        ) : (
          <>
            <Row label={t("名称")}>
              <input
                value={current.name ?? ""}
                onChange={(event) => update({ name: event.target.value })}
              />
            </Row>
            <Row label={t("引用表")}>
              <input
                list={datalistId}
                value={current.refTable}
                placeholder={t("输入或选择表名")}
                onChange={(event) => chooseRefTable(event.target.value)}
              />
              <datalist id={datalistId}>
                {referenceTables.map((table) => (
                  <option key={table.name} value={table.name} />
                ))}
              </datalist>
            </Row>
            <Row label={t("引用键")}>
              <select
                value={current.refColumns.join(",")}
                disabled={!refTable || refTable.keys.length === 0}
                onChange={(event) => {
                  const key = refTable?.keys.find(
                    (item) => item.columns.join(",") === event.target.value,
                  );
                  if (refTable && key) applyKey(refTable, key);
                }}
              >
                {!refTable || refTable.keys.length === 0 ? (
                  <option value={current.refColumns.join(",")}>
                    {t("该表没有可引用的键")}
                  </option>
                ) : (
                  refTable.keys.map((key) => (
                    <option key={key.name} value={key.columns.join(",")}>
                      {key.name}（{key.columns.join(", ")}）
                    </option>
                  ))
                )}
              </select>
            </Row>
            <Row label={t("列对应")}>
              <div className="structure-columns">
                {current.columns.map((column, at) => (
                  <div key={at} className="structure-column-row">
                    <select
                      value={column}
                      onChange={(event) =>
                        updatePair(at, { column: event.target.value })
                      }
                    >
                      {columnNames.map((name) => (
                        <option key={name} value={name}>
                          {name}
                        </option>
                      ))}
                    </select>
                    <span className="structure-arrow">→</span>
                    <select
                      value={current.refColumns[at] ?? ""}
                      onChange={(event) =>
                        updatePair(at, { refColumn: event.target.value })
                      }
                    >
                      <option value="">{t("选择列")}</option>
                      {(refTable?.keys.flatMap((key) => key.columns) ?? [])
                        .filter((name, index, all) => all.indexOf(name) === index)
                        .map((name) => (
                          <option key={name} value={name}>
                            {name}
                          </option>
                        ))}
                    </select>
                    <button
                      className="link-btn danger"
                      disabled={current.columns.length <= 1}
                      onClick={() => removePair(at)}
                    >
                      {t("移除")}
                    </button>
                  </div>
                ))}
                <button className="btn btn-small" onClick={addPair}>
                  {t("＋ 加一列")}
                </button>
              </div>
            </Row>
            <Row label={t("删除时")}>
              <select
                value={current.onDelete}
                onChange={(event) =>
                  update({ onDelete: event.target.value as ReferentialAction })
                }
              >
                {actions.map((action) => (
                  <option key={action.value} value={action.value}>
                    {action.label}
                  </option>
                ))}
              </select>
            </Row>
            <Row label={t("更新时")}>
              <select
                value={current.onUpdate}
                onChange={(event) =>
                  update({ onUpdate: event.target.value as ReferentialAction })
                }
              >
                {actions.map((action) => (
                  <option key={action.value} value={action.value}>
                    {action.label}
                  </option>
                ))}
              </select>
            </Row>
            <Row label={t("可延迟")}>
              <input
                type="checkbox"
                checked={current.deferrable}
                onChange={(event) => update({ deferrable: event.target.checked })}
              />
            </Row>
            <div className="structure-actions">
              <button
                className="btn btn-small danger"
                onClick={() => {
                  onChange(foreignKeys.filter((_, index) => index !== active));
                  setActive(Math.max(0, active - 1));
                }}
              >
                {t("删除此外键")}
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- 约束（唯一 + 检查）

type ConstraintRef = { type: "unique" | "check"; index: number };

function ConstraintPage({
  tableName,
  uniques,
  checks,
  columnNames,
  onChange,
}: {
  tableName: string;
  uniques: UniqueConstraint[];
  checks: CheckConstraint[];
  columnNames: string[];
  onChange: (next: {
    uniques?: UniqueConstraint[];
    checks?: CheckConstraint[];
  }) => void;
}) {
  const [active, setActive] = useState<ConstraintRef | null>(
    uniques.length > 0 ? { type: "unique", index: 0 } : null,
  );
  const currentUnique = active?.type === "unique" ? uniques[active.index] : null;
  const currentCheck = active?.type === "check" ? checks[active.index] : null;

  const updateUnique = (patch: Partial<UniqueConstraint>) => {
    if (!currentUnique || !active) return;
    const next = uniques.slice();
    next[active.index] = { ...currentUnique, ...patch };
    onChange({ uniques: next });
  };

  const updateCheck = (patch: Partial<CheckConstraint>) => {
    if (!currentCheck || !active) return;
    const next = checks.slice();
    next[active.index] = { ...currentCheck, ...patch };
    onChange({ checks: next });
  };

  const addUnique = () => {
    const next = uniques.concat({
      name: defaultName(
        "unique",
        tableName,
        uniques.map((item) => item.name ?? ""),
      ),
      columns: [columnNames[0] ?? ""],
    });
    onChange({ uniques: next });
    setActive({ type: "unique", index: next.length - 1 });
  };

  const addCheck = () => {
    const next = checks.concat({
      name: defaultName(
        "check",
        tableName,
        checks.map((item) => item.name ?? ""),
      ),
      expression: "",
      enforced: true,
    });
    onChange({ checks: next });
    setActive({ type: "check", index: next.length - 1 });
  };

  return (
    <div className="structure-page">
      <div className="structure-list">
        {uniques.map((unique, at) => (
          <button
            key={`u-${unique.name ?? at}-${at}`}
            className={`structure-item${
              active?.type === "unique" && active.index === at ? " active" : ""
            }`}
            onClick={() => setActive({ type: "unique", index: at })}
          >
            {t("唯一")} · {unique.name ?? t("(未命名)")}
          </button>
        ))}
        {checks.map((check, at) => (
          <button
            key={`c-${check.name ?? at}-${at}`}
            className={`structure-item${
              active?.type === "check" && active.index === at ? " active" : ""
            }`}
            onClick={() => setActive({ type: "check", index: at })}
          >
            {t("检查")} · {check.name ?? t("(未命名)")}
          </button>
        ))}
        <button className="btn btn-small" onClick={addUnique}>
          {t("＋ 新建唯一约束")}
        </button>
        <button className="btn btn-small" onClick={addCheck}>
          {t("＋ 新建检查")}
        </button>
      </div>

      <div className="structure-form">
        {!active ? (
          <div className="side-panel-empty">{t("还没有约束")}</div>
        ) : currentUnique ? (
          <>
            <Row label={t("类型")}>
              <select value="unique" onChange={() => undefined}>
                <option value="unique">{t("唯一约束")}</option>
              </select>
            </Row>
            <Row label={t("名称")}>
              <input
                value={currentUnique.name ?? ""}
                onChange={(event) => updateUnique({ name: event.target.value })}
              />
            </Row>
            <Row label={t("列")}>
              <div className="structure-columns">
                {currentUnique.columns.map((column, at) => (
                  <div key={at} className="structure-column-row">
                    <select
                      value={column}
                      onChange={(event) =>
                        updateUnique({
                          columns: currentUnique.columns.map((item, index) =>
                            index === at ? event.target.value : item,
                          ),
                        })
                      }
                    >
                      {columnNames.map((name) => (
                        <option key={name} value={name}>
                          {name}
                        </option>
                      ))}
                    </select>
                    <button
                      className="link-btn danger"
                      disabled={currentUnique.columns.length <= 1}
                      onClick={() =>
                        updateUnique({
                          columns: currentUnique.columns.filter(
                            (_, index) => index !== at,
                          ),
                        })
                      }
                    >
                      {t("移除")}
                    </button>
                  </div>
                ))}
                <button
                  className="btn btn-small"
                  onClick={() =>
                    updateUnique({
                      columns: currentUnique.columns.concat(
                        columnNames[0] ?? "",
                      ),
                    })
                  }
                >
                  {t("＋ 加一列")}
                </button>
              </div>
            </Row>
            <div className="structure-actions">
              <button
                className="btn btn-small danger"
                onClick={() => {
                  onChange({
                    uniques: uniques.filter((_, index) => index !== active.index),
                  });
                  setActive(null);
                }}
              >
                {t("删除此约束")}
              </button>
            </div>
          </>
        ) : currentCheck ? (
          <>
            <Row label={t("类型")}>
              <select value="check" onChange={() => undefined}>
                <option value="check">{t("检查约束")}</option>
              </select>
            </Row>
            <Row label={t("名称")}>
              <input
                value={currentCheck.name ?? ""}
                onChange={(event) => updateCheck({ name: event.target.value })}
              />
            </Row>
            <Row label={t("表达式")}>
              <input
                value={currentCheck.expression}
                placeholder="age >= 0"
                onChange={(event) =>
                  updateCheck({ expression: event.target.value })
                }
              />
            </Row>
            <Row label={t("强制")}>
              <input
                type="checkbox"
                checked={currentCheck.enforced}
                onChange={(event) =>
                  updateCheck({ enforced: event.target.checked })
                }
              />
            </Row>
            <div className="structure-actions">
              <button
                className="btn btn-small danger"
                onClick={() => {
                  onChange({
                    checks: checks.filter((_, index) => index !== active.index),
                  });
                  setActive(null);
                }}
              >
                {t("删除此约束")}
              </button>
            </div>
          </>
        ) : null}
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- 触发器

function TriggerPage({
  triggers,
  onChange,
}: {
  triggers: SchemaTrigger[];
  onChange: (next: SchemaTrigger[]) => void;
}) {
  const [active, setActive] = useState(0);
  const current = triggers[active];

  const update = (patch: Partial<SchemaTrigger>) => {
    if (!current) return;
    const next = triggers.slice();
    next[active] = { ...current, ...patch };
    onChange(next);
  };

  return (
    <div className="structure-page">
      <div className="structure-list">
        {triggers.map((trigger, at) => (
          <button
            key={`${trigger.name}-${at}`}
            className={`structure-item${at === active ? " active" : ""}`}
            onClick={() => setActive(at)}
          >
            {trigger.name}
          </button>
        ))}
        <button
          className="btn btn-small"
          onClick={() => {
            const next = triggers.concat({
              name: `trg_${triggers.length + 1}`,
              timing: "after",
              event: "insert",
              body: "",
            });
            onChange(next);
            setActive(next.length - 1);
          }}
        >
          {t("＋ 新建触发器")}
        </button>
      </div>

      <div className="structure-form">
        {!current ? (
          <div className="side-panel-empty">{t("还没有触发器")}</div>
        ) : (
          <>
            <Row label={t("名称")}>
              <input
                value={current.name}
                onChange={(event) => update({ name: event.target.value })}
              />
            </Row>
            <Row label={t("时机")}>
              <select
                value={current.timing}
                onChange={(event) =>
                  update({
                    timing: event.target.value as SchemaTrigger["timing"],
                  })
                }
              >
                <option value="before">BEFORE</option>
                <option value="after">AFTER</option>
                <option value="insteadOf">INSTEAD OF</option>
              </select>
            </Row>
            <Row label={t("触发事件")}>
              <select
                value={current.event}
                onChange={(event) =>
                  update({ event: event.target.value as SchemaTrigger["event"] })
                }
              >
                <option value="insert">INSERT</option>
                <option value="update">UPDATE</option>
                <option value="delete">DELETE</option>
              </select>
            </Row>
            <Row label={t("正文")}>
              <textarea
                className="structure-textarea"
                rows={6}
                value={current.body}
                placeholder={t("SQLite：要执行的语句；PostgreSQL：EXECUTE FUNCTION …")}
                onChange={(event) => update({ body: event.target.value })}
              />
            </Row>
            <div className="structure-actions">
              <button
                className="btn btn-small danger"
                onClick={() => {
                  onChange(triggers.filter((_, index) => index !== active));
                  setActive(Math.max(0, active - 1));
                }}
              >
                {t("删除此触发器")}
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- 表属性

function OptionsPage({
  driver,
  options,
  comment,
  onChange,
}: {
  driver: string;
  options: TableOptions;
  comment: string | null;
  onChange: (next: { options?: TableOptions; comment?: string | null }) => void;
}) {
  const mysql = driver === "mysql";
  const clickhouse = driver === "clickhouse";
  const supportsComment = driver === "mysql" || driver === "postgres";
  return (
    <div className="structure-page">
      <div className="structure-list">
        <div className="structure-item active">{t("表属性")}</div>
      </div>
      <div className="structure-form">
        <Row label={t("注释")}>
          <input
            value={comment ?? ""}
            placeholder={supportsComment ? "" : t("该数据库不支持表注释")}
            disabled={!supportsComment}
            onChange={(event) =>
              onChange({ comment: event.target.value || null })
            }
          />
        </Row>
        <Row label={t("引擎")}>
          <input
            value={options.engine ?? ""}
            placeholder={
              mysql ? "InnoDB" : clickhouse ? "MergeTree" : t("不适用")
            }
            disabled={!mysql}
            onChange={(event) =>
              onChange({
                options: { ...options, engine: event.target.value || null },
              })
            }
          />
        </Row>
        <Row label={t("字符集")}>
          <input
            value={options.charset ?? ""}
            placeholder={mysql ? "utf8mb4" : t("不适用")}
            disabled={!mysql}
            onChange={(event) =>
              onChange({
                options: { ...options, charset: event.target.value || null },
              })
            }
          />
        </Row>
        <Row label={t("排序规则")}>
          <input
            value={options.collation ?? ""}
            placeholder={mysql ? "utf8mb4_general_ci" : t("不适用")}
            disabled={!mysql}
            onChange={(event) =>
              onChange({
                options: { ...options, collation: event.target.value || null },
              })
            }
          />
        </Row>
        {options.extra.length > 0 ? (
          <div className="designer-note">
            {options.extra
              .map(([key, value]) => `${key}=${value}`)
              .join("，")}
          </div>
        ) : null}
        {clickhouse ? (
          <div className="designer-note">
            {t("引擎与排序键 / 分区键来自 system.tables，只读展示。")}
          </div>
        ) : !mysql ? (
          <div className="designer-note">
            {t("引擎 / 字符集 / 排序规则只对 MySQL 生效。")}
          </div>
        ) : null}
      </div>
    </div>
  );
}

/** 分区页：只读展示（分区的增删改会改变数据分布，暂不提供编辑）。 */
function PartitionPage({ partitions }: { partitions: TablePartition[] }) {
  return (
    <div className="structure-page">
      <div className="structure-list">
        <div className="structure-item active">{t("分区")}</div>
      </div>
      <div className="structure-form">
        {partitions.length === 0 ? (
          <div className="designer-note">{t("这张表没有分区。")}</div>
        ) : (
          <table className="designer-table">
            <thead>
              <tr>
                <th>{t("名称")}</th>
                <th>{t("方式")}</th>
                <th>{t("表达式")}</th>
                <th>{t("估算行数")}</th>
                <th>{t("数据大小")}</th>
              </tr>
            </thead>
            <tbody>
              {partitions.map((partition) => (
                <tr key={partition.name}>
                  <td>{partition.name}</td>
                  <td>{partition.method ?? "—"}</td>
                  <td>{partition.expression ?? "—"}</td>
                  <td>{partition.rows ?? "—"}</td>
                  <td>
                    {partition.dataBytes === null
                      ? "—"
                      : formatBytes(partition.dataBytes)}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
        <div className="designer-note">
          {t("分区来自 information_schema；分区数据仍按整表浏览。")}
        </div>
      </div>
    </div>
  );
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  }
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}
