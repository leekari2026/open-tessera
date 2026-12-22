import { useMemo, useState, type CSSProperties } from "react";
import type { Model } from "../state";
import { connectionColor, connectionTypeLabel } from "../connectionType";
import type { Conn, DumpMode, ObjectKind, Profile, ServerObjectKind } from "../types";
import { capabilitiesOf, namespaceLabel } from "../types";
import { Icon } from "./Icon";
import type { MenuItem } from "./ContextMenu";
import { t } from "../i18n";

type Props = {
  model: Model;
  /** 连接树宽度（可拖拽，见 useResizableWidth）。 */
  width?: number;
  onNewConnection: () => void;
  onImportNavicat: () => void;
  /** 导入 Tessera 连接文件（.tconn）。 */
  onImportConnections: () => void;
  /** 导出 Tessera 连接文件（.tconn），从连接右键进来时预选该连接。 */
  onExportConnections: (profileIds?: string[]) => void;
  onOpenConnection: (profile: Profile) => void;
  onCloseConnection: (conn: Conn) => void;
  onEditProfile: (profile: Profile) => void;
  onDeleteProfile: (profile: Profile) => void;
  onNewQuery: (conn: Conn, namespace?: string | null) => void;
  onRefreshNamespaces: (conn: Conn) => void;
  onRefreshSchema: (conn: Conn, key: string) => void;
  onToggleNamespace: (conn: Conn, key: string) => void;
  /**
   * 选中树节点：`namespace` 为 `undefined` 表示选中的是连接节点本身。
   * App 用它决定「新建查询」默认落在哪个库。
   */
  onSelectNamespace: (
    conn: Conn,
    namespace: string | null | undefined,
  ) => void;
  onSelectDatabase: (conn: Conn, database: string) => void;
  /** 在某个库下新建表（打开设计器的新建模式）。 */
  onNewTable: (conn: Conn, namespace: string | null) => void;
  onOpenObjects: (
    conn: Conn,
    namespace: string | null,
    kind: ObjectKind,
  ) => void;
  /** 打开某个库的 ER 图（数据库节点右键）。 */
  onOpenEr: (conn: Conn, namespace: string | null) => void;
  /** 打开某个库的函数 / 存储过程列表。 */
  onOpenRoutines: (conn: Conn, namespace: string | null) => void;
  /** 库级维护（整库 ANALYZE / VACUUM / REINDEX，Navicat 的数据库右键维护）。 */
  onMaintainDatabase: (conn: Conn, namespace: string | null) => void;
  /** 打开长尾对象页签（事件 / 表空间 / 扩展）。 */
  onOpenServerObjects: (
    conn: Conn,
    namespace: string | null,
    kind: ServerObjectKind,
  ) => void;
  /** SQLite 查看主表（sqlite_master）。 */
  onOpenMasterTable: (conn: Conn, namespace: string | null) => void;
  /**
   * 导出整个库为 .sql（数据库节点右键）。
   *
   * `mode` 对应 Navicat 转储对话框的两档：`schema` 只导结构，
   * `all` 导结构 + 数据。大库只想迁表结构时，导数据纯属浪费时间。
   */
  onExportDatabase: (
    conn: Conn,
    namespace: string | null,
    mode: DumpMode,
  ) => void;
  /** 把 .sql 文件跑进这个库（数据库节点右键）。 */
  onImportDatabase: (conn: Conn, namespace: string | null) => void;
  /** 新建数据库（`acNewDatabase`）。 */
  onNewDatabase: (conn: Conn) => void;
  /** 删除数据库（`acDropDatabase`）。 */
  onDropDatabase: (conn: Conn, namespace: string | null) => void;
  /** 重命名数据库。 */
  onRenameDatabase: (conn: Conn, namespace: string | null) => void;
  onMenu: (x: number, y: number, items: MenuItem[]) => void;
  /** 把连接移动到分组（空字符串 = 移出分组）。 */
  onMoveProfile: (profileId: string, group: string) => void;
  /** 打开「隐藏的对象」对话框。 */
  onShowHidden: (profile: Profile) => void;
};

function namespaceOf(key: string): string | null {
  return key === "" ? null : key;
}

export function Sidebar({
  model,
  width,
  onNewConnection,
  onImportNavicat,
  onImportConnections,
  onExportConnections,
  onOpenConnection,
  onCloseConnection,
  onEditProfile,
  onDeleteProfile,
  onNewQuery,
  onRefreshNamespaces,
  onRefreshSchema,
  onToggleNamespace,
  onSelectNamespace,
  onSelectDatabase,
  onNewTable,
  onOpenObjects,
  onOpenEr,
  onOpenRoutines,
  onMaintainDatabase,
  onOpenServerObjects,
  onOpenMasterTable,
  onExportDatabase,
  onImportDatabase,
  onNewDatabase,
  onDropDatabase,
  onRenameDatabase,
  onMenu,
  onMoveProfile,
  onShowHidden,
}: Props) {
  const conns = Object.values(model.conns);
  const [selectedConn, setSelectedConn] = useState<string | null>(null);
  const [collapsedGroups, setCollapsedGroups] = useState<Set<string>>(new Set());
  const [dragOverGroup, setDragOverGroup] = useState<string | null>(null);

  /** 把连接按 `a/b` 分组展开成扁平的「分组头 + 连接」节点列表。 */
  const nodes = useMemo(() => {
    type Node =
      | { type: "group"; path: string; label: string; depth: number }
      | { type: "profile"; profile: Profile };
    const sorted = model.profiles
      .slice()
      .sort(
        (left, right) =>
          (left.group || "").localeCompare(right.group || "") ||
          left.name.localeCompare(right.name),
      );
    const emitted = new Set<string>();
    const out: Node[] = [];
    let lastGroup = "";
    for (const profile of sorted) {
      const group = profile.group || "";
      if (group !== lastGroup) {
        let prefix = "";
        for (const segment of group.split("/").filter(Boolean)) {
          prefix = prefix ? `${prefix}/${segment}` : segment;
          if (!emitted.has(prefix)) {
            emitted.add(prefix);
            out.push({
              type: "group",
              path: prefix,
              label: segment,
              depth: prefix.split("/").length - 1,
            });
          }
        }
        lastGroup = group;
      }
      out.push({ type: "profile", profile });
    }
    return out;
  }, [model.profiles]);

  const hiddenByGroup = (group: string): boolean =>
    Array.from(collapsedGroups).some(
      (path) => group === path || group.startsWith(`${path}/`),
    );

  const [selectedNs, setSelectedNs] = useState<string | null>(null);
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set());

  function toggleConnection(id: string) {
    setCollapsed((previous) => {
      const next = new Set(previous);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }

  function connectionMenu(profile: Profile, conn?: Conn) {
    const connected = conn?.status === "connected";
    const connecting = conn?.status === "connecting";
    const items: MenuItem[] = [];
    if (connected || connecting) {
      items.push({
        label: t("关闭连接"),
        disabled: !connected,
        onClick: () => conn && onCloseConnection(conn),
      });
    } else {
      items.push({ label: t("打开连接"), onClick: () => onOpenConnection(profile) });
    }
    items.push({
      label: t("新建查询"),
      disabled: !connected,
      onClick: () => conn && onNewQuery(conn),
    });
    items.push({
      label: t("隐藏的对象..."),
      onClick: () => onShowHidden(profile),
    });
    const caps = capabilitiesOf(model.drivers, profile.driver);
    if (caps.createNamespace) {
      items.push({
        // 对应连接节点右键的「新建数据库」。
        label: t("新建数据库..."),
        disabled: !connected,
        onClick: () => conn && onNewDatabase(conn),
      });
    }
    items.push({ separator: true });
    items.push({ label: t("编辑连接..."), onClick: () => onEditProfile(profile) });
    items.push({
      label: t("导出连接..."),
      onClick: () => onExportConnections([profile.id]),
    });
    items.push({
      label: t("删除连接"),
      danger: true,
      onClick: () => onDeleteProfile(profile),
    });
    items.push({ separator: true });
    items.push({
      label: t("刷新"),
      disabled: !connected,
      onClick: () => conn && onRefreshNamespaces(conn),
    });
    return items;
  }

  function namespaceMenu(profile: Profile, conn: Conn, key: string) {
    const namespace = namespaceOf(key);
    const caps = capabilitiesOf(model.drivers, profile.driver);
    const label = caps.browseKeys ? `DB ${key}` : namespaceLabel(key);
    // 菜单项按驱动声明的能力渲染：Redis/Mongo 没有 DDL，SQLite 不能建库，
    // 这些差异都由 `Driver::schema_capabilities()` 决定，前端不写死驱动名。
    const items: MenuItem[] = [
      {
        label: t("打开数据库"),
        onClick: () => onOpenObjects(conn, namespace, "table"),
      },
      {
        // 从某个库右键新建查询时，窗口直接钉在这个库上
        // （对应查询窗口的库/模式初值）。
        label: t("新建查询"),
        onClick: () => onNewQuery(conn, namespace),
      },
    ];
    // 没有表结构的库（Redis 的键、Mongo 的集合）画不出 ER 图。
    if (caps.hasTables) {
      items.push({ label: t("新建表..."), onClick: () => onNewTable(conn, namespace) });
      items.push({ label: t("ER 图"), onClick: () => onOpenEr(conn, namespace) });
    }
    if (caps.hasRoutines) {
      items.push({ label: t("函数"), onClick: () => onOpenRoutines(conn, namespace) });
    }
    if (caps.maintenanceDatabase) {
      items.push({
        label: t("维护数据库..."),
        onClick: () => onMaintainDatabase(conn, namespace),
      });
    }
    if (caps.hasMasterTable) {
      items.push({
        label: t("查看主表"),
        onClick: () => onOpenMasterTable(conn, namespace),
      });
    }

    if (caps.dumpSql || caps.runSqlFile) {
      items.push({ separator: true });
      if (caps.dumpSql) {
        // 对应 Navicat 的「转储 SQL 文件」：两档收在子菜单里，
        // 免得右键菜单被同一个动作的两个变体占两行。
        items.push({
          label: t("导出 SQL"),
          children: [
            {
              label: t("仅结构"),
              onClick: () => onExportDatabase(conn, namespace, "schema"),
            },
            {
              label: t("结构及数据"),
              onClick: () => onExportDatabase(conn, namespace, "all"),
            },
          ],
        });
      }
      if (caps.runSqlFile) {
        items.push({
          // 对应「运行 SQL 文件」（NICON_EXECUTESQLFILE）。
          label: t("运行 SQL 文件..."),
          onClick: () => onImportDatabase(conn, namespace),
        });
      }
    }

    if (caps.createNamespace || caps.renameNamespace || caps.dropNamespace) {
      items.push({ separator: true });
      if (caps.createNamespace) {
        items.push({
          label: t("新建数据库..."),
          onClick: () => onNewDatabase(conn),
        });
      }
      if (caps.renameNamespace) {
        items.push({
          label: t("重命名数据库..."),
          onClick: () => onRenameDatabase(conn, namespace),
        });
      }
      if (caps.dropNamespace) {
        // 破坏性操作放在最后，并与其它项隔开。
        items.push({
          label: t("删除数据库「{0}」", { 0: label }),
          danger: true,
          onClick: () => onDropDatabase(conn, namespace),
        });
      }
    }

    items.push(
      { separator: true },
      { label: t("刷新"), onClick: () => onRefreshSchema(conn, key) },
      { separator: true },
      { label: t("编辑连接..."), onClick: () => onEditProfile(profile) },
    );
    return items;
  }

  return (
    <aside
      className="sidebar"
      style={
        width
          ? ({ "--sidebar-width": `${width}px` } as React.CSSProperties)
          : undefined
      }
    >
      <div className="tree-header">
        <span>{t("我的连接")}</span>
        <span className="tree-header-count">{model.profiles.length}</span>
        <span className="spacer" />
        <button
          className="icon-btn light"
          title={t("新建连接")}
          onClick={onNewConnection}
        >
          <Icon name="plus" size={14} />
        </button>
      </div>

      <div
        className="sidebar-list"
        onDragOver={(event) => {
          if (event.target === event.currentTarget) event.preventDefault();
        }}
        onDrop={(event) => {
          if (event.target !== event.currentTarget) return;
          event.preventDefault();
          const id = event.dataTransfer.getData("text/tessera-profile");
          if (id) onMoveProfile(id, "");
          setDragOverGroup(null);
        }}
      >
        {model.profiles.length === 0 ? (
          <div className="sidebar-empty">
            {t("还没有连接。")}<button className="link" onClick={onNewConnection}>
              {t("新建一个")}</button>
            {t("，或")}<button className="link" onClick={onImportNavicat}>
              {t("导入 Navicat 连接")}</button>
            {t("，或")}<button className="link" onClick={onImportConnections}>
              {t("导入 Tessera 连接")}</button>
            。
          </div>
        ) : null}

        {nodes.map((node) => {
          if (node.type === "group") {
            const collapsed = collapsedGroups.has(node.path);
            const count = model.profiles.filter(
              (profile) =>
                (profile.group || "") === node.path ||
                (profile.group || "").startsWith(`${node.path}/`),
            ).length;
            return (
              <div
                key={`g-${node.path}`}
                className={`tree-group${collapsed ? " collapsed" : ""}${
                  dragOverGroup === node.path ? " drop" : ""
                }`}
                style={{ paddingLeft: 8 + node.depth * 12 }}
                onClick={() =>
                  setCollapsedGroups((previous) => {
                    const next = new Set(previous);
                    if (next.has(node.path)) next.delete(node.path);
                    else next.add(node.path);
                    return next;
                  })
                }
                onDragOver={(event) => {
                  event.preventDefault();
                  event.stopPropagation();
                  setDragOverGroup(node.path);
                }}
                onDragLeave={() => setDragOverGroup(null)}
                onDrop={(event) => {
                  event.preventDefault();
                  event.stopPropagation();
                  const id = event.dataTransfer.getData("text/tessera-profile");
                  if (id) onMoveProfile(id, node.path);
                  setDragOverGroup(null);
                }}
                title={t("拖到这里把连接放进分组")}
              >
                <span className={`chevron${collapsed ? "" : " open"}`}>
                  <Icon name="chevron" size={9} />
                </span>
                <span className="tree-group-name">{node.label}</span>
                <span className="tree-group-count">{count}</span>
              </div>
            );
          }
          if (hiddenByGroup(node.profile.group || "")) return null;
          const profile = node.profile;
          const conn = conns.find((item) => item.profileId === profile.id);
          const connected = conn?.status === "connected";
          const caps = capabilitiesOf(model.drivers, profile.driver);
          const canBrowse =
            caps.browseKeys ||
            caps.browseCollections ||
            (model.drivers.find((item) => item.name === profile.driver)
              ?.supportsTables ??
              true);
          const open =
            connected && conn ? !collapsed.has(conn.id) : false;
          // 连接颜色：自定义颜色或连接类型的默认色，色条与图标都用它。
          const color = connectionColor(profile);
          const typeName = connectionTypeLabel(profile.connectionType);

          return (
            <div
              className="profile"
              key={profile.id}
              draggable
              onDragStart={(event) => {
                event.dataTransfer.setData("text/tessera-profile", profile.id);
                event.dataTransfer.effectAllowed = "move";
              }}
              onDragEnd={() => setDragOverGroup(null)}
            >
              <div
                className={`tree-conn${connected ? " on" : ""}${
                  conn?.tx ? " tx" : ""
                }${selectedConn === profile.id ? " selected" : ""}`}
                style={{ "--conn-color": color } as CSSProperties}
                onClick={() => {
                  setSelectedConn(profile.id);
                  setSelectedNs(null);
                  // 选中连接节点本身：新建查询按「最近操作的库」走默认逻辑。
                  if (conn && connected) onSelectNamespace(conn, undefined);
                }}
                onDoubleClick={() => {
                  if (!connected && conn?.status !== "connecting") {
                    onOpenConnection(profile);
                  }
                }}
                onContextMenu={(event) => {
                  event.preventDefault();
                  setSelectedConn(profile.id);
                  onMenu(
                    event.clientX,
                    event.clientY,
                    connectionMenu(profile, conn),
                  );
                }}
                title={t("{0}连接 · 双击打开连接，右键更多操作", { 0: typeName })}
              >
                <span
                  className="conn-color-bar"
                  title={t("{0}连接", { 0: typeName })}
                />
                <span
                  className={`chevron${open ? " open" : ""}`}
                  onClick={(event) => {
                    event.stopPropagation();
                    if (!connected) onOpenConnection(profile);
                    else if (conn) toggleConnection(conn.id);
                  }}
                >
                  <Icon name="chevron" size={10} />
                </span>
                <Icon name="database" size={15} className="conn-icon" />
                <span className="tree-label">{profile.name}</span>
                {conn?.status === "connecting" ||
                conn?.status === "reconnecting" ? (
                  <span className="mini-spinner" />
                ) : null}
                <span className="tree-badge">{profile.driver}</span>
              </div>

              {conn?.status === "connecting" ? (
                <div className="conn-hint">{t("正在连接…")}</div>
              ) : null}
              {conn?.status === "reconnecting" ? (
                <div className="conn-hint">{t("连接已断开，正在重连…")}</div>
              ) : null}
              {/* 连接失败的原因不贴在这里，由 App 弹窗给出（见 errorQueue）。 */}
              {conn?.status === "closed" ? (
                <div className="conn-hint">{t("连接已关闭")}</div>
              ) : null}

              {connected && conn && open ? (
                <div
                  className={`tree${
                    profile.driver === "postgres" && profile.database
                      ? " with-db"
                      : ""
                  }`}
                >
                  {profile.driver === "postgres" ? (
                    <div className="tree-db-row">
                      <span className="cat-gutter" />
                      <Icon name="database" size={13} className="conn-icon" />
                      <select
                        className="tree-db-select"
                        value={conn.currentDatabase ?? profile.database}
                        onChange={(event) =>
                          onSelectDatabase(conn, event.target.value)
                        }
                        title={t("切换数据库")}
                      >
                        {(conn.databases && conn.databases.length
                          ? conn.databases
                          : [profile.database]
                        )
                          .filter(Boolean)
                          .map((database) => (
                            <option key={database} value={database}>
                              {database}
                            </option>
                          ))}
                      </select>
                    </div>
                  ) : null}
                  {(conn.namespaces.length ? conn.namespaces : [""]).map(
                    (key) => {
                      const namespace = namespaceOf(key);
                      const tables = conn.tables[key];
                      const expanded = Boolean(conn.expanded[key]);
                      const loading = Boolean(conn.loading[key]);
                      const nsKey = `${conn.id}:${key}`;
                      return (
                        <div key={key || "default"}>
                          <div
                            className={`tree-ns${
                              selectedNs === nsKey ? " selected" : ""
                            }`}
                            onClick={() => {
                              // 连接行和库行只高亮一个：同时选中两行会让人
                              // 分不清「当前操作的是哪个库」。
                              setSelectedConn(null);
                              setSelectedNs(nsKey);
                              // 告诉 App 这是「最近操作过的库」：
                              // 新建查询（Ctrl+Q / 工具栏按钮）默认落在这里，
                              // 而不是下拉列表的第一项。
                              onSelectNamespace(conn, namespace);
                            }}
                            onDoubleClick={() => {
                              setSelectedConn(null);
                              setSelectedNs(nsKey);
                              onSelectNamespace(conn, namespace);
                              onOpenObjects(conn, namespace, "table");
                            }}
                            onContextMenu={(event) => {
                              event.preventDefault();
                              setSelectedConn(null);
                              setSelectedNs(nsKey);
                              onSelectNamespace(conn, namespace);
                              onMenu(
                                event.clientX,
                                event.clientY,
                                namespaceMenu(profile, conn, key),
                              );
                            }}
                          >
                            <span
                              className={`chevron${expanded ? " open" : ""}`}
                              onClick={(event) => {
                                event.stopPropagation();
                                onToggleNamespace(conn, key);
                              }}
                            >
                              <Icon name="chevron" size={10} />
                            </span>
                            <Icon name="folder" size={14} className="ns-icon" />
                            <span className="tree-label">
                              {caps.browseKeys
                                ? `DB ${key}`
                                : namespaceLabel(key)}
                            </span>
                            {loading ? <span className="mini-spinner" /> : null}
                          </div>

                          {expanded ? (
                            <div className="tree-body">
                              {!canBrowse ? (
                                <div className="tree-note">
                                  {t("该驱动暂不支持对象浏览")}</div>
                              ) : null}
                              {canBrowse ? (
                                <>
                              {caps.browseKeys || caps.browseCollections ? (
                                <div
                                  className="tree-cat"
                                  onClick={() => {
                                    onSelectNamespace(conn, namespace);
                                    onOpenObjects(conn, namespace, "table");
                                  }}
                                  onDoubleClick={() =>
                                    onOpenObjects(conn, namespace, "table")
                                  }
                                >
                                  <span className="cat-gutter" />
                                  <Icon
                                    name={caps.browseKeys ? "key" : "table"}
                                    size={13}
                                    className="cat-icon table"
                                  />
                                  <span>
                                    {caps.browseKeys ? t("键") : t("集合")}
                                  </span>
                                  <span className="count">
                                    {tables ? tables.length : ""}
                                  </span>
                                </div>
                              ) : (
                                <>
                              <div
                                className="tree-cat"
                                onClick={() => {
                                  onSelectNamespace(conn, namespace);
                                  onOpenObjects(conn, namespace, "table");
                                }}
                                onDoubleClick={() =>
                                  onOpenObjects(conn, namespace, "table")
                                }
                              >
                                <span className="cat-gutter" />
                                <Icon
                                  name="table"
                                  size={13}
                                  className="cat-icon table"
                                />
                                <span>{t("表")}</span>
                                <span className="count">
                                  {tables
                                    ? tables.filter(
                                        (table) => table.kind === "table",
                                      ).length
                                    : ""}
                                </span>
                              </div>
                              <div
                                className="tree-cat"
                                onClick={() => {
                                  onSelectNamespace(conn, namespace);
                                  onOpenObjects(conn, namespace, "view");
                                }}
                                onDoubleClick={() =>
                                  onOpenObjects(conn, namespace, "view")
                                }
                              >
                                <span className="cat-gutter" />
                                <Icon
                                  name="view"
                                  size={13}
                                  className="cat-icon view"
                                />
                                <span>{t("视图")}</span>
                                <span className="count">
                                  {tables
                                    ? tables.filter(
                                        (table) => table.kind === "view",
                                      ).length
                                    : ""}
                                </span>
                              </div>
                              {(tables ?? []).some(
                                (table) => table.kind === "matview",
                              ) ? (
                                <div
                                  className="tree-cat"
                                  onClick={() => {
                                    onSelectNamespace(conn, namespace);
                                    onOpenObjects(conn, namespace, "matview");
                                  }}
                                  onDoubleClick={() =>
                                    onOpenObjects(conn, namespace, "matview")
                                  }
                                >
                                  <span className="cat-gutter" />
                                  <Icon
                                    name="view"
                                    size={13}
                                    className="cat-icon view"
                                  />
                                  <span>{t("物化视图")}</span>
                                  <span className="count">
                                    {tables?.filter(
                                      (table) => table.kind === "matview",
                                    ).length}
                                  </span>
                                </div>
                              ) : null}
                              {(tables ?? []).some(
                                (table) => table.kind === "sequence",
                              ) ? (
                                <div
                                  className="tree-cat"
                                  onClick={() => {
                                    onSelectNamespace(conn, namespace);
                                    onOpenObjects(conn, namespace, "sequence");
                                  }}
                                  onDoubleClick={() =>
                                    onOpenObjects(conn, namespace, "sequence")
                                  }
                                >
                                  <span className="cat-gutter" />
                                  <Icon
                                    name="table"
                                    size={13}
                                    className="cat-icon table"
                                  />
                                  <span>{t("序列")}</span>
                                  <span className="count">
                                    {tables?.filter(
                                      (table) => table.kind === "sequence",
                                    ).length}
                                  </span>
                                </div>
                              ) : null}
                              {capabilitiesOf(model.drivers, profile.driver).hasRoutines ? (
                                <div
                                  className="tree-cat"
                                  onClick={() => {
                                    onSelectNamespace(conn, namespace);
                                    onOpenRoutines(conn, namespace);
                                  }}
                                  onDoubleClick={() =>
                                    onOpenRoutines(conn, namespace)
                                  }
                                >
                                  <span className="cat-gutter" />
                                  <Icon
                                    name="function"
                                    size={13}
                                    className="cat-icon"
                                  />
                                  <span>{t("函数")}</span>
                                </div>
                              ) : null}
                              {caps.hasEvents ? (
                                <div
                                  className="tree-cat"
                                  onClick={() => {
                                    onSelectNamespace(conn, namespace);
                                    onOpenServerObjects(conn, namespace, "event");
                                  }}
                                  onDoubleClick={() =>
                                    onOpenServerObjects(conn, namespace, "event")
                                  }
                                >
                                  <span className="cat-gutter" />
                                  <Icon name="clock" size={13} className="cat-icon" />
                                  <span>{t("事件")}</span>
                                </div>
                              ) : null}
                              {caps.hasTablespaces ? (
                                <div
                                  className="tree-cat"
                                  onClick={() => {
                                    onSelectNamespace(conn, namespace);
                                    onOpenServerObjects(conn, namespace, "tablespace");
                                  }}
                                  onDoubleClick={() =>
                                    onOpenServerObjects(conn, namespace, "tablespace")
                                  }
                                >
                                  <span className="cat-gutter" />
                                  <Icon name="database" size={13} className="cat-icon" />
                                  <span>{t("表空间")}</span>
                                </div>
                              ) : null}
                              {caps.hasExtensions ? (
                                <div
                                  className="tree-cat"
                                  onClick={() => {
                                    onSelectNamespace(conn, namespace);
                                    onOpenServerObjects(conn, namespace, "extension");
                                  }}
                                  onDoubleClick={() =>
                                    onOpenServerObjects(conn, namespace, "extension")
                                  }
                                >
                                  <span className="cat-gutter" />
                                  <Icon name="plus" size={13} className="cat-icon" />
                                  <span>{t("扩展")}</span>
                                </div>
                              ) : null}
                              {caps.hasTypes ? (
                                <div
                                  className="tree-cat"
                                  onClick={() => {
                                    onSelectNamespace(conn, namespace);
                                    onOpenServerObjects(conn, namespace, "type");
                                  }}
                                  onDoubleClick={() =>
                                    onOpenServerObjects(conn, namespace, "type")
                                  }
                                >
                                  <span className="cat-gutter" />
                                  <Icon name="model" size={13} className="cat-icon" />
                                  <span>{t("类型")}</span>
                                </div>
                              ) : null}
                                </>
                              )}
                                </>
                              ) : null}
                            </div>
                          ) : null}
                        </div>
                      );
                    },
                  )}
                </div>
              ) : null}
            </div>
          );
        })}
      </div>

      <div className="sidebar-foot">
        <span>{model.profiles.length} {t("个连接")}</span>
      </div>
    </aside>
  );
}
