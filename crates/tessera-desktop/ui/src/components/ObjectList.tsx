import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { confirm as confirmDialog } from "../platform/dialog";
import type { Conn, Driver, TableInfo, TableStat, Tab } from "../types";
import { quoteIdentifier } from "../sqlGenerator";
import {
  alterCapabilitiesOf,
  capabilitiesOf,
  namespaceLabel,
  objectFilterKey,
} from "../types";
import { api } from "../api";
import { formatSize, formatRows, statTitle } from "../stats";
import { Icon } from "./Icon";
import type { MenuItem } from "./ContextMenu";
import { t } from "../i18n";

type Props = {
  conn: Conn;
  tab: Tab;
  loading: boolean;
  /** 驱动列表，用于查当前驱动的对象操作能力。 */
  drivers: Driver[];
  /** 设置开关：对象列表显示表大小/行数。 */
  showStats?: boolean;
  onOpenTable: (conn: Conn, namespace: string | null, table: string) => void;
  /** 集合概要（MongoDB）：文档数、大小与索引。 */
  onCollectionInfo: (
    conn: Conn,
    namespace: string | null,
    collection: string,
  ) => void;
  onDdl: (conn: Conn, namespace: string | null, table: string) => void;
  /** 打开当前库的 ER 图。 */
  onOpenEr: (conn: Conn, namespace: string | null, table: string) => void;
  /** 生成常用 SQL。 */
  onGenerateSql: (conn: Conn, namespace: string | null, table: string) => void;
  /** 新建表（打开设计器的新建模式）。 */
  onCreateTable: (conn: Conn, namespace: string | null) => void;
  /** 导入 CSV / JSON 数据。 */
  onImportData: (conn: Conn, namespace: string | null, table?: string) => void;
  /** 表维护（ANALYZE / VACUUM …）。 */
  onMaintain: (
    conn: Conn,
    namespace: string | null,
    table: string,
    kind: string,
  ) => void;
  /** 清空表：DELETE 全表、不重置自增（Navicat 的清空表）。 */
  onClearTable: (conn: Conn, namespace: string | null, table: string) => void;
  /** 对象过滤：被隐藏的表 / 视图键。 */
  hiddenObjects: string[];
  /** 隐藏选中的对象。 */
  onHideObjects: (
    conn: Conn,
    namespace: string | null,
    names: string[],
  ) => void;
  /** 编辑表结构（打开表设计器）。 */
  onEditStructure: (conn: Conn, namespace: string | null, table: string) => void;
  /** 重命名表 / 视图（`acRenameTableChild`）。 */
  onRenameTable: (conn: Conn, namespace: string | null, table: string) => void;
  /**
   * 删除表 / 视图。批量时**一次确认**，不是逐个弹框。
   *
   * 带 `kind`：视图要用 `DROP VIEW`，MySQL 的 `DROP TABLE` 对视图会
   * 静默跳过，删完还在。
   */
  onDropTable: (
    conn: Conn,
    namespace: string | null,
    targets: { name: string; kind: string }[],
  ) => void;
  /** 复制表：`names` 是源表，`withData` 决定是否带数据。 */
  onDuplicateTables: (
    conn: Conn,
    namespace: string | null,
    names: string[],
    withData: boolean,
  ) => void;
  onRefresh: () => void;
  onMenu: (x: number, y: number, items: MenuItem[]) => void;
};

/**
 * 表格复制粘贴用的剪贴板载荷。
 *
 * 用自定义 MIME 而不是纯文本，是为了和「复制表名」区分开：
 * 从别的程序粘进来的纯文本不该被当成「复制表」。
 */
const TABLE_CLIPBOARD_MIME = "application/x-tessera-tables";

type TableClipboard = {
  namespace: string | null;
  names: string[];
};

/** 对象列表：数据库下的“表 / 视图”以列表形式展示。 */
export function ObjectList({
  conn,
  tab,
  loading,
  drivers,
  showStats = false,
  onOpenTable,
  onCollectionInfo,
  onDdl,
  onOpenEr,
  onGenerateSql,
  onCreateTable,
  onImportData,
  onMaintain,
  onClearTable,
  hiddenObjects,
  onHideObjects,
  onEditStructure,
  onRenameTable,
  onDropTable,
  onDuplicateTables,
  onRefresh,
  onMenu,
}: Props) {
  const namespace = tab.namespace ?? null;
  const category = tab.category ?? "table";
  const all = conn.tables[namespace ?? ""] ?? [];
  const hidden = new Set(hiddenObjects);
  const rows = all.filter(
    (table) =>
      table.kind === category &&
      !hidden.has(objectFilterKey(namespace, table.name)),
  );
  // 驱动声明了哪些对象操作可用（Redis 没有表 DDL，SQLite 不能建库…）。
  const caps = capabilitiesOf(drivers, conn.driver);
  const browseKeys = caps.browseKeys;
  const browseCollections = caps.browseCollections;
  const collectionLabel = browseKeys ? t("键") : t("集合");
  const maintenance =
    drivers.find((driver) => driver.name === conn.driver)?.maintenance ?? false;
  // 表设计器能力单独一份：SQLite 不能改列，ClickHouse 不能改主键。
  const alter = alterCapabilitiesOf(drivers, conn.driver);
  // 表大小/行数：一次查整库（对应 DBeaver 导航器统计），刷新后重取。
  const [stats, setStats] = useState<Record<string, TableStat>>({});
  const wantStats =
    showStats && !browseKeys && !browseCollections && conn.status === "connected";
  useEffect(() => {
    if (!wantStats) {
      setStats({});
      return;
    }
    let alive = true;
    api
      .tableStats(conn.id, namespace)
      .then((list) => {
        if (!alive) return;
        const map: Record<string, TableStat> = {};
        for (const item of list) map[item.name] = item;
        setStats(map);
      })
      .catch(() => {
        if (alive) setStats({});
      });
    return () => {
      alive = false;
    };
  }, [wantStats, conn.id, namespace, loading]);
  const hasStats = Object.keys(stats).length > 0;
  const categoryLabel = browseKeys || browseCollections
    ? collectionLabel
    : category === "table"
      ? t("表")
      : category === "matview"
        ? t("物化视图")
        : category === "sequence"
          ? t("序列")
          : t("视图");
  /** 选中集合。多选是这轮新加的：Ctrl+A 全选、Ctrl/Shift+点击、Shift+方向键。 */
  const [selected, setSelected] = useState<Set<string>>(() => new Set());
  /** Shift 多选的锚点行。 */
  const anchor = useRef<string | null>(null);
  const [filter, setFilter] = useState("");
  const bodyRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    setSelected(new Set());
    anchor.current = null;
    setFilter("");
  }, [tab.id]);

  const visible = useMemo(
    () =>
      filter
        ? rows.filter((row) =>
            row.name.toLowerCase().includes(filter.toLowerCase()),
          )
        : rows,
    [rows, filter],
  );

  /** 选中的对象名（按列表顺序，便于复制出稳定的顺序）。 */
  const selectedNames = useMemo(
    () => visible.filter((row) => selected.has(row.name)).map((row) => row.name),
    [visible, selected],
  );

  /**
   * 把表名换成带类型的删除目标。
   *
   * 视图和表混在一个列表里，删除语句不一样：视图要 `DROP VIEW`。
   * 这里统一从 `visible` 查类型，避免调用点各写一份判断。
   */
  const targetsOf = useCallback(
    (names: string[]): { name: string; kind: string }[] =>
      names.map((name) => {
        const row = visible.find((item) => item.name === name);
        return {
          name,
          kind: row?.kind ?? "table",
        };
      }),
    [visible],
  );

  const selectOnly = useCallback((name: string) => {
    setSelected(new Set([name]));
    anchor.current = name;
  }, []);

  const toggle = useCallback((name: string) => {
    setSelected((previous) => {
      const next = new Set(previous);
      if (next.has(name)) next.delete(name);
      else next.add(name);
      return next;
    });
    anchor.current = name;
  }, []);

  /** Shift 点击：从锚点到当前行的连续区间。 */
  const selectRange = useCallback(
    (name: string) => {
      const startName = anchor.current;
      const startIndex = startName
        ? visible.findIndex((row) => row.name === startName)
        : -1;
      const endIndex = visible.findIndex((row) => row.name === name);
      if (startIndex < 0 || endIndex < 0) {
        selectOnly(name);
        return;
      }
      const [from, to] =
        startIndex <= endIndex ? [startIndex, endIndex] : [endIndex, startIndex];
      setSelected(new Set(visible.slice(from, to + 1).map((row) => row.name)));
    },
    [visible, selectOnly],
  );

  const selectAll = useCallback(() => {
    setSelected(new Set(visible.map((row) => row.name)));
    anchor.current = visible[0]?.name ?? null;
  }, [visible]);

  /** 复制选中的表到系统剪贴板（自定义 MIME + 纯文本兜底）。 */
  const copySelection = useCallback(async () => {
    const names = selectedNames.length > 0 ? selectedNames : [];
    if (names.length === 0) return;
    const payload: TableClipboard = { namespace, names };
    try {
      // 自定义 MIME 让「粘贴成表」只认本应用复制的内容；
      // 纯文本同时写入，方便用户粘到别处。
      const item = new ClipboardItem({
        "text/plain": new Blob([names.join("\n")], { type: "text/plain" }),
        [TABLE_CLIPBOARD_MIME]: new Blob([JSON.stringify(payload)], {
          type: TABLE_CLIPBOARD_MIME,
        }),
      });
      await navigator.clipboard.write([item]);
    } catch {
      // 自定义 MIME 不被支持时退回纯文本；粘贴时再按「纯文本是否像表名」判断。
      try {
        await navigator.clipboard.writeText(names.join("\n"));
      } catch {
        // 剪贴板不可用：静默失败，用户仍可用右键菜单。
      }
    }
  }, [selectedNames, namespace]);

  /** 从剪贴板读取并复制表。 */
  const pasteTables = useCallback(async () => {
    if (!caps.duplicateTable) return;
    let payload: TableClipboard | null = null;
    try {
      const items = await navigator.clipboard.read();
      for (const item of items) {
        if (item.types.includes(TABLE_CLIPBOARD_MIME)) {
          const blob = await item.getType(TABLE_CLIPBOARD_MIME);
          payload = JSON.parse(await blob.text()) as TableClipboard;
          break;
        }
      }
    } catch {
      // 读剪贴板失败时下面会退回纯文本。
    }
    if (!payload) {
      try {
        const text = await navigator.clipboard.readText();
        const names = text
          .split("\n")
          .map((line) => line.trim())
          .filter((line) => /^[A-Za-z_][A-Za-z0-9_$]*$/.test(line));
        if (names.length > 0) payload = { namespace, names };
      } catch {
        return;
      }
    }
    if (!payload || payload.names.length === 0) return;
    onDuplicateTables(conn, namespace, payload.names, true);
  }, [caps.duplicateTable, conn, namespace, onDuplicateTables]);

  // 键盘：Ctrl+A 全选、Ctrl+C 复制、Ctrl+V 粘贴成表、上下键移动。
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      // 已被网格 / 编辑器等消费掉的键不再接管，否则网格里 ⌘C 复制的
      // 内容会被这里的复制表名覆盖，⌘V 也会误触发「粘贴成表」。
      if (event.defaultPrevented) return;
      // 焦点在输入框（搜索框）里时不接管，否则 Ctrl+A 会选不到输入框里的文字。
      const target = event.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.isContentEditable)
      ) {
        return;
      }
      const mod = event.ctrlKey || event.metaKey;
      const key = event.key.toLowerCase();

      if (mod && key === "a") {
        event.preventDefault();
        selectAll();
        return;
      }
      if (mod && key === "c") {
        if (selectedNames.length === 0) return;
        event.preventDefault();
        void copySelection();
        return;
      }
      if (mod && key === "v") {
        if (!caps.duplicateTable) return;
        event.preventDefault();
        void pasteTables();
        return;
      }
      if (key === "arrowdown" || key === "arrowup") {
        if (visible.length === 0) return;
        event.preventDefault();
        const current = selectedNames[selectedNames.length - 1];
        const index = current
          ? visible.findIndex((row) => row.name === current)
          : -1;
        const nextIndex =
          key === "arrowdown"
            ? Math.min(visible.length - 1, index + 1)
            : Math.max(0, index - 1);
        const name = visible[nextIndex]?.name;
        if (!name) return;
        if (event.shiftKey) selectRange(name);
        else selectOnly(name);
        return;
      }
      if (key === "escape") {
        setSelected(new Set());
        anchor.current = null;
        return;
      }
      if (key === "delete") {
        if (selectedNames.length === 0 || !caps.dropTable) return;
        event.preventDefault();
        // 上层一次确认全部（对话框里列出表名），不逐个弹框。
        onDropTable(
          conn,
          namespace,
          targetsOf(selectedNames),
        );
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [
    selectAll,
    selectOnly,
    selectRange,
    copySelection,
    pasteTables,
    selectedNames,
    visible,
    caps.duplicateTable,
    caps.dropTable,
    conn,
    namespace,
    onDropTable,
  ]);

  function menuFor(row: TableInfo, x: number, y: number) {
    // 右键点在已选中的行上时保留整个选区；点在未选中的行上则只选这一行。
    const inSelection = selected.has(row.name);
    if (!inSelection) selectOnly(row.name);
    const targets = inSelection ? selectedNames : [row.name];
    const isView = row.kind === "view";
    const multi = targets.length > 1;

    const items: MenuItem[] = [
      {
        label: browseKeys
          ? t("查看键")
          : browseCollections
            ? t("查看文档（前 100 条）")
            : t("打开表"),
        disabled: multi,
        onClick: () => {
          // 序列没有可浏览的数据页，打开它的 DDL 更有用。
          if (row.kind === "sequence") onDdl(conn, namespace, row.name);
          else onOpenTable(conn, namespace, row.name);
        },
      },
    ];
    if (browseCollections) {
      items.push({
        label: t("集合信息..."),
        disabled: multi,
        onClick: () => onCollectionInfo(conn, namespace, row.name),
      });
    }
    if (caps.hasTables) {
      items.push({
        label: t("查看 DDL"),
        disabled: multi,
        onClick: () => onDdl(conn, namespace, row.name),
      });
      items.push({
        label: t("查看关系图"),
        disabled: multi,
        onClick: () => onOpenEr(conn, namespace, row.name),
      });
      items.push({
        label: t("生成 SQL..."),
        disabled: multi,
        onClick: () => onGenerateSql(conn, namespace, row.name),
      });
      if (row.kind === "table") {
        items.push({
          label: t("导入数据..."),
          disabled: multi,
          onClick: () => onImportData(conn, namespace, row.name),
        });
      }
      // 物化视图也要能打开维护对话框（刷新物化视图）。
      if ((row.kind === "table" || row.kind === "matview") && maintenance) {
        items.push({
          label: t("维护..."),
          disabled: multi,
          onClick: () => onMaintain(conn, namespace, row.name, row.kind),
        });
      }
      // Navicat 的「清空表」：DELETE 全表、不重置自增，与 TRUNCATE 分开。
      if (caps.clearTable && row.kind === "table") {
        items.push({
          label: t("清空表..."),
          disabled: multi,
          onClick: () => onClearTable(conn, namespace, row.name),
        });
      }
    }
    if (alter.supported && caps.hasTables && row.kind === "table") {
      items.push({
        // 打开表设计器；视图不能这么改。
        label: t("编辑表结构..."),
        disabled: multi,
        onClick: () => onEditStructure(conn, namespace, row.name),
      });
    }
    if (caps.renameTable || caps.dropTable || caps.duplicateTable) {
      items.push({ separator: true });
    }
    if (caps.duplicateTable && row.kind === "table") {
      items.push({
        label: multi ? t("复制 {0} 个对象", { 0: targets.length }) : t("复制表..."),
        onClick: () => onDuplicateTables(conn, namespace, targets, true),
      });
    }
    if (caps.renameTable && (row.kind === "table" || row.kind === "view")) {
      items.push({
        label: isView ? t("重命名视图...") : t("重命名表..."),
        disabled: multi,
        onClick: () => onRenameTable(conn, namespace, row.name),
      });
    }
    if (caps.dropTable) {
      const dropLabel = multi
        ? t("删除 {0} 个对象", { 0: targets.length })
        : row.kind === "view"
          ? t("删除视图「{0}」", { 0: row.name })
          : row.kind === "matview"
            ? t("删除物化视图「{0}」", { 0: row.name })
            : row.kind === "sequence"
              ? t("删除序列「{0}」", { 0: row.name })
              : t("删除表「{0}」", { 0: row.name });
      items.push({
        // 破坏性操作单独放，避免和「复制名称」挨着被误点。
        label: dropLabel,
        danger: true,
        onClick: () => onDropTable(conn, namespace, targetsOf(targets)),
      });
    }
    items.push(
      {
        label: multi
          ? t("隐藏 {0} 个对象", { 0: targets.length })
          : t("隐藏此对象"),
        onClick: () => onHideObjects(conn, namespace, targets),
      },
      { separator: true },
      {
        label: multi ? t("复制 {0} 个名称", { 0: targets.length }) : t("复制名称"),
        onClick: () =>
          void navigator.clipboard.writeText(targets.join("\n")),
      },
      { separator: true },
      { label: t("刷新"), onClick: onRefresh },
    );
    onMenu(x, y, items);
  }

  return (
    <div className="object-pane">
      <div className="object-toolbar">
        <button className="btn small" onClick={onRefresh}>
          <Icon name="refresh" size={12} /> {t("刷新")}</button>
        {!browseKeys && category === "table" && caps.hasTables ? (
          <>
            <button
              className="btn small"
              onClick={() => onCreateTable(conn, namespace)}
              title={t("新建表")}
            >
              ＋ {t("新建表")}</button>
            <button
              className="btn small"
              onClick={() => onImportData(conn, namespace)}
              title={t("导入数据")}
            >
              {t("导入数据")}</button>
          </>
        ) : null}
        <span className="sep" />
        <span className="object-title">
          {namespaceLabel(namespace ?? "")} · {categoryLabel}
        </span>
        <span className="spacer" />
        <input
          className="object-filter"
          placeholder={t("搜索名称")}
          value={filter}
          onChange={(event) => setFilter(event.target.value)}
        />
      </div>

      <div className="object-scroll" ref={bodyRef}>
        {loading ? (
          <div className="object-empty">{t("加载中…")}</div>
        ) : visible.length === 0 ? (
          <div className="object-empty">
            {filter ? t("没有匹配的对象") : t("这个分类下还没有对象")}
          </div>
        ) : (
          <table className="object-table">
            <thead>
              <tr>
                <th style={{ width: 46 }} />
                <th>{t("名称")}</th>
                {wantStats && hasStats ? (
                  <th style={{ width: 120 }}>{t("大小")}</th>
                ) : null}
                {browseKeys ? <th>{t("详情")}</th> : null}
                <th style={{ width: 90 }}>{t("类型")}</th>
              </tr>
            </thead>
            <tbody>
              {visible.map((row) => (
                <tr
                  key={row.name}
                  className={selected.has(row.name) ? "selected" : ""}
                  onClick={(event) => {
                    if (event.shiftKey) selectRange(row.name);
                    else if (event.ctrlKey || event.metaKey) toggle(row.name);
                    else selectOnly(row.name);
                  }}
                  onDoubleClick={() => {
                    if (row.kind === "sequence") {
                      onDdl(conn, namespace, row.name);
                    } else {
                      onOpenTable(conn, namespace, row.name);
                    }
                  }}
                  onContextMenu={(event) => {
                    event.preventDefault();
                    menuFor(row, event.clientX, event.clientY);
                  }}
                  title={t("双击打开数据；Ctrl/Shift 点击多选")}
                >
                  <td className="object-icon">
                    <Icon
                      name={
                        browseKeys
                          ? "key"
                          : row.kind === "view" || row.kind === "matview"
                            ? "view"
                            : "table"
                      }
                      size={14}
                      className={`table-icon ${row.kind}`}
                    />
                  </td>
                  <td className="object-name">{row.name}</td>
                  {wantStats && hasStats ? (
                    <td
                      className="object-size"
                      title={statTitle(
                        stats[row.name]?.sizeBytes,
                        stats[row.name]?.indexBytes,
                        stats[row.name]?.rows,
                      )}
                    >
                      {formatSize(stats[row.name]?.sizeBytes) || "—"}
                      {formatRows(stats[row.name]?.rows) ? (
                        <span className="object-rows">
                          {formatRows(stats[row.name]?.rows)} {t("行")}
                        </span>
                      ) : null}
                    </td>
                  ) : null}
                  {browseKeys ? (
                    <td className="object-detail">{row.comment ?? ""}</td>
                  ) : null}
                  <td className="object-kind">
                    {browseKeys || browseCollections
                      ? collectionLabel
                      : row.kind === "view"
                        ? t("视图")
                        : row.kind === "matview"
                          ? t("物化视图")
                          : row.kind === "sequence"
                            ? t("序列")
                            : t("表")}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>

      <div className="object-foot">
        {selected.size > 0
          ? t("已选 {0} / {1} 个对象", { 0: selected.size, 1: visible.length })
          : t("{0} 个对象", { 0: visible.length.toLocaleString() })}
        {filter && visible.length !== rows.length
          ? t("（共 {0}）", { 0: rows.length })
          : ""}
        <span className="spacer" />
        {selected.size > 0
          ? t("Ctrl+C 复制 · Ctrl+V 粘贴为副本")
          : t("Ctrl+A 全选 · 双击打开数据")}
      </div>
    </div>
  );
}