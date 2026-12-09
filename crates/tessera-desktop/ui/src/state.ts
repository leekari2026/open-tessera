import type {
  Conn,
  Driver,
  Profile,
  ResultSet,
  SessionEvent,
  StatementStat,
  Tab,
  TableQuery,
} from "./types";
import { cellText, columnKey, isResultSet } from "./types";
import { resultNameOf } from "./sqlRun";
import { registerChunked, releaseResult } from "./resultChunks";
import { t } from "./i18n";

export type Model = {
  ready: boolean;
  drivers: Driver[];
  profiles: Profile[];
  conns: Record<string, Conn>;
  tabs: Tab[];
  activeTab: number | null;
  toast: string | null;
};

export const initialModel: Model = {
  ready: false,
  drivers: [],
  profiles: [],
  conns: {},
  tabs: [],
  activeTab: null,
  toast: null,
};

export type Action =
  | { type: "init"; drivers: Driver[]; profiles: Profile[] }
  | { type: "setProfiles"; profiles: Profile[] }
  | { type: "addConn"; conn: Conn }
  | { type: "dropConn"; connId: string }
  | { type: "toggleNs"; connId: string; key: string }
  | { type: "toggleCat"; connId: string; key: string }
  | { type: "toggleTable"; connId: string; key: string }
  | { type: "loading"; connId: string; key: string; value: boolean }
  | { type: "newTab"; tab: Tab }
  | { type: "closeTab"; id: number }
  | { type: "selectTab"; id: number }
  | { type: "setSql"; id: number; sql: string }
  | { type: "startQuery"; connId: string; tabId: number; reset: boolean }
  | { type: "pageQuery"; connId: string; tabId: number; page: number; pageSize?: number; query?: TableQuery }
  | { type: "startApply"; tabId: number }
  | { type: "finishApply"; tabId: number; message?: string }
  | { type: "closeTabs"; ids: number[] }
  | { type: "keyResult"; tabId: number; key: string; result: ResultSet }
  | { type: "startKey"; tabId: number }
  | { type: "queryError"; tabId: number; message: string }
  | { type: "setActiveResult"; tabId: number; index: number }
  | { type: "pinResult"; tabId: number; index: number; pinned: boolean }
  | { type: "setStatementTexts"; tabId: number; texts: string[] }
  | { type: "markSqlSaved"; id: number; path: string }
  | { type: "allowNoPkEdit"; tabId: number }
  | { type: "setQueryNamespace"; tabId: number; namespace: string | null }
  | { type: "selectNamespace"; connId: string; namespace: string | null }
  | { type: "renameTab"; tabId: number; title: string }
  | { type: "events"; connId: string; events: SessionEvent[] }
  | { type: "toast"; message: string | null };

function updateConn(model: Model, connId: string, fn: (conn: Conn) => Conn): Model {
  const conn = model.conns[connId];
  if (!conn) return model;
  return { ...model, conns: { ...model.conns, [connId]: fn(conn) } };
}

function updateTab(model: Model, tabId: number, fn: (tab: Tab) => Tab): Model {
  let found = false;
  const tabs = model.tabs.map((tab) => {
    if (tab.id !== tabId) return tab;
    found = true;
    return fn(tab);
  });
  return found ? { ...model, tabs } : model;
}

/**
 * 把一条语句的统计并入列表：同一下标的多条事件（重试、增量结果）覆盖旧值，
 * 成功后清掉之前的错误。
 */
function mergeStatementStat(
  existing: StatementStat[] | undefined,
  stat: StatementStat,
): StatementStat[] {
  const list = (existing ?? []).filter((item) => item.index !== stat.index);
  list.push(stat);
  return list.sort((left, right) => left.index - right.index);
}

