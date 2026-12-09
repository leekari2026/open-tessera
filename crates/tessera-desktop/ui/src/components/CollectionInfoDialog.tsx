import { useEffect, useState } from "react";
import { api } from "../api";
import type { CollectionInfo, Conn } from "../types";
import { t } from "../i18n";
import {
  allIndexStatements,
  formatByteSize,
  formatDocumentCount,
  indexColumnText,
  indexCreateStatement,
  indexKind,
} from "../collectionInfo";

type Props = {
  conn: Conn;
  namespace: string | null;
  collection: string;
  onClose: () => void;
};

/**
 * MongoDB 集合概要：文档数、数据/存储大小与索引列表。
 *
 * 索引只读：可以复制等价 `createIndex` 语句，不在界面上编辑。
 */
export function CollectionInfoDialog({
  conn,
  namespace,
  collection,
  onClose,
}: Props) {
  const [info, setInfo] = useState<CollectionInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    setInfo(null);
    setError(null);
    api.collectionInfo(conn.id, namespace, collection).then(
      (value) => {
        if (!cancelled) setInfo(value);
      },
      (reason: unknown) => {
        if (!cancelled) setError(String(reason));
      },
    );
    return () => {
      cancelled = true;
    };
  }, [conn.id, namespace, collection]);

  async function copy(label: string, text: string) {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(label);
      window.setTimeout(() => setCopied(null), 1200);
    } catch {
      // 剪贴板不可用时忽略：语句仍在表格里可手动选择。
    }
  }

  const indexes = info?.indexes ?? [];

  return (
    <div className="value-viewer-backdrop" onClick={onClose}>
      <div
        className="value-viewer collection-info"
        onClick={(event) => event.stopPropagation()}
        role="dialog"
        aria-label={t("集合信息：{0}", { 0: collection })}
      >
        <div className="value-viewer-head">
          <div className="value-viewer-title">
            <strong>{collection}</strong>
            <span className="value-viewer-type">{t("集合")}</span>
          </div>
          <div className="value-viewer-actions">
            {indexes.length > 0 ? (
              <button
                className="btn small"
                onClick={() =>
                  void copy(t("全部"), allIndexStatements(collection, indexes))
                }
              >
                {copied === t("全部")
                  ? t("已复制")
                  : t("复制全部创建语句")}
              </button>
            ) : null}
            <button className="btn small" onClick={onClose}>
              {t("关闭")}
            </button>
          </div>
        </div>

        <div className="value-viewer-body collection-info-body">
          {error ? (
            <div className="value-viewer-status error">
              {t("读取集合信息失败：")}
              {error}
            </div>
          ) : !info ? (
            <div className="value-viewer-status">{t("正在读取集合信息…")}</div>
          ) : (
            <>
              <dl className="collection-info-facts">
                <div>
                  <dt>{t("文档数")}</dt>
                  <dd>{formatDocumentCount(info.count)}</dd>
                </div>
                <div>
                  <dt>{t("数据大小")}</dt>
                  <dd>{formatByteSize(info.sizeBytes)}</dd>
                </div>
                <div>
                  <dt>{t("存储大小")}</dt>
                  <dd>{formatByteSize(info.storageBytes)}</dd>
                </div>
                <div>
                  <dt>{t("索引")}</dt>
                  <dd>{indexes.length}</dd>
                </div>
              </dl>

              <table className="collection-info-indexes">
                <thead>
                  <tr>
                    <th>{t("索引名")}</th>
                    <th>{t("字段")}</th>
                    <th>{t("属性")}</th>
                    <th style={{ width: 110 }} />
                  </tr>
                </thead>
                <tbody>
                  {indexes.map((index) => {
                    const kind = indexKind(index);
                    return (
                      <tr key={index.name}>
                        <td className="mono">{index.name}</td>
                        <td className="mono">{indexColumnText(index)}</td>
                        <td>
                          {index.unique ? t("唯一") : t("普通")}
                          {kind ? ` · ${kind}` : ""}
                          {index.predicate ? ` · ${t("部分索引")}` : ""}
                        </td>
                        <td>
                          <button
                            className="btn small"
                            onClick={() =>
                              void copy(
                                index.name,
                                indexCreateStatement(collection, index),
                              )
                            }
                          >
                            {copied === index.name
                              ? t("已复制")
                              : t("复制创建语句")}
                          </button>
                        </td>
                      </tr>
                    );
                  })}
                  {indexes.length === 0 ? (
                    <tr>
                      <td colSpan={4} className="object-empty">
                        {t("这个集合还没有索引")}
                      </td>
                    </tr>
                  ) : null}
                </tbody>
              </table>
            </>
          )}
        </div>
      </div>
    </div>
  );
}
