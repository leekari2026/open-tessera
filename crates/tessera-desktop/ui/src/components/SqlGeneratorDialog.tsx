import { useMemo, useState } from "react";
import { t } from "../i18n";
import { generateSql, type GenerateKind, type GenerateTable } from "../sqlGenerator";

type Props = {
  table: GenerateTable;
  driver: string;
  namespace: string | null;
  onClose: () => void;
  /** 把生成的 SQL 打开到新的查询标签页。 */
  onOpenInEditor: (sql: string) => void;
};

const BASE_KINDS: { value: GenerateKind; label: string }[] = [
  { value: "select", label: "SELECT" },
  { value: "insert", label: "INSERT" },
  { value: "update", label: "UPDATE" },
  { value: "delete", label: "DELETE" },
  { value: "ddl", label: "CREATE TABLE" },
];

/** 方言特有的生成器：只在支持该语法的驱动下出现。 */
function kindsFor(driver: string): { value: GenerateKind; label: string }[] {
  if (driver === "postgres") {
    return [
      ...BASE_KINDS,
      { value: "insertOnConflict", label: "INSERT ... ON CONFLICT" },
      { value: "updateFrom", label: "UPDATE ... FROM" },
      { value: "deleteUsing", label: "DELETE ... USING" },
    ];
  }
  if (driver === "mysql") {
    return [...BASE_KINDS, { value: "replaceInto", label: "REPLACE INTO" }];
  }
  return BASE_KINDS;
}

/** 右键「生成 SQL」的对话框：选类型与选项，预览、复制或打开到编辑器。 */
export function SqlGeneratorDialog({
  table,
  driver,
  namespace,
  onClose,
  onOpenInEditor,
}: Props) {
  const kinds = useMemo(() => kindsFor(driver), [driver]);
  const [kind, setKind] = useState<GenerateKind>("select");
  const [qualified, setQualified] = useState(false);
  const [comments, setComments] = useState(false);
  const [excludeAuto, setExcludeAuto] = useState(true);

  const sql = useMemo(
    () =>
      generateSql(kind, table, driver, {
        namespace,
        qualified,
        includeComments: comments,
        excludeAutoIncrement: excludeAuto,
      }),
    [kind, table, driver, namespace, qualified, comments, excludeAuto],
  );

  async function copy() {
    try {
      await navigator.clipboard.writeText(sql);
    } catch {
      // 剪贴板不可用时用户仍可手动选中。
    }
  }

  return (
    <div className="modal-mask" onMouseDown={onClose}>
      <div className="modal wide" onMouseDown={(event) => event.stopPropagation()}>
        <div className="modal-head">
          <h2>{t("生成 SQL")} · {table.name}</h2>
          <button className="icon-btn" onClick={onClose} title={t("关闭")}>
            ×
          </button>
        </div>

        <div className="generator-options">
          <label className="generator-kind">
            <span>{t("类型")}</span>
            <select value={kind} onChange={(event) => setKind(event.target.value as GenerateKind)}>
              {kinds.map((item) => (
                <option key={item.value} value={item.value}>
                  {item.label}
                </option>
              ))}
            </select>
          </label>
          <label className="search-check">
            <input
              type="checkbox"
              checked={qualified}
              onChange={(event) => setQualified(event.target.checked)}
            />
            {t("使用全限定名")}
          </label>
          <label className="search-check">
            <input
              type="checkbox"
              checked={comments}
              onChange={(event) => setComments(event.target.checked)}
            />
            {t("包含注释")}
          </label>
          {kind === "insert" ? (
            <label className="search-check">
              <input
                type="checkbox"
                checked={excludeAuto}
                onChange={(event) => setExcludeAuto(event.target.checked)}
              />
              {t("排除自增列")}
            </label>
          ) : null}
        </div>

        <pre className="ddl-text generator-sql">{sql}</pre>

        <div className="modal-foot">
          <span className="spacer" />
          <button className="btn" onClick={() => void copy()}>
            {t("复制")}
          </button>
          <button
            className="btn"
            onClick={() => {
              onOpenInEditor(sql);
              onClose();
            }}
          >
            {t("在编辑器中打开")}
          </button>
          <button className="btn primary" onClick={onClose}>
            {t("关闭")}
          </button>
        </div>
      </div>
    </div>
  );
}