function applyEvent(model: Model, connId: string, event: SessionEvent): Model {
  const conn = model.conns[connId];
  switch (event.type) {
    case "bootstrapWarning":
      // 提示由界面层 toast，不改变模型。
      return model;
    case "connected":
      return updateConn(model, connId, (c) => ({
        ...c,
        status: "connected",
        error: undefined,
      }));

    case "connectFailed":
      return updateConn(model, connId, (c) => ({
        ...c,
        status: "error",
        error: event.message,
      }));

    case "reconnecting":
      return updateConn(model, connId, (c) => ({
        ...c,
        status: "reconnecting",
        // 首次失败还没写 error，重试过程中保留最后一次失败原因给用户看。
        error: event.message || c.error,
        pending: [],
        tx: false,
      }));

    case "reconnected":
      return updateConn(model, connId, (c) => ({
        ...c,
        status: "connected",
        error: undefined,
        // 旧连接上的事务已经不存在了；后端的 TxState 也会跟着到，
        // 这里先清掉，避免中间态还亮着事务标记。
        tx: false,
      }));

    case "reconnectFailed":
      return updateConn(model, connId, (c) => ({
        ...c,
        status: "error",
        error: event.message,
        pending: [],
        tx: false,
      }));

    case "namespaces":
      return updateConn(model, connId, (c) => ({
        ...c,
        namespaces: event.namespaces,
      }));

    case "schema": {
      const key = event.namespace ?? "";
      return updateConn(model, connId, (c) => ({
        ...c,
        tables: { ...c.tables, [key]: event.tables },
        loading: { ...c.loading, [key]: false },
      }));
    }

    case "columns":
      return updateConn(model, connId, (c) => ({
        ...c,
        columns: {
          ...c.columns,
          [columnKey(event.namespace, event.table)]: event.columns,
        },
        loading: {
          ...c.loading,
          [columnKey(event.namespace, event.table)]: false,
        },
      }));

    case "catalog": {
      const key = event.namespace ?? "";
      return updateConn(model, connId, (c) => ({
        ...c,
        catalog: { ...c.catalog, [key]: event.tables },
      }));
    }

    case "ddl":
      // DDL 内容由 App 层直接弹窗，不进入表格状态。
      return model;

    case "connectionInfo":
      return updateConn(model, connId, (c) => ({
        ...c,
        serverVersion: event.version,
      }));

    case "keyDetail":
      // 由 App 层按 conn → key tab 的映射写入结果。
      return model;

    case "sessions":
      return updateConn(model, connId, (c) => ({
        ...c,
        sessions: event.sessions,
      }));

    case "locks":
      return updateConn(model, connId, (c) => ({
        ...c,
        locks: event.locks,
      }));

    case "sessionKilled":
      return updateConn(model, connId, (c) => ({
        ...c,
        sessions: (c.sessions ?? []).filter((item) => item.id !== event.id),
      }));

    case "alterDone":
      return model;

    case "alterFailed":
      return { ...model, toast: event.message };

    case "dumpDone":
    case "dumpFailed":
    case "dumpProgress":
    // 运行 SQL 文件同理：脚本由后端流式执行，进度和结果只驱动弹窗。
    case "scriptProgress":
    case "scriptFailure":
    case "scriptDone":
    case "scriptFailed":
      // 转储结果与进度由 App 层拦截（要弹进度弹窗），不进入表格状态。
      return model;

    case "schemaChanged":
    case "schemaChangeFailed":
    case "objectsDropped":
      // 库/表增删改由 App 层刷新目录并提示，不改表格状态。
      return model;

    case "databases":
      return updateConn(model, connId, (c) => ({
        ...c,
        databases: event.databases,
      }));

    case "databaseChanged":
      return updateConn(model, connId, (c) => ({
        ...c,
        currentDatabase: event.database,
        // 换库后旧的库/模式选中项已经不适用，别让新查询钉在失效的名字上。
        activeNamespace: undefined,
        namespaces: [],
        tables: {},
        columns: {},
        catalog: {},
        loading: {},
        expanded: {},
        expandedCats: {},
        expandedTables: {},
      }));

    case "result": {
      if (!conn) return model;
      const tabId = conn.pending[0];
      if (tabId === undefined) return model;
      // 带上后端的结果编号：值查看器凭它回取 BLOB 的完整内容。
      const result: ResultSet = { ...event.result, resultId: event.resultId };
      return updateTab(model, tabId, (tab) => {
        if (tab.kind === "table") {
          // 表数据页发两条语句：先取这一页，再数总行数。
          // 数据先到就先渲染，总行数到了再补分页条。
          if (event.index === 0) {
            releaseResult(connId, tab.results[0]);
            return {
              ...tab,
              results: [result, tab.results[1]],
              activeResult: 0,
              error: undefined,
              elapsedMs: event.result.elapsedMs,
            };
          }
          const raw = event.result.rows[0]?.[0];
          const text = typeof raw === "number" ? String(raw) : cellText(raw ?? null);
          const total = Number(text);
          releaseResult(connId, tab.results[1]);
          return {
            ...tab,
            total: Number.isFinite(total) ? total : 0,
            results: [tab.results[0], result],
          };
        }
        // 没有结果集的语句（INSERT / UPDATE / DDL）不占结果位：
        // 它们只影响行数，汇总在状态栏的总耗时/影响行数里。
        // 有结果集的按到达顺序追加，保证「结果 1、结果 2」连续编号。
        const visible = isResultSet(event.result);
        const stats = mergeStatementStat(tab.stats, {
          index: event.index,
          elapsedMs: event.result.elapsedMs,
          rows: visible ? event.result.rows.length : 0,
          affected: event.result.affectedRows ?? 0,
          resultIndex: visible ? tab.results.length : undefined,
        });
        if (!visible) return { ...tab, stats };
        // 页签名来自该语句开头的 -- NAME: 注释；没有就保持「结果 N」。
        const named: ResultSet = {
          ...result,
          name:
            resultNameOf(tab.statementTexts?.[event.index] ?? "") ?? undefined,
        };
        const results = [...tab.results, named];
        return {
          ...tab,
          stats,
          results,
          activeResult: results.length - 1,
          error: undefined,
        };
      });
    }

    case "resultReady": {
      if (!conn) return model;
      const tabId = conn.pending[0];
      if (tabId === undefined) return model;
      // 行数据不在事件里，先注册到本地缓存，由网格按需拉。
      registerChunked(connId, event.resultId, event.rowCount);
      const shell: ResultSet = {
        columns: event.columns.map((column) => ({
          name: column.name,
          typeName: column.typeName,
        })),
        rows: [],
        affectedRows: null,
        truncated: event.truncated,
        elapsedMs: event.elapsedMs,
        chunked: {
          resultId: event.resultId,
          total: event.rowCount,
          loadedRows: 0,
          loading: false,
        },
      };
      return updateTab(model, tabId, (tab) => {
        if (tab.kind === "table") {
          // 表数据页发两条语句：先取这一页（index 0），再数总行数（index 1）。
          // 分块结果也要按同样的槽位放，否则后面的 COUNT 会把它顶掉。
          if (event.index === 0) {
            releaseResult(connId, tab.results[0]);
            return {
              ...tab,
              results: [shell, tab.results[1]],
              activeResult: 0,
              error: undefined,
              elapsedMs: shell.elapsedMs,
            };
          }
          return {
            ...tab,
            results: [tab.results[0], shell],
            activeResult: 0,
            error: undefined,
          };
        }
        const stats = mergeStatementStat(tab.stats, {
          index: event.index,
          elapsedMs: event.elapsedMs,
          rows: event.rowCount,
          affected: 0,
          resultIndex: tab.results.length,
        });
        const results = [...tab.results, shell];
        return {
          ...tab,
          stats,
          results,
          activeResult: results.length - 1,
          error: undefined,
        };
      });
    }

    case "foreignKeys": {
      // 外键属于某张表；找到打开该表的标签页写进去。
      const targets = model.tabs.filter(
        (tab) =>
          tab.kind === "table" &&
          tab.connId === connId &&
          tab.table === event.table,
      );
      if (targets.length === 0) return model;
      let next = model;
      for (const tab of targets) {
        next = updateTab(next, tab.id, (item) => ({
          ...item,
          foreignKeys: event.keys,
        }));
      }
      return next;
    }

    case "queryFailed": {
      if (!conn) return model;
      const tabId = conn.pending[0];
      if (tabId === undefined) return model;
      return updateTab(model, tabId, (tab) => ({
        ...tab,
        error: event.cancelled ? undefined : event.message,
        note: event.cancelled ? t("已停止") : tab.note,
        // 统计面板里标出是哪条语句失败；重试成功后会被新结果覆盖。
        stats: mergeStatementStat(tab.stats, {
          index: event.index,
          elapsedMs: tab.stats?.find((item) => item.index === event.index)
            ?.elapsedMs ?? 0,
          rows: tab.stats?.find((item) => item.index === event.index)?.rows ?? 0,
          affected:
            tab.stats?.find((item) => item.index === event.index)?.affected ?? 0,
          error: event.cancelled ? t("已停止") : event.message,
        }),
      }));
    }

    case "queryDone": {
      const tabId = conn?.pending[0];
      let next = model;
      if (tabId !== undefined) {
        next = updateTab(next, tabId, (tab) => ({
          ...tab,
          running: false,
          elapsedMs: event.elapsedMs,
          affected: event.affected,
          // 一次执行只报一条总账：语句数 + 总耗时，只有真的改动了数据才提影响行数。
          // 逐条结果的耗时不再单独展示，多语句脚本上那些数字只会干扰。
          note:
            tab.kind === "query" && event.statements > 0
              ? `${event.statements} 条语句 · ${event.elapsedMs} ms${
                  event.affected > 0
                    ? t(" · 影响 {0} 行", { 0: event.affected.toLocaleString() })
                    : ""
                }`
              : undefined,
        }));
      }
      if (conn) {
        next = updateConn(next, connId, (c) => ({
          ...c,
          pending: c.pending.slice(1),
        }));
      }
      return next;
    }

    case "applyDone": {
      const tabs = model.tabs.map((tab) =>
        tab.connId === connId && tab.saving
          ? { ...tab, saving: false, error: undefined }
          : tab,
      );
      return { ...model, tabs };
    }

    case "applyFailed": {
      const tabs = model.tabs.map((tab) =>
        tab.connId === connId && tab.saving
          ? { ...tab, saving: false, error: event.message }
          : tab,
      );
      return { ...model, tabs };
    }

    case "txState":
      return updateConn(model, connId, (c) => ({ ...c, tx: event.inTx }));

    case "error":
      return { ...model, toast: event.message };

    case "closed": {
      const next = updateConn(model, connId, (c) => ({
        ...c,
        // 连接失败时后端紧接着发 closed；保留失败状态，否则侧边栏会把
        // “连接失败”覆盖成“连接已关闭”。
        status: c.status === "error" ? "error" : "closed",
        pending: [],
        tx: false,
      }));
      return {
        ...next,
        tabs: next.tabs.map((tab) =>
          tab.connId === connId ? { ...tab, running: false } : tab,
        ),
      };
    }
    // 用户与授权列表由 App 自己接（它们不属于某个标签页的状态），
    // reducer 里只做透传，避免 Switch 穷尽性检查报错。
    case "users":
    case "grants":
    case "grantChanged":
    case "scriptError":
      return model;

  }
}

export function reducer(model: Model, action: Action): Model {
  switch (action.type) {
    case "init":
      return {
        ...model,
        ready: true,
        drivers: action.drivers,
        profiles: action.profiles,
      };

    case "setProfiles":
      return { ...model, profiles: action.profiles };

    case "addConn": {
      // 同一配置只保留一条会话；重连时清掉旧会话和它名下的标签页。
      const stale = Object.values(model.conns).filter(
        (conn) => conn.profileId === action.conn.profileId,
      );
      const conns = { ...model.conns };
      for (const conn of stale) delete conns[conn.id];
      const tabs = model.tabs.filter(
        (tab) => !stale.some((conn) => conn.id === tab.connId),
      );
      const activeTab = tabs.some((tab) => tab.id === model.activeTab)
        ? model.activeTab
        : tabs.length
          ? tabs[tabs.length - 1].id
          : null;
      conns[action.conn.id] = action.conn;
      return { ...model, conns, tabs, activeTab };
    }

    case "dropConn": {
      const conns = { ...model.conns };
      delete conns[action.connId];
      const tabs = model.tabs.filter((tab) => tab.connId !== action.connId);
      let activeTab = model.activeTab;
      if (!tabs.some((tab) => tab.id === activeTab)) {
        activeTab = tabs.length ? tabs[tabs.length - 1].id : null;
      }
      return { ...model, conns, tabs, activeTab };
    }

    case "toggleNs":
      return updateConn(model, action.connId, (c) => ({
        ...c,
        expanded: { ...c.expanded, [action.key]: !c.expanded[action.key] },
      }));

    case "toggleCat":
      return updateConn(model, action.connId, (c) => ({
        ...c,
        expandedCats: {
          ...c.expandedCats,
          [action.key]: !(c.expandedCats[action.key] ?? true),
        },
      }));

    case "toggleTable":
      return updateConn(model, action.connId, (c) => ({
        ...c,
        expandedTables: {
          ...c.expandedTables,
          [action.key]: !c.expandedTables[action.key],
        },
      }));

    case "loading":
      return updateConn(model, action.connId, (c) => ({
        ...c,
        loading: { ...c.loading, [action.key]: action.value },
      }));

    case "newTab":
      return {
        ...model,
        tabs: [...model.tabs, action.tab],
        activeTab: action.tab.id,
      };

    case "closeTab": {
      const index = model.tabs.findIndex((tab) => tab.id === action.id);
      if (index < 0) return model;
      const tabs = model.tabs.filter((tab) => tab.id !== action.id);
      let activeTab = model.activeTab;
      if (model.activeTab === action.id) {
        const fallback = tabs[Math.min(index, tabs.length - 1)];
        activeTab = fallback ? fallback.id : null;
      }
      return { ...model, tabs, activeTab };
    }

    case "closeTabs": {
      const remove = new Set(action.ids);
      const tabs = model.tabs.filter((tab) => !remove.has(tab.id));
      const activeTab =
        model.activeTab !== null && remove.has(model.activeTab)
          ? tabs.length
            ? tabs[tabs.length - 1].id
            : null
          : model.activeTab;
      return { ...model, tabs, activeTab };
    }

    case "selectTab":
      return { ...model, activeTab: action.id };

    case "setSql":
      return updateTab(model, action.id, (tab) => ({
        ...tab,
        sql: action.sql,
        // 编辑器内容变了：标题上标出未保存。
        sqlDirty: true,
      }));

    case "allowNoPkEdit":
      return updateTab(model, action.tabId, (tab) => ({
        ...tab,
        noPkEdit: true,
      }));

    case "markSqlSaved":
      return updateTab(model, action.id, (tab) => ({
        ...tab,
        path: action.path,
        sqlDirty: false,
      }));

    case "startQuery": {
      const target = model.tabs.find((item) => item.id === action.tabId);
      if (action.reset) {
        // 结果要被整体替换：先把旧结果在后端的副本释放掉。固定的结果保留，
        // 下一次执行的新结果排在它们后面。
        for (const result of target?.results ?? []) {
          if (!result.pinned) releaseResult(action.connId, result);
        }
      }
      const withTab = updateTab(model, action.tabId, (tab) => ({
        ...tab,
        running: true,
        results: action.reset
          ? tab.results.filter((result) => result.pinned)
          : tab.results,
        activeResult: action.reset ? 0 : tab.activeResult,
        stats: action.reset ? [] : tab.stats,
        error: undefined,
        note: t("执行中…"),
        elapsedMs: action.reset ? undefined : tab.elapsedMs,
        affected: action.reset ? undefined : tab.affected,
      }));
      return updateConn(withTab, action.connId, (c) => ({
        ...c,
        pending: [...c.pending, action.tabId],
      }));
    }

    case "pageQuery": {
      const withTab = updateTab(model, action.tabId, (tab) => ({
        ...tab,
        page: action.page,
        pageSize: action.pageSize ?? tab.pageSize,
        query: action.query ?? tab.query,
        running: true,
        error: undefined,
        note: t("加载中…"),
      }));
      return updateConn(withTab, action.connId, (c) => ({
        ...c,
        pending: [...c.pending, action.tabId],
      }));
    }

    case "startKey":
      return updateTab(model, action.tabId, (tab) => ({
        ...tab,
        running: true,
        results: [],
        note: t("加载中…"),
        error: undefined,
      }));

    case "keyResult":
      return updateTab(model, action.tabId, (tab) => ({
        ...tab,
        title: action.key,
        results: [action.result],
        activeResult: 0,
        running: false,
        error: undefined,
        elapsedMs: action.result.elapsedMs,
      }));

    case "startApply":
      return updateTab(model, action.tabId, (tab) => ({
        ...tab,
        saving: true,
        error: undefined,
      }));

    case "finishApply":
      return updateTab(model, action.tabId, (tab) => ({
        ...tab,
        saving: false,
        error: action.message ?? tab.error,
      }));

    case "queryError":
      return updateTab(model, action.tabId, (tab) => ({
        ...tab,
        running: false,
        error: action.message,
      }));

    case "setActiveResult":
      return updateTab(model, action.tabId, (tab) => ({
        ...tab,
        activeResult: action.index,
      }));

    case "pinResult":
      return updateTab(model, action.tabId, (tab) => ({
        ...tab,
        results: tab.results.map((result, index) =>
          index === action.index
            ? { ...result, pinned: action.pinned }
            : result,
        ),
      }));

    case "setStatementTexts":
      return updateTab(model, action.tabId, (tab) => ({
        ...tab,
        statementTexts: action.texts,
      }));

    case "setQueryNamespace":
      return updateTab(model, action.tabId, (tab) =>
        tab.kind === "query"
          ? { ...tab, queryNamespace: action.namespace }
          : tab,
      );

    case "selectNamespace": {
      // 连接树上点过的库，作为「新建查询」的默认库。
      // 值没变时不换对象，避免高频路径引起无谓重渲染。
      const conn = model.conns[action.connId];
      if (!conn || conn.activeNamespace === action.namespace) return model;
      return updateConn(model, action.connId, (c) => ({
        ...c,
        activeNamespace: action.namespace,
      }));
    }

    case "renameTab":
      return updateTab(model, action.tabId, (tab) => ({
        ...tab,
        title: action.title,
      }));

    case "events": {
      let next = model;
      for (const event of action.events) {
        next = applyEvent(next, action.connId, event);
      }
      return next;
    }

    case "toast":
      return { ...model, toast: action.message };
  }
}