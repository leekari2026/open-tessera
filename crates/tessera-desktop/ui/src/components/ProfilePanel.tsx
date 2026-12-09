import { useState } from "react";
import { invoke } from "../platform/core";
import { t } from "../i18n";

/** 一列的剖析结果，与后端 `ColumnProfile` 对齐。 */
export type ColumnProfile = {
  column: string;
  typeName: string | null;
  total: number;
  nonNull: number;
  nulls: number;
  distinct: number | null;
  min: string | null;
  max: string | null;
  avg: string | null;
  top: [string, number][];
};

type Props = {
  connId: string;
  namespace: string | null;
  table: string;
  onClose: () => void;
};

/**
 * 数据剖析面板。
 *
 * 按列算统计：行数、空值、唯一值、min/max/avg、Top N 值。
 * 每列一次查询，所以列多时要等一会儿——面板上给了进度提示。
 */
export function ProfilePanel({ connId, namespace, table, onClose }: Props) {
  const [profiles, setProfiles] = useState<ColumnProfile[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [topN, setTopN] = useState(10);

  const run = async () => {
    setBusy(true);
    setError(null);
    try {
      const found = await invoke<ColumnProfile[]>("profile_table", {
        connId,
        namespace,
        table,
        options: {
          counts: true,
          distinct: true,
          numeric: true,
          topValues: true,
          topN,
        },
      });
      setProfiles(found);
    } catch (cause) {
      setError(String(cause));
      setProfiles([]);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="side-panel">
      <div className="side-panel-head">
        <strong>{t("数据剖析 ·")}{" "}{table}</strong>
        <div className="side-panel-actions">
          <button className="btn btn-small" onClick={() => void run()} disabled={busy}>
            {busy ? t("统计中…") : profiles.length ? t("重新统计") : t("开始统计")}
          </button>
          <button className="btn btn-small" onClick={onClose}>
            {t("关闭")}</button>
        </div>
      </div>

      <div className="search-options">
        <span className="transfer-note">Top N</span>
        <input
          className="profile-topn"
          type="number"
          min={1}
          max={50}
          value={topN}
          onChange={(event) => setTopN(Number(event.target.value) || 10)}
        />
      </div>

      {error ? <div className="side-panel-error">{error}</div> : null}

      <div className="side-panel-list">
        {profiles.length === 0 && !busy ? (
          <div className="side-panel-empty">
            {t("点「开始统计」分析这张表的每一列")}</div>
        ) : null}

        {profiles.map((profile) => (
          <div key={profile.column} className="profile-item">
            <div className="profile-head">
              <span className="profile-column">{profile.column}</span>
              {profile.typeName ? (
                <span className="profile-type">{profile.typeName}</span>
              ) : null}
            </div>

            <div className="profile-stats">
              <span>
                {t("总")}<strong>{profile.total.toLocaleString()}</strong>
              </span>
              <span>
                {t("空")}<strong>{profile.nulls.toLocaleString()}</strong>
                {profile.total > 0 ? (
                  <span className="profile-pct">
                    {((profile.nulls / profile.total) * 100).toFixed(1)}%
                  </span>
                ) : null}
              </span>
              {profile.distinct !== null ? (
                <span>
                  {t("唯一")}<strong>{profile.distinct.toLocaleString()}</strong>
                </span>
              ) : null}
            </div>

            {profile.min !== null || profile.avg !== null ? (
              <div className="profile-range">
                {profile.min !== null ? <span>{t("最小")}{" "}{profile.min}</span> : null}
                {profile.max !== null ? <span>{t("最大")}{" "}{profile.max}</span> : null}
                {profile.avg !== null ? <span>{t("平均")}{" "}{profile.avg}</span> : null}
              </div>
            ) : null}

            {profile.top.length > 0 ? (
              <div className="profile-top">
                {profile.top.map(([value, count], index) => (
                  <div key={`${value}-${index}`} className="profile-top-row">
                    <span className="profile-top-value" title={value}>
                      {value.length > 40 ? `${value.slice(0, 40)}…` : value}
                    </span>
                    <span className="profile-top-count">{count.toLocaleString()}</span>
                  </div>
                ))}
              </div>
            ) : null}
          </div>
        ))}
      </div>

      {namespace ? (
        <div className="side-panel-footnote">{namespace}</div>
      ) : null}
    </div>
  );
}