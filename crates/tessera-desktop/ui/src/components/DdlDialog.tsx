import { save as saveDialog } from "../platform/dialog";
import { useState } from "react";
import { api } from "../api";
import { t } from "../i18n";
import { ReadOnlySql } from "./ReadOnlySql";

type Props = {
  table: string;
  ddl: string;
  driver?: string;
  onClose: () => void;
  /** 把 DDL 打开到新的查询标签页。 */
  onOpenInEditor?: (sql: string) => void;
};

export function DdlDialog({
  table,
  ddl,
  driver = "sqlite",
  onClose,
  onOpenInEditor,
}: Props) {
  const [note, setNote] = useState<string | null>(null);

  async function copy() {
    try {
      await navigator.clipboard.writeText(ddl);
    } catch {
      // 忽略：剪贴板不可用时用户仍可手动选择文本。
    }
  }

  async function saveFile() {
    try {
      const path = await saveDialog({
        defaultPath: `${table}.sql`,
        filters: [{ name: "SQL", extensions: ["sql"] }],
      });
      if (typeof path !== "string") return;
      await api.saveTextFile(path, ddl);
      setNote(t("已保存到 {0}", { 0: path }));
    } catch (error) {
      setNote(String(error));
    }
  }

  return (
    <div className="modal-mask" onMouseDown={onClose}>
      <div
        className="modal wide"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <div className="modal-head">
          <h2>DDL · {table}</h2>
          <button className="icon-btn" onClick={onClose} title={t("关闭")}>
            ×
          </button>
        </div>
        <div className="ddl-editor">
          <ReadOnlySql value={ddl} driver={driver} />
        </div>
        {note ? <div className="modal-note">{note}</div> : null}
        <div className="modal-foot">
          <button className="btn" onClick={() => void copy()}>
            {t("复制")}
          </button>
          <button className="btn" onClick={() => void saveFile()}>
            {t("保存为文件")}
          </button>
          {onOpenInEditor ? (
            <button
              className="btn"
              onClick={() => {
                onOpenInEditor(ddl);
                onClose();
              }}
            >
              {t("在编辑器中打开")}
            </button>
          ) : null}
          <span className="spacer" />
          <button className="btn primary" onClick={onClose}>
            {t("关闭")}
          </button>
        </div>
      </div>
    </div>
  );
}
