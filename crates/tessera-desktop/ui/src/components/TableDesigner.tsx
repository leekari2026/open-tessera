import { useEffect, useMemo, useRef, useState } from "react";
import type {
  AlterCapabilities,
  AlterStatement,
  CheckConstraint,
  ColumnDef,
  ColumnInfo,
  SchemaForeignKey,
  SchemaColumn,
  SchemaIndex,
  SchemaTrigger,
  TableDiff,
  TableModel,
  TableOptions,
  UniqueConstraint,
} from "../types";
import {
  StructurePages,
  defaultName,
  type ReferenceTable,
  type StructureTab,
} from "./StructurePages";
import { t } from "../i18n";

type Props = {
  table: string;
  columns: ColumnInfo[];
  /** 该驱动能改什么；不支持的项目直接禁用，避免改完才报错。 */
  capabilities: AlterCapabilities;
  /** 驱动名：决定显示哪些页（表选项 / 触发器）。 */
  driver: string;
  namespace?: string | null;
  /** 新建表：表名可编辑、草稿从空开始。 */
  creating?: boolean;
  /** 新建时的初始表名（通常为空）。 */
  initialName?: string;
  /** 可被外键引用的表和键。 */
  referenceTables?: ReferenceTable[];
  onClose: () => void;
  /** 草稿是否有未提交的改动；外层据此拦截关闭 / 切标签。 */
  onDirtyChange?: (dirty: boolean) => void;
  /** 完整结构模型；有它才显示索引/外键/约束/触发器/属性页。 */
  model?: TableModel | null;
  /** 结构页的预览：生成语句但不执行。 */
  onPreviewDiff?: (diff: TableDiff) => Promise<AlterStatement[]>;
  /** 结构页的保存。 */
  onApplyDiff?: (diff: TableDiff) => Promise<string[]>;
  /** 新建表的预览。 */
  onPreviewCreate?: (model: TableModel) => Promise<AlterStatement[]>;
  /** 新建表的保存。 */
  onCreate?: (model: TableModel) => Promise<string[]>;
};

/**
 * 设计器里的一行。
 *
 * 字段表把类型拆成「类型 / 长度 / 小数点」三格，
 * 另有「非空 / 虚拟 / 键 / 唯一 / 注释」；自增、无符号、填充零在底部属性面板。
 */
type Draft = {
  /** 原列名；新增列为空。 */
  original?: string;
  name: string;
  /** 基础类型，不含长度，例如 varchar / decimal / int。 */
  baseType: string;
  /** 长度；空表示类型不带长度。 */
  length: string;
  /** 小数位；空表示不带。 */
  scale: string;
  notNull: boolean;
  primaryKey: boolean;
  unique: boolean;
  defaultValue: string | null;
  comment: string | null;
  autoIncrement: boolean;
  unsigned: boolean;
  zerofill: boolean;
  /** 生成列表达式；有值时这一列是「虚拟」列。 */
  generated: string | null;
  /** 已标记删除。 */
  removed?: boolean;
};

/** `ColumnDef`（旧模型）转 `SchemaColumn`（新模型）。 */
function toSchemaColumn(def: ColumnDef): SchemaColumn {
  return {
    name: def.name,
    typeName: def.typeName,
    notNull: def.notNull,
    default: def.defaultValue ? { expression: def.defaultValue } : null,
    comment: def.comment,
    autoIncrement: def.autoIncrement,
    unsigned: def.unsigned,
    zerofill: def.zerofill,
    generated: null,
    collation: null,
  };
}

/** 默认值的变化；目录里的默认值按表达式处理，不加引号。 */
function defaultChange(
  before: string | null,
  after: string | null,
): { added: { expression: string } } | { removed: { expression: string } } | {
  changed: { from: { expression: string }; to: { expression: string } };
} | null {
  const b = before?.trim() ? before : null;
  const a = after?.trim() ? after : null;
  if (b === a) return null;
  if (b === null) return { added: { expression: a! } };
  if (a === null) return { removed: { expression: b } };
  return {
    changed: {
      from: { expression: b },
      to: { expression: a },
    },
  };
}

