import type { Profile } from "../types";
import { t } from "../i18n";

type Props = {
  profile: Profile;
  /** 恢复指定的对象（传空数组表示全部恢复）。 */
  onRestore: (keys: string[]) => void;
  onClose: () => void;
};

function decode(key: string): { namespace: string; name: string } {
  const index = key.indexOf(String.fromCharCode(0));
  if (index < 0) return { namespace: "", name: key };
  return { namespace: key.slice(0, index), name: key.slice(index + 1) };
}

/** 连接属性里的「隐藏的对象」：查看并恢复。 */
export function HiddenObjectsDialog({ profile, onRestore, onClose }: Props) {
  const keys = profile.hiddenObjects ?? [];
  return (
    <div className="modal-mask" onMouseDown={onClose}>
      <div className="modal" onMouseDown={(event) => event.stopPropagation()}>
        <div className="modal-head">
          <h2>{t("隐藏的对象")} · {profile.name}</h2>
          <button className="icon-btn" onClick={onClose} title={t("关闭")}>
            ×
          </button>
        </div>
        <div className="hidden-object-list">
          {keys.length === 0 ? (
            <div className="side-panel-empty">{t("没有隐藏的对象")}</div>
          ) : (
            keys.map((key) => {
              const { namespace, name } = decode(key);
              return (
                <div key={key} className="hidden-object-row">
                  <span>
                    {namespace ? `${namespace}.` : ""}
                    {name}
                  </span>
                  <button className="link-btn" onClick={() => onRestore([key])}>
                    {t("恢复")}
                  </button>
                </div>
              );
            })
          )}
        </div>
        <div className="modal-foot">
          <span className="spacer" />
          {keys.length > 0 ? (
            <button className="btn" onClick={() => onRestore(keys)}>
              {t("全部恢复")}
            </button>
          ) : null}
          <button className="btn primary" onClick={onClose}>
            {t("关闭")}
          </button>
        </div>
      </div>
    </div>
  );
}
