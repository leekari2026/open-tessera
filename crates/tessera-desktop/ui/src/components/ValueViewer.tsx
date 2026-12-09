import { useEffect, useMemo, useRef, useState } from "react";
import { save as saveDialog } from "../platform/dialog";
import { api } from "../api";
import type { Cell, CellSource, FullCell } from "../types";
import { cellText } from "../types";
import { t } from "../i18n";
import {
  availableViews,
  bytesToText,
  hexDumpBytes,
  hexToBytes,
  isImageUrl,
  isSvgText,
  prettyXml,
  safeFileStem,
  sniffImage,
  type ViewKind,
} from "../valueViews";

type Props = {
  /** 列名，显示在标题栏。 */
  column: string;
  /** 列类型（用于推断可用的视图）。 */
  typeName?: string | null;
  value: Cell;
  /**
   * 值在后端结果存储里的位置。
   *
   * 结果事件里的 BLOB 只带几十字节的预览，要有它才能回取完整内容
   * （显示图片、完整 Hex）和另存为文件。
   */
  source?: CellSource | null;
  /** 传入后文本 / JSON / XML 视图可编辑并保存回单元格。 */
  onSave?: (text: string) => void;
  onClose: () => void;
};

/** BLOB 完整内容的读取状态。 */
type FullState =
  | { status: "idle" }
  | { status: "loading" }
  | { status: "ready"; cell: FullCell; bytes: Uint8Array<ArrayBuffer> | null }
  | { status: "error"; message: string };

const VIEW_LABELS: Record<ViewKind, string> = {
  text: t("文本"),
  hex: "Hex",
  json: "JSON",
  xml: "XML",
  image: t("图片"),
};

function prettyJson(text: string): string {
  try {
    return JSON.stringify(JSON.parse(text), null, 2);
  } catch {
    return text;
  }
}

function formatSize(bytes: number): string {
  if (bytes < 1024) return t("{0} 字节", { 0: bytes });
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

/**
 * 值查看器：文本 / Hex / 图片 / JSON / XML 五种视图。
 * 双击 BLOB 或长文本时弹出。
 *
 * BLOB 的完整内容在后端：打开时按 `source` 异步回取，读到之前先显示事件里带的预览。
 */
export function ValueViewer({
  column,
  typeName,
  value,
  source,
  onSave,
  onClose,
}: Props) {
  const views = useMemo(() => availableViews(value, typeName), [value, typeName]);
  const [view, setView] = useState<ViewKind>(views[0]);
  // 用户手动切过视图后就不再自动切换（比如读到图片后自动跳到「图片」）。
  const viewTouched = useRef(false);
  const [copied, setCopied] = useState(false);
  const [saved, setSaved] = useState<number | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [full, setFull] = useState<FullState>({ status: "idle" });
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");
  const [editError, setEditError] = useState<string | null>(null);

  const text = value === null ? "" : cellText(value);
  const isBlob = typeof value === "object" && value !== null;
  const bytes =
    full.status === "ready" && full.bytes ? full.bytes : null;

  // BLOB 一打开就去取完整内容；文本值本身已经是完整的，不用回取。
  useEffect(() => {
    if (!isBlob || !source) return;
    let cancelled = false;
    setFull({ status: "loading" });
    api
      .resultCell(source.connId, source.resultId, source.row, source.col)
      .then(
        (cell) => {
          if (cancelled) return;
          setFull({
            status: "ready",
            cell,
            bytes: cell.hex === null ? null : hexToBytes(cell.hex),
          });
        },
        (error: unknown) => {
          if (!cancelled) setFull({ status: "error", message: String(error) });
        },
      );
    return () => {
      cancelled = true;
    };
  }, [isBlob, source]);

  // 读到的内容是图片且用户还没选过视图时，直接切到「图片」。
  useEffect(() => {
    if (!bytes || viewTouched.current || !views.includes("image")) return;
    if (sniffImage(bytes)) setView("image");
  }, [bytes, views]);

  const imageKind = bytes ? sniffImage(bytes) : null;

  // 图片地址：BLOB 用对象 URL（用完要释放）；文本值可能是地址或 SVG。
  const imageUrl = useMemo(() => {
    if (view !== "image") return null;
    if (isBlob) {
      if (!bytes || !imageKind) return null;
      return URL.createObjectURL(new Blob([bytes], { type: imageKind.mime }));
    }
    if (isImageUrl(text)) return text.trim();
    if (isSvgText(text)) {
      return URL.createObjectURL(new Blob([text], { type: "image/svg+xml" }));
    }
    return null;
  }, [view, isBlob, bytes, imageKind, text]);

  useEffect(() => {
    return () => {
      if (imageUrl && imageUrl.startsWith("blob:")) URL.revokeObjectURL(imageUrl);
    };
  }, [imageUrl]);

  // XML 视图单独算：格式化出错时要同时显示提示和原文。
  const xml = useMemo(
    () => (view === "xml" ? prettyXml(text) : null),
    [view, text],
  );

  const body = useMemo(() => {
    switch (view) {
      case "hex": {
        // BLOB 优先用完整内容；还没读到时先显示事件里带的预览。
        const source: Uint8Array = isBlob
          ? bytes ?? hexToBytes(value.preview)
          : new TextEncoder().encode(text);
        const dump = hexDumpBytes(source);
        const total = isBlob ? value.__blob : source.length;
        const note =
          dump.shownBytes < total
            ? t("\n\n… 已显示前 {0}，共 {1}。「另存为」可导出完整内容。", { 0: formatSize(dump.shownBytes), 1: formatSize(total) })
            : "";
        return dump.text + note;
      }
      case "json":
        return prettyJson(text);
      case "xml":
        return xml?.text ?? text;
      case "image":
        return "";
      default:
        if (isBlob) {
          return bytes ? bytesToText(bytes) : t("<BLOB {0} 字节>", { 0: value.__blob });
        }
        return text;
    }
  }, [view, text, value, isBlob, bytes, xml]);

  async function copy() {
    try {
      await navigator.clipboard.writeText(body);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1200);
    } catch {
      // 剪贴板不可用时忽略：内容仍在面板里可手动选择。
    }
  }

  async function save() {
    if (!source) return;
    const isBlobValue = isBlob;
    const kind = isBlobValue && bytes ? sniffImage(bytes) : null;
    const extension =
      kind?.ext ??
      (isBlobValue ? "bin" : view === "json" ? "json" : view === "xml" ? "xml" : "txt");
    const path = await saveDialog({
      defaultPath: `${safeFileStem(column)}.${extension}`,
    });
    if (!path) return;
    setSaveError(null);
    try {
      setSaved(
        await api.saveResultCell(
          source.connId,
          source.resultId,
          source.row,
          source.col,
          path,
        ),
      );
    } catch (error) {
      setSaveError(String(error));
    }
  }

  function pickView(kind: ViewKind) {
    viewTouched.current = true;
    setView(kind);
  }

  /** 图片视图当前该显示什么提示（地址为空时）。 */
  function imageHint(): string | null {
    if (imageUrl) return null;
    if (!isBlob) {
      return t("这个文本值不是图片地址，也不是 SVG，无法显示为图片。");
    }
    if (full.status === "loading") return t("正在读取完整内容…");
    if (full.status === "error") return t("读取失败：{0}", { 0: full.message });
    if (!bytes || bytes.length === 0) return t("这是一个空的 BLOB（0 字节）。");
    if (!imageKind) {
      return t("无法识别的图片格式（支持 PNG / JPEG / GIF / BMP / WebP / ICO），请切换到 Hex 视图查看内容。");
    }
    return null;
  }

  /** 文本 / JSON / XML 可以编辑；Hex 与图片只读。 */
  const canEdit = Boolean(onSave) && (view === "text" || view === "json" || view === "xml");

  function beginEdit() {
    setEditError(null);
    setDraft(view === "json" ? prettyJson(text) : view === "xml" ? xml?.text ?? text : text);
    setEditing(true);
  }

  function commitEdit() {
    if (view === "json") {
      try {
        JSON.parse(draft);
      } catch (error) {
        setEditError(t("JSON 无效：{0}", { 0: String(error) }));
        return;
      }
    }
    if (view === "xml" && typeof DOMParser !== "undefined") {
      const parsed = new DOMParser().parseFromString(draft, "application/xml");
      if (parsed.querySelector("parsererror")) {
        setEditError(t("XML 无效，请检查标签是否闭合。"));
        return;
      }
    }
    onSave?.(draft);
    setEditing(false);
  }

  const blobStatus =
    isBlob && source
      ? full.status === "loading"
        ? t("正在读取完整内容…")
        : full.status === "error"
          ? t("读取失败：{0}", { 0: full.message })
          : full.status === "ready" && bytes
            ? t("已加载 {0}", { 0: formatSize(bytes.length) })
            : null
      : isBlob && !source
        ? t("只能显示预览：这个结果已经不能回取完整内容，请重新执行查询。")
        : null;

  return (
    <div className="value-viewer-backdrop" onClick={onClose}>
      <div
        className="value-viewer"
        onClick={(event) => event.stopPropagation()}
        role="dialog"
        aria-label={t("查看 {0}", { 0: column })}
      >
        <div className="value-viewer-head">
          <div className="value-viewer-title">
            <strong>{column}</strong>
            {typeName ? <span className="value-viewer-type">{typeName}</span> : null}
            <span className="value-viewer-size">
              {isBlob ? formatSize(value.__blob) : t("{0} 字符", { 0: text.length })}
            </span>
          </div>
          <div className="value-viewer-actions">
            {views.map((kind) => (
              <button
                key={kind}
                className={`btn small${view === kind ? " primary" : ""}`}
                onClick={() => pickView(kind)}
              >
                {VIEW_LABELS[kind]}
              </button>
            ))}
            {canEdit && !editing ? (
              <button className="btn small" onClick={beginEdit}>
                {t("编辑")}
              </button>
            ) : null}
            {editing ? (
              <>
                <button className="btn small primary" onClick={commitEdit}>
                  {t("保存")}
                </button>
                <button
                  className="btn small"
                  onClick={() => {
                    setEditing(false);
                    setEditError(null);
                  }}
                >
                  {t("取消")}
                </button>
              </>
            ) : null}
            <button className="btn small" onClick={() => void copy()}>
              {copied ? t("已复制") : t("复制")}
            </button>
            {source ? (
              <button className="btn small" onClick={() => void save()}>
                {saved === null ? t("另存为") : t("已保存 {0}", { 0: formatSize(saved) })}
              </button>
            ) : null}
            <button className="btn small" onClick={onClose}>
              {t("关闭")}</button>
          </div>
        </div>
        {blobStatus ? (
          <div
            className={`value-viewer-status${
              full.status === "error" ? " error" : ""
            }`}
          >
            {blobStatus}
          </div>
        ) : null}
        {saveError ? (
          <div className="value-viewer-status error">{t("保存失败：")}{saveError}</div>
        ) : null}
        {editError ? (
          <div className="value-viewer-status error">{editError}</div>
        ) : null}
        <div className="value-viewer-body">
          {editing ? (
            <textarea
              className="value-viewer-editor"
              value={draft}
              onChange={(event) => setDraft(event.target.value)}
              spellCheck={false}
            />
          ) : value === null ? (
            <div className="value-viewer-null">NULL</div>
          ) : view === "image" ? (
            imageUrl ? (
              <img className="value-viewer-image" src={imageUrl} alt={column} />
            ) : (
              <div className="value-viewer-null">{imageHint()}</div>
            )
          ) : view === "xml" && xml?.error ? (
            <>
              <div className="value-viewer-status error">{xml.error}</div>
              <pre className="value-viewer-text">{body}</pre>
            </>
          ) : (
            <pre className="value-viewer-text">{body}</pre>
          )}
        </div>
      </div>
    </div>
  );
}