function splitType(typeName: string | null): {
  base: string;
  length: string;
  scale: string;
} {
  const text = (typeName ?? "").trim();
  const match = /^([A-Za-z_][A-Za-z0-9_ ]*?)\s*\(\s*(\d+)\s*(?:,\s*(\d+)\s*)?\)(.*)$/.exec(
    text,
  );
  if (!match) return { base: text || "text", length: "", scale: "" };
  return { base: match[1].trim(), length: match[2], scale: match[3] ?? "" };
}

function toDraft(column: ColumnInfo): Draft {
  const { base, length, scale } = splitType(column.typeName);
  return {
    original: column.name,
    name: column.name,
    baseType: base,
    length,
    scale,
    notNull: column.notNull ?? false,
    primaryKey: column.primaryKey ?? false,
    unique: false,
    defaultValue: column.defaultValue ?? null,
    comment: column.comment ?? null,
    autoIncrement: column.autoIncrement ?? false,
    unsigned: column.unsigned ?? false,
    zerofill: column.zerofill ?? false,
    generated: column.generated ?? null,
  };
}

function blankDraft(): Draft {
  return {
    name: "",
    baseType: "varchar",
    length: "255",
    scale: "",
    notNull: false,
    primaryKey: false,
    unique: false,
    defaultValue: null,
    comment: null,
    autoIncrement: false,
    unsigned: false,
    zerofill: false,
    generated: null,
  };
}

/** 把草稿拼回完整类型文本：decimal + 10 + 2 -> decimal(10,2)。 */
function typeText(draft: Draft): string {
  const base = draft.baseType.trim();
  if (!base) return "";
  const length = draft.length.trim();
  const scale = draft.scale.trim();
  if (!length) return base;
  return scale ? `${base}(${length},${scale})` : `${base}(${length})`;
}

/** 比较草稿与原始列，判断是否需要 MODIFY。 */
function sameColumn(draft: Draft, right: ColumnInfo): boolean {
  const original = toDraft(right);
  return (
    typeText(draft) === typeText(original) &&
    draft.notNull === original.notNull &&
    draft.primaryKey === original.primaryKey &&
    (draft.defaultValue ?? "") === (original.defaultValue ?? "") &&
    (draft.comment ?? "") === (original.comment ?? "") &&
    draft.autoIncrement === original.autoIncrement &&
    draft.unsigned === original.unsigned &&
    draft.zerofill === original.zerofill
  );
}

function changeOf<T>(before: T | null, after: T | null): unknown {
  if ((before ?? null) === (after ?? null)) return null;
  if (before === null) return { added: after };
  if (after === null) return { removed: before };
  return { changed: { from: before, to: after } };
}

/** 单列唯一约束的名字：已有约束沿用，新建用 `<表>_<列>_unique`。 */
function uniqueForColumn(
  table: string,
  column: string,
  model: TableModel | null | undefined,
): UniqueConstraint {
  const existing = model?.uniques.find(
    (unique) =>
      unique.columns.length === 1 &&
      unique.columns[0].toLowerCase() === column.toLowerCase(),
  );
  return existing ?? { name: `${table}_${column}_unique`, columns: [column] };
}

/**
 * 表设计器。
 *
 * 布局：上方字段表（类型/长度/小数点/非空/虚拟/键/唯一/注释），
 * 下方选中列的属性面板（默认值 / 自动递增 / 无符号 / 填充零），
 * 工具栏提供添加/删除字段与上移/下移；后几页管索引 / 外键 / 约束 /
 * 触发器 / 表属性。
 *
 * 能力（能不能改列、能不能改主键）由驱动声明，不支持的项目直接禁用。
 */
export function TableDesigner({
  table,
  columns,
  capabilities,
  driver,
  namespace,
  creating = false,
  initialName,
  referenceTables = [],
  onClose,
  onDirtyChange,
  model,
  onPreviewDiff,
  onApplyDiff,
  onPreviewCreate,
  onCreate,
}: Props) {
  const typeListId = useMemo(() => `designer-types-${table || "new"}`, [table]);
  const [tableName, setTableName] = useState(() =>
    creating ? (initialName ?? "") : table,
  );
  const [drafts, setDrafts] = useState<Draft[]>(() =>
    creating ? [blankDraft()] : columns.map(toDraft),
  );
  const [activeIndex, setActiveIndex] = useState(0);
  const [preview, setPreview] = useState<string[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const nameInputs = useRef<(HTMLInputElement | null)[]>([]);
  /** 当前页签。 */
  const [tab, setTab] = useState<"columns" | StructureTab>("columns");
  const [indexes, setIndexes] = useState<SchemaIndex[]>([]);
  const [foreignKeys, setForeignKeys] = useState<SchemaForeignKey[]>([]);
  const [uniques, setUniques] = useState<UniqueConstraint[]>([]);
  const [checks, setChecks] = useState<CheckConstraint[]>([]);
  const [triggers, setTriggers] = useState<SchemaTrigger[]>([]);
  const [comment, setComment] = useState<string | null>(null);
  const [options, setOptions] = useState<TableOptions>({
    engine: null,
    charset: null,
    collation: null,
    extra: [],
  });

  useEffect(() => {
    setIndexes(model?.indexes ?? []);
    setForeignKeys(model?.foreignKeys ?? []);
    setUniques(model?.uniques ?? []);
    setChecks(model?.checks ?? []);
    setTriggers(model?.triggers ?? []);
    setComment(model?.comment ?? null);
    setOptions(
      model?.options ?? { engine: null, charset: null, collation: null, extra: [] },
    );
    setTab("columns");
  }, [model]);

  // 列 / 模型到达时重置草稿，并把单列唯一约束回填到「唯一」勾选。
  // 模型通常只加载一次；保存成功后设计器就关闭了，不会覆盖用户编辑。
  useEffect(() => {
    if (creating) return;
    const single = new Set(
      (model?.uniques ?? [])
        .filter((unique) => unique.columns.length === 1)
        .map((unique) => unique.columns[0].toLowerCase()),
    );
    setDrafts(
      columns.map((column) => ({
        ...toDraft(column),
        unique: single.has(column.name.toLowerCase()),
      })),
    );
    setActiveIndex(0);
    setPreview(null);
    setError(null);
  }, [columns, creating, model]);

  const active = drafts[activeIndex];

  const alter = useMemo(() => {
    const add: ColumnDef[] = [];
    const modify: ColumnDef[] = [];
    const drop: string[] = [];
    for (const draft of drafts) {
      const def: ColumnDef = {
        name: draft.name.trim(),
        typeName: typeText(draft),
        notNull: draft.notNull,
        primaryKey: draft.primaryKey,
        defaultValue: draft.defaultValue,
        comment: draft.comment,
        autoIncrement: draft.autoIncrement,
        unsigned: draft.unsigned,
        zerofill: draft.zerofill,
      };
      if (!def.name || !def.typeName) continue;
      if (draft.removed) {
        if (draft.original) drop.push(draft.original);
        continue;
      }
      if (!draft.original) {
        add.push(def);
        continue;
      }
      const original = columns.find((column) => column.name === draft.original);
      if (!original || !sameColumn(draft, original)) modify.push(def);
    }
    return {
      add,
      modify,
      drop,
      oldPrimaryKey: columns.filter((c) => c.primaryKey).map((c) => c.name),
      newPrimaryKey: drafts
        .filter((draft) => draft.primaryKey && !draft.removed)
        .map((draft) => draft.name.trim())
        .filter(Boolean),
    };
  }, [drafts, columns]);

  /** 勾选「唯一」的字段对应的唯一约束（保留多列约束）。 */
  const targetUniques = useMemo<UniqueConstraint[]>(() => {
    const multi = uniques.filter((unique) => unique.columns.length > 1);
    const next = [...multi];
    for (const draft of drafts) {
      if (draft.removed || !draft.unique) continue;
      const name = draft.name.trim();
      if (!name) continue;
      next.push(uniqueForColumn(tableName || table, name, model));
    }
    return next;
  }, [drafts, uniques, model, tableName, table]);

  const structureDiff = useMemo<TableDiff | null>(() => {
    if (!model && !creating) return null;

    const diffList = <T,>(
      current: T[],
      next: T[],
      key: (item: T) => string,
    ) => {
      const added: T[] = [];
      const modified: [string, T][] = [];
      const removed: string[] = [];
      for (const item of next) {
        const id = key(item);
        const existing = current.find((candidate) => key(candidate) === id);
        if (!existing) added.push(item);
        else if (JSON.stringify(existing) !== JSON.stringify(item)) {
          modified.push([id, item]);
        }
      }
      for (const item of current) {
        const id = key(item);
        if (!next.some((candidate) => key(candidate) === id)) removed.push(id);
      }
      return { added, removed, modified };
    };

    const oldPrimary = columns
      .filter((column) => column.primaryKey)
      .map((column) => column.name);
    const newPrimary = alter.newPrimaryKey;
    const primaryKey =
      oldPrimary.join(",") === newPrimary.join(",")
        ? null
        : oldPrimary.length === 0
          ? { added: { name: null, columns: newPrimary } }
          : newPrimary.length === 0
            ? { removed: { name: null, columns: oldPrimary } }
            : {
                changed: {
                  from: { name: null, columns: oldPrimary },
                  to: { name: null, columns: newPrimary },
                },
              };

    return {
      columns: {
        added: alter.add.map(toSchemaColumn),
        removed: alter.drop,
        modified: alter.modify.map((def) => ({
          name: def.name,
          changes: {
            typeName: def.typeName,
            notNull: def.notNull,
            default: defaultChange(
              columns.find((column) => column.name === def.name)?.defaultValue ?? null,
              def.defaultValue,
            ),
            comment: changeOf(
              columns.find((column) => column.name === def.name)?.comment ?? null,
              def.comment,
            ),
            autoIncrement: def.autoIncrement,
            collation: null,
          },
        })),
      },
      // MySQL 的 MODIFY COLUMN 要重写完整定义：把变更前的列一并带上，
      // 后端合并时才能保留默认值、自增、无符号等没改的属性。
      currentColumns: columns.map((column) => ({
        name: column.name,
        typeName: column.typeName ?? "text",
        notNull: column.notNull ?? false,
        default: column.defaultValue ? { expression: column.defaultValue } : null,
        comment: column.comment ?? null,
        autoIncrement: column.autoIncrement ?? false,
        unsigned: column.unsigned ?? false,
        zerofill: column.zerofill ?? false,
        generated: column.generated
          ? { expression: column.generated, stored: true }
          : null,
        collation: null,
      })),
      primaryKey,
      indexes: diffList(model?.indexes ?? [], indexes, (index) => index.name),
      foreignKeys: diffList(
        model?.foreignKeys ?? [],
        foreignKeys,
        (fk) => fk.name ?? `${fk.columns.join(",")}-${fk.refTable}`,
      ),
      uniques: diffList(
        model?.uniques ?? [],
        targetUniques,
        (unique) => unique.name ?? unique.columns.join(","),
      ),
      checks: diffList(
        model?.checks ?? [],
        checks,
        (check) => check.name ?? check.expression,
      ),
      triggers: diffList(
        model?.triggers ?? [],
        triggers,
        (trigger) => trigger.name,
      ),
      comment: changeOf(model?.comment ?? null, comment),
      options: {
        engine: changeOf(model?.options.engine ?? null, options.engine),
        charset: changeOf(model?.options.charset ?? null, options.charset),
        collation: changeOf(model?.options.collation ?? null, options.collation),
      },
    };
  }, [model, creating, alter, columns, indexes, foreignKeys, targetUniques, checks, triggers, comment, options]);

  const structureDirty =
    structureDiff !== null &&
    [
      structureDiff.indexes,
      structureDiff.foreignKeys,
      structureDiff.uniques,
      structureDiff.checks,
      structureDiff.triggers,
    ].some(
      (list) =>
        list.added.length > 0 ||
        list.removed.length > 0 ||
        list.modified.length > 0,
    );

  const primaryKeyChanged =
    alter.oldPrimaryKey.join(",") !== alter.newPrimaryKey.join(",");

  const metaDirty =
    (structureDiff?.comment ?? null) !== null ||
    (structureDiff?.options.engine ?? null) !== null ||
    (structureDiff?.options.charset ?? null) !== null ||
    (structureDiff?.options.collation ?? null) !== null;

  const creatingDirty =
    creating &&
    (tableName.trim().length > 0 ||
      drafts.some((draft) => draft.name.trim().length > 0));

  const dirty =
    creatingDirty ||
    alter.add.length > 0 ||
    alter.modify.length > 0 ||
    alter.drop.length > 0 ||
    primaryKeyChanged ||
    structureDirty ||
    metaDirty;

  useEffect(() => {
    onDirtyChange?.(dirty);
  }, [dirty, onDirtyChange]);

  function update(index: number, patch: Partial<Draft>) {
    setDrafts((previous) =>
      previous.map((draft, at) => (at === index ? { ...draft, ...patch } : draft)),
    );
    setPreview(null);
  }

  function insertColumn() {
    const at = Math.min(drafts.length, activeIndex + 1);
    const blank = blankDraft();
    setDrafts((previous) => [...previous.slice(0, at), blank, ...previous.slice(at)]);
    setActiveIndex(at);
    setPreview(null);
    window.setTimeout(() => nameInputs.current[at]?.focus(), 0);
  }

  function move(delta: number) {
    const to = activeIndex + delta;
    if (to < 0 || to >= drafts.length) return;
    setDrafts((previous) => {
      const next = previous.slice();
      const [item] = next.splice(activeIndex, 1);
      next.splice(to, 0, item);
      return next;
    });
    setActiveIndex(to);
    setPreview(null);
  }

  function toggleRemove(index: number) {
    setDrafts((previous) =>
      previous.map((draft, at) =>
        at === index ? { ...draft, removed: !draft.removed } : draft,
      ),
    );
    setPreview(null);
  }

  /** 新建表提交的完整模型。 */
  function buildNewModel(): TableModel {
    const name = tableName.trim();
    const validColumns = drafts.filter(
      (draft) => !draft.removed && draft.name.trim() && typeText(draft),
    );
    const primaryColumns = validColumns
      .filter((draft) => draft.primaryKey)
      .map((draft) => draft.name.trim());
    const next: TableModel = {
      name,
      namespace: namespace ?? null,
      comment,
      partitions: model?.partitions ?? [],
      columns: validColumns.map((draft) => ({
        name: draft.name.trim(),
        typeName: typeText(draft),
        notNull: draft.notNull,
        default: draft.defaultValue
          ? { expression: draft.defaultValue }
          : null,
        comment: draft.comment,
        autoIncrement: draft.autoIncrement,
        unsigned: draft.unsigned,
        zerofill: draft.zerofill,
        generated: draft.generated
          ? { expression: draft.generated, stored: true }
          : null,
        collation: null,
      })),
      primaryKey:
        primaryColumns.length > 0
          ? { name: null, columns: primaryColumns }
          : null,
      indexes,
      foreignKeys,
      uniques: targetUniques,
      checks,
      triggers,
      options,
    };
    return next;
  }

  async function showPreview() {
    setError(null);
    try {
      if (creating && onPreviewCreate) {
        const statements = await onPreviewCreate(buildNewModel());
        setPreview(statements.map((statement) => `-- ${statement.phase}\n${statement.sql}`));
        return;
      }
      if (structureDiff && onPreviewDiff && dirty) {
        const statements = await onPreviewDiff(structureDiff);
        setPreview(
          statements.map(
            (statement) => `-- ${statement.phase}\n${statement.sql}`,
          ),
        );
      } else {
        setPreview([]);
      }
    } catch (cause) {
      setError(String(cause));
    }
  }

  async function apply() {
    setError(null);
    if (creating) {
      const model = buildNewModel();
      if (!model.name) {
        setError(t("表名不能为空"));
        return;
      }
      if (model.columns.length === 0) {
        setError(t("请至少填写一列"));
        return;
      }
    }
    setBusy(true);
    try {
      if (creating && onCreate) {
        await onCreate(buildNewModel());
      } else if (structureDiff && onApplyDiff && dirty) {
        await onApplyDiff(structureDiff);
      }
      onClose();
    } catch (cause) {
      setError(String(cause));
    } finally {
      setBusy(false);
    }
  }

  const supportsTriggers = driver !== "clickhouse";
  const tabs: ["columns" | StructureTab, string][] = [
    ["columns", t("字段")],
    ["indexes", t("索引")],
    ["foreignKeys", t("外键")],
    ["constraints", t("约束")],
    ["options", t("表属性")],
  ];
  if (supportsTriggers) {
    tabs.splice(4, 0, ["triggers", t("触发器")]);
  }
  if ((model?.partitions?.length ?? 0) > 0) {
    tabs.splice(tabs.length - 1, 0, ["partitions", t("分区")]);
  }

  return (
    <div className="designer-page">
      <div
        className="designer"
        role="dialog"
        aria-label={creating ? t("新建表") : t("设计表 {0}", { 0: table })}
      >
        <div className="designer-head">
          {creating ? (
            <>
              <strong>{t("新建表")}</strong>
              <input
                className="designer-input designer-name"
                autoFocus
                value={tableName}
                placeholder={t("表名")}
                onChange={(event) => {
                  setTableName(event.target.value);
                  setPreview(null);
                }}
              />
            </>
          ) : (
            <strong>
              {t("设计表 ·")} {table}
            </strong>
          )}
          <div className="side-panel-actions">
            <button
              className="btn btn-small"
              onClick={() => void showPreview()}
              disabled={!dirty}
            >
              {t("预览 SQL")}
            </button>
            <button
              className="btn btn-small primary"
              onClick={() => void apply()}
              disabled={!dirty || busy}
            >
              {busy ? t("保存中…") : t("保存")}
            </button>
            <button className="btn btn-small" onClick={onClose}>
              {t("关闭")}
            </button>
          </div>
        </div>

        {model || creating ? (
          <div className="designer-tabs">
            {tabs.map(([key, label]) => (
              <button
                key={key}
                className={`designer-tab${tab === key ? " active" : ""}`}
                onClick={() => setTab(key)}
              >
                {label}
              </button>
            ))}
          </div>
        ) : null}

        <div className="designer-body">
          {tab !== "columns" ? (
            <StructurePages
              tab={tab}
              tableName={tableName || table}
              driver={driver}
              indexes={indexes}
              foreignKeys={foreignKeys}
              uniques={uniques}
              checks={checks}
              triggers={triggers}
              partitions={model?.partitions ?? []}
              options={options}
              comment={comment}
              columnNames={drafts
                .filter((draft) => !draft.removed)
                .map((draft) => draft.name.trim())
                .filter(Boolean)}
              referenceTables={referenceTables}
              onChange={(next) => {
                if (next.indexes) setIndexes(next.indexes);
                if (next.foreignKeys) setForeignKeys(next.foreignKeys);
                if (next.uniques) setUniques(next.uniques);
                if (next.checks) setChecks(next.checks);
                if (next.triggers) setTriggers(next.triggers);
                if (next.options) setOptions(next.options);
                if (next.comment !== undefined) setComment(next.comment);
                setPreview(null);
              }}
            />
          ) : (
            <>
              <div className="designer-toolbar">
                <button
                  className="btn btn-small"
                  onClick={insertColumn}
                  disabled={!capabilities.addColumn}
                  title={
                    capabilities.addColumn
                      ? t("在选中行之后插入")
                      : t("该数据库不支持新增列")
                  }
                >
                  {t("＋ 添加字段")}
                </button>
                <button
                  className="btn btn-small"
                  onClick={() => active && toggleRemove(activeIndex)}
                  disabled={!capabilities.dropColumn || !active || (!active.original && creating)}
                  title={t("标记删除（保存时执行）")}
                >
                  {t("删除字段")}
                </button>
                <span className="sep" />
                <button
                  className="btn btn-small"
                  onClick={() => move(-1)}
                  disabled={activeIndex <= 0}
                  title={t("上移")}
                >
                  {t("↑ 上移")}
                </button>
                <button
                  className="btn btn-small"
                  onClick={() => move(1)}
                  disabled={activeIndex >= drafts.length - 1}
                  title={t("下移")}
                >
                  {t("↓ 下移")}
                </button>
                <span className="spacer" />
                <datalist id={typeListId}>
                  {capabilities.typeHints.map((hint) => (
                    <option key={hint} value={hint} />
                  ))}
                </datalist>
              </div>

              {error ? <div className="designer-error">{error}</div> : null}

              <div className="designer-scroll">
                <table className="designer-table">
                  <thead>
                    <tr>
                      <th style={{ width: 34 }}>#</th>
                      <th>{t("名称")}</th>
                      <th style={{ width: 130 }}>{t("类型")}</th>
                      <th style={{ width: 64 }}>{t("长度")}</th>
                      <th style={{ width: 60 }}>{t("小数点")}</th>
                      <th style={{ width: 44 }} title="NOT NULL">
                        {t("非空")}
                      </th>
                      <th style={{ width: 44 }} title={t("生成列")}>
                        {t("虚拟")}
                      </th>
                      <th
                        style={{ width: 40 }}
                        title={
                          capabilities.modifyPrimaryKey
                            ? "PRIMARY KEY"
                            : t("该数据库不支持改主键")
                        }
                      >
                        {t("键")}
                      </th>
                      <th style={{ width: 40 }} title="UNIQUE">
                        {t("唯一")}
                      </th>
                      <th>{t("注释")}</th>
                      <th style={{ width: 52 }} />
                    </tr>
                  </thead>
                  <tbody>
                    {drafts.map((draft, index) => (
                      <tr
                        key={`${draft.original ?? "new"}-${index}`}
                        className={[
                          index === activeIndex ? "active" : "",
                          draft.removed ? "removed" : "",
                        ]
                          .filter(Boolean)
                          .join(" ")}
                        onClick={() => setActiveIndex(index)}
                      >
                        <td className="designer-ordinal">
                          {draft.removed ? "×" : index + 1}
                        </td>
                        <td>
                          <input
                            ref={(node) => {
                              nameInputs.current[index] = node;
                            }}
                            className="designer-input"
                            value={draft.name}
                            placeholder={t("列名")}
                            onChange={(event) =>
                              update(index, { name: event.target.value })
                            }
                          />
                        </td>
                        <td>
                          <input
                            className="designer-input"
                            list={typeListId}
                            value={draft.baseType}
                            disabled={
                              Boolean(draft.original) && !capabilities.modifyColumn
                            }
                            title={
                              Boolean(draft.original) && !capabilities.modifyColumn
                                ? t("该数据库不支持修改列类型；需要重建表")
                                : undefined
                            }
                            onChange={(event) =>
                              update(index, { baseType: event.target.value })
                            }
                          />
                        </td>
                        <td>
                          <input
                            className="designer-input"
                            value={draft.length}
                            placeholder="—"
                            disabled={
                              Boolean(draft.original) && !capabilities.modifyColumn
                            }
                            onChange={(event) =>
                              update(index, { length: event.target.value })
                            }
                          />
                        </td>
                        <td>
                          <input
                            className="designer-input"
                            value={draft.scale}
                            placeholder="—"
                            disabled={
                              Boolean(draft.original) && !capabilities.modifyColumn
                            }
                            onChange={(event) =>
                              update(index, { scale: event.target.value })
                            }
                          />
                        </td>
                        <td className="designer-check">
                          <input
                            type="checkbox"
                            checked={draft.notNull}
                            disabled={
                              Boolean(draft.original) && !capabilities.modifyColumn
                            }
                            onChange={(event) =>
                              update(index, { notNull: event.target.checked })
                            }
                          />
                        </td>
                        <td className="designer-check">
                          <input
                            type="checkbox"
                            checked={draft.generated !== null}
                            disabled={!capabilities.modifyColumn}
                            title={t("生成列（GENERATED ALWAYS AS）")}
                            onChange={(event) =>
                              update(index, {
                                generated: event.target.checked ? "" : null,
                              })
                            }
                          />
                        </td>
                        <td className="designer-check">
                          <input
                            type="checkbox"
                            checked={draft.primaryKey}
                            disabled={
                              !capabilities.modifyPrimaryKey && Boolean(draft.original)
                            }
                            title={
                              capabilities.modifyPrimaryKey
                                ? undefined
                                : t("该数据库不支持修改主键；需要重建表")
                            }
                            onChange={(event) =>
                              update(index, { primaryKey: event.target.checked })
                            }
                          />
                        </td>
                        <td className="designer-check">
                          <input
                            type="checkbox"
                            checked={draft.unique}
                            disabled={driver === "clickhouse"}
                            title={
                              driver === "clickhouse"
                                ? t("该数据库不支持唯一约束")
                                : undefined
                            }
                            onChange={(event) =>
                              update(index, { unique: event.target.checked })
                            }
                          />
                        </td>
                        <td>
                          <input
                            className="designer-input"
                            value={draft.comment ?? ""}
                            placeholder={capabilities.columnComment ? "" : t("不支持")}
                            disabled={
                              !capabilities.columnComment ||
                              (Boolean(draft.original) && !capabilities.modifyColumn)
                            }
                            onChange={(event) =>
                              update(index, { comment: event.target.value || null })
                            }
                          />
                        </td>
                        <td>
                          <button
                            className="btn btn-small"
                            onClick={(event) => {
                              event.stopPropagation();
                              toggleRemove(index);
                            }}
                            disabled={
                              (Boolean(draft.original) && !capabilities.dropColumn) ||
                              (creating && !draft.original)
                            }
                            title={
                              Boolean(draft.original) && !capabilities.dropColumn
                                ? t("该数据库不支持删除列")
                                : undefined
                            }
                          >
                            {draft.removed
                              ? t("撤销")
                              : draft.original
                                ? t("删除")
                                : t("移除")}
                          </button>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>

              {active ? (
                <div className="designer-attrs">
                  <div className="designer-attrs-title">
                    {t("字段属性 ·")} {active.name || t("（未命名）")}
                  </div>
                  <div className="designer-attrs-grid">
                    <label>
                      <span>{t("默认值")}</span>
                      <input
                        className="designer-input"
                        value={active.defaultValue ?? ""}
                        placeholder="NULL"
                        disabled={
                          Boolean(active.original) && !capabilities.modifyColumn
                        }
                        onChange={(event) =>
                          update(activeIndex, {
                            defaultValue: event.target.value || null,
                          })
                        }
                      />
                    </label>
                    <label className="designer-attr-check">
                      <input
                        type="checkbox"
                        checked={active.autoIncrement}
                        disabled={
                          !capabilities.autoIncrement ||
                          (Boolean(active.original) && !capabilities.modifyColumn)
                        }
                        title={
                          capabilities.autoIncrement
                            ? undefined
                            : t("该数据库不支持自增")
                        }
                        onChange={(event) =>
                          update(activeIndex, { autoIncrement: event.target.checked })
                        }
                      />
                      <span>{t("自动递增")}</span>
                    </label>
                    <label className="designer-attr-check">
                      <input
                        type="checkbox"
                        checked={active.unsigned}
                        disabled={
                          !capabilities.unsigned ||
                          (Boolean(active.original) && !capabilities.modifyColumn)
                        }
                        title={
                          capabilities.unsigned ? undefined : t("该数据库不支持无符号")
                        }
                        onChange={(event) =>
                          update(activeIndex, { unsigned: event.target.checked })
                        }
                      />
                      <span>{t("无符号")}</span>
                    </label>
                    <label className="designer-attr-check">
                      <input
                        type="checkbox"
                        checked={active.zerofill}
                        disabled={
                          !capabilities.zerofill ||
                          (Boolean(active.original) && !capabilities.modifyColumn)
                        }
                        title={
                          capabilities.zerofill ? undefined : t("该数据库不支持填充零")
                        }
                        onChange={(event) =>
                          update(activeIndex, { zerofill: event.target.checked })
                        }
                      />
                      <span>{t("填充零")}</span>
                    </label>
                  </div>
                  {active.generated !== null ? (
                    <label className="designer-generated">
                      <span>{t("生成表达式")}</span>
                      <input
                        className="designer-input"
                        value={active.generated}
                        placeholder={t("例如 price * qty")}
                        onChange={(event) =>
                          update(activeIndex, { generated: event.target.value })
                        }
                      />
                    </label>
                  ) : null}
                  {!capabilities.modifyColumn ? (
                    <div className="designer-note">
                      {t("该数据库不支持修改已有列的定义，只能新增或删除列。")}
                    </div>
                  ) : null}
                  {!capabilities.modifyPrimaryKey ? (
                    <div className="designer-note">
                      {t("该数据库不支持修改主键，主键列已锁定。")}
                    </div>
                  ) : null}
                </div>
              ) : null}
            </>
          )}

          {preview ? (
            <div className="designer-preview">
              <div className="designer-preview-head">{t("将执行的 SQL")}</div>
              <pre>{preview.join(";\n\n") || t("（无变更）")}</pre>
            </div>
          ) : null}
        </div>
      </div>
    </div>
  );
}
