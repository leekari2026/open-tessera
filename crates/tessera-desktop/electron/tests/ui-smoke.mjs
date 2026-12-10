/**
 * 后台 UI 冒烟：信息窗格、多表导出、导出任务。
 *
 * 全程 `TESSERA_HEADLESS=1`，窗口保持隐藏（Playwright 只通过 DOM 驱动），
 * 不会弹窗或抢焦点。数据库用一次性的 SQLite 文件，测试数据由 `query_once`
 * 现建，不依赖外部服务。
 *
 * 运行前先构建：
 *   npm run build --prefix ../ui
 *   npm run build:main
 *   cargo build -p tessera-daemon
 */
import { _electron as electron } from "playwright";
import fs from "node:fs";
import path from "node:path";

const appDir = path.resolve(import.meta.dirname, "..");
const repo = path.resolve(appDir, "../../..");
const stamp = Date.now();
const base = path.join(repo, "target/compare/ui-smoke", String(stamp));
const dbPath = path.join(base, "shop.db");
const outDir = path.join(base, "out");
fs.mkdirSync(base, { recursive: true });
fs.writeFileSync(dbPath, Buffer.alloc(0));

const dataDir = path.join(repo, "target/compare/ui-smoke-data", String(stamp));
fs.mkdirSync(dataDir, { recursive: true });

const app = await electron.launch({
  args: [appDir],
  cwd: appDir,
  env: {
    ...process.env,
    TESSERA_DATA_DIR: dataDir,
    TESSERA_HEADLESS: "1",
  },
  timeout: 45_000,
});

const results = [];
const ok = (name, detail) => {
  results.push({ name, ok: true, detail });
  console.log(`ok   ${name}${detail === undefined ? "" : `  ${JSON.stringify(detail)}`}`);
};
const expect = (condition, name, detail) => {
  if (!condition) {
    throw new Error(`断言失败：${name}${detail === undefined ? "" : ` (${JSON.stringify(detail)})`}`);
  }
  ok(name, detail);
};

try {
  const page = await app.firstWindow({ timeout: 45_000 });
  await page.waitForSelector(".app", { timeout: 45_000 });
  const invoke = (command, args) =>
    page.evaluate(([cmd, payload]) => window.tessera.invoke(cmd, payload), [command, args]);

  const visibleAtStart = await app.evaluate(({ BrowserWindow }) =>
    BrowserWindow.getAllWindows().map((window) => window.isVisible()),
  );
  expect(
    visibleAtStart.length > 0 && visibleAtStart.every((visible) => !visible),
    "窗口保持隐藏（不抢焦点）",
    visibleAtStart,
  );

  // 建一套最小数据：两张表、三行，用来验证 DDL 与多表导出。
  const profile = await invoke("save_profile", {
    input: {
      name: "smoke-sqlite",
      driver: "sqlite",
      host: "",
      port: 0,
      user: "",
      password: null,
      database: dbPath,
    },
  });
  const seedConn = await invoke("connect", { profileId: profile.id });
  for (const sql of [
    "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL)",
    "CREATE TABLE orders (id INTEGER PRIMARY KEY, user_id INTEGER NOT NULL, amount REAL NOT NULL)",
    "INSERT INTO users VALUES (1, '张三'), (2, '李四'), (3, '王五')",
    "INSERT INTO orders VALUES (1, 1, 10.5), (2, 2, 20.0), (3, 1, 30.25)",
  ]) {
    await invoke("query_once", { connId: seedConn, sql });
  }
  await invoke("disconnect", { connId: seedConn });

  await page.reload();
  await page.waitForSelector(".app", { timeout: 45_000 });

  // ---- 连接并打开 users 表 ----
  const connNode = page.locator(".tree-conn", { hasText: "smoke-sqlite" }).first();
  await connNode.waitFor({ timeout: 15_000 });
  await connNode.dblclick();
  const ns = page.locator(".tree-ns", { hasText: "main" }).first();
  await ns.waitFor({ timeout: 20_000 });
  await ns.locator(".chevron").click();
  await ns.click();
  const tableCat = page
    .locator(".tree-cat", { hasText: /^(Table|表)\s*\d*$/ })
    .first();
  await tableCat.waitFor({ timeout: 10_000 });
  await tableCat.click();
  await page.locator(".object-table").waitFor({ timeout: 20_000 });
  await page.locator(".object-table tr", { hasText: "users" }).first().dblclick();
  await page.locator(".result-pane").waitFor({ timeout: 20_000 });

  // ---- 信息窗格：常规 / DDL / 使用 ----
  const infoButton = page
    .locator(".toolbar .btn", { hasText: /^(Info|信息)$/ })
    .first();
  await infoButton.waitFor({ timeout: 15_000 });
  await infoButton.click();
  const pane = page.locator(".object-info-pane");
  await pane.waitFor({ timeout: 10_000 });
  const paneText = await pane.innerText();
  expect(
    paneText.includes("Object Info") || paneText.includes("对象信息"),
    "信息窗格打开",
  );

  await page.locator(".object-info-tab", { hasText: /^DDL$/ }).click();
  await page.locator(".object-info-ddl").waitFor({ timeout: 20_000 });
  await page.waitForTimeout(600);
  const ddlText = await page.locator(".object-info-ddl").innerText();
  expect(
    ddlText.includes("CREATE TABLE") && ddlText.includes("users"),
    "DDL 页签加载建表语句",
    ddlText.slice(0, 80),
  );

  await page.locator(".object-info-tab", { hasText: /^(Uses|使用)$/ }).click();
  await page.waitForTimeout(300);
  const usesText = await pane.innerText();
  expect(
    /does not support dependency analysis|不支持依赖分析/.test(usesText),
    "SQLite 使用页签显示不支持依赖分析",
    usesText.slice(0, 120),
  );
  await page.locator(".object-info-head .icon-btn").click();
  await pane.waitFor({ state: "detached", timeout: 5_000 });

  // ---- 多表导出 ----
  await page
    .locator(".ribbon-btn", { hasText: /^(Export Tables|导出表)$/ })
    .click();
  const dialog = page.locator(".export-dialog");
  await dialog.waitFor({ timeout: 10_000 });
  await page.locator(".export-table-row").first().waitFor({ timeout: 20_000 });
  expect(
    (await page.locator(".export-table-row").count()) === 2,
    "导出对话框列出两张表",
  );
  await page
    .locator(".export-tables-bar button", { hasText: /^(Select All|全选)$/ })
    .click();
  await page.locator(".export-path input").fill(outDir);
  await page
    .locator(".modal-foot .btn.primary", { hasText: /^(Start export|开始导出)$/ })
    .click();
  await page.locator(".export-result").waitFor({ timeout: 30_000 });
  expect(
    fs.existsSync(path.join(outDir, "users.csv")) &&
      fs.existsSync(path.join(outDir, "orders.csv")),
    "多表导出写出 users.csv / orders.csv",
    fs.readdirSync(outDir),
  );

  // ---- 保存为计划任务并触发 ----
  const taskCheck = page
    .locator(".export-options label.settings-check", {
      hasText: /Also save as scheduled task|同时保存为计划任务/,
    })
    .locator("input");
  await taskCheck.check();
  const taskName = page
    .locator(".export-options label.settings-row", { hasText: /Task name|任务名称/ })
    .locator("input");
  await taskName.fill("ui-export-task");
  const schedule = page
    .locator(".export-options label.settings-row", { hasText: /Schedule|计划/ })
    .locator("input");
  await schedule.fill("* * * * *");
  await page
    .locator(".modal-foot .btn.primary", {
      hasText: /Export and save task|导出并保存任务/,
    })
    .click();
  await page.waitForTimeout(1200);

  const tasks = await invoke("list_tasks");
  const saved = tasks.find((task) => task.name === "ui-export-task");
  expect(
    saved?.action?.kind === "transfer",
    "计划任务保存为 Transfer 动作",
    saved?.action?.kind,
  );

  fs.rmSync(path.join(outDir, "users.csv"));
  fs.rmSync(path.join(outDir, "orders.csv"));
  const messages = await invoke("run_due_tasks");
  await page.waitForTimeout(1200);
  expect(
    messages.some((line) => line.includes("ui-export-task")) &&
      fs.existsSync(path.join(outDir, "users.csv")) &&
      fs.existsSync(path.join(outDir, "orders.csv")),
    "计划任务真实触发并重写文件",
    messages,
  );

  const visibleAtEnd = await app.evaluate(({ BrowserWindow }) =>
    BrowserWindow.getAllWindows().map((window) => window.isVisible()),
  );
  expect(
    visibleAtEnd.every((visible) => !visible),
    "全程窗口保持隐藏",
    visibleAtEnd,
  );

  ok("后台 UI 冒烟通过", { count: results.length });
} finally {
  await app.close().catch(() => {});
  console.log(`\n${results.length} checks passed`);
}
