/**
 * macOS 快捷键冒烟：⌘ 编辑键按操作系统识别（输入框 / 编辑器 / 网格），
 * 系统菜单与快捷键对话框用 ⌘ 约定提示，既有 Ctrl / ⌘ 快捷键不回归。
 *
 * 只在 macOS 上运行；其他平台直接跳过。运行前先构建：
 *   npm run build --prefix ../ui
 *   npm run build:main
 * 可传打包产物里的可执行文件路径，对打包版做同样验证（原生菜单检查跳过）：
 *   node tests/mac-shortcuts-smoke.mjs <dir>/Tessera.app/Contents/MacOS/Tessera
 *
 * 全程只用临时数据目录与一次性 SQLite 文件，不碰用户正在运行的 Tessera。
 */
import { _electron as electron, chromium } from "playwright";
import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

if (process.platform !== "darwin") {
  console.log("skip: 仅 macOS");
  process.exit(0);
}

const appDir = path.resolve(import.meta.dirname, "..");
const repo = path.resolve(appDir, "../../..");
const stamp = Date.now();
const base = path.join(repo, "target/compare/mac-keys", String(stamp));
const dbPath = path.join(base, "keys.db");
fs.mkdirSync(base, { recursive: true });
fs.writeFileSync(dbPath, Buffer.alloc(0));
const dataDir = path.join(repo, "target/compare/mac-keys-data", String(stamp));
fs.mkdirSync(dataDir, { recursive: true });

// 两种启动方式：默认 Playwright _electron 跑开发壳（能查原生菜单）；
// 传入可执行文件路径时按打包冒烟的方式 spawn + CDP。
const exe = process.argv[2] ? path.resolve(process.argv[2]) : null;
let app = null;
let child = null;
let browser = null;
let page;
if (exe) {
  if (!fs.existsSync(exe)) throw new Error(`找不到打包产物：${exe}`);
  const port = 9225;
  child = spawn(exe, [`--remote-debugging-port=${port}`], {
    env: { ...process.env, TESSERA_DATA_DIR: dataDir },
    stdio: "ignore",
  });
  const deadline = Date.now() + 45_000;
  for (;;) {
    try {
      const response = await fetch(`http://127.0.0.1:${port}/json/version`);
      if (response.ok) break;
    } catch {
      // 还没起来
    }
    if (Date.now() > deadline) throw new Error("打包后的 Tessera CDP 端口没有就绪");
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
  browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
  page = browser.contexts().flatMap((context) => context.pages())[0];
  if (!page) throw new Error("没有找到打包后的页面");
} else {
  app = await electron.launch({
    args: [appDir],
    cwd: appDir,
    env: { ...process.env, TESSERA_DATA_DIR: dataDir },
    timeout: 45_000,
  });
  page = await app.firstWindow({ timeout: 45_000 });
}

// 进度直接写文件：管道里 tail 会缓冲，卡住时看不到走到哪一步。
const progressLog = path.join(base, "progress.log");
const step = (name) => {
  fs.appendFileSync(progressLog, `${new Date().toISOString()} ${name}\n`);
  console.log(`--   ${name}`);
};
setTimeout(() => {
  step("WATCHDOG: 240s 未完成，强制退出");
  process.exit(2);
}, 240_000).unref();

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

async function checkNativeMenu(app, page, expect, step) {
// ---- 系统菜单与快捷键对话框：⌘ 约定提示 ----
const menuLabels = await app.evaluate(({ Menu }) => {
  const collect = (items) =>
    items.flatMap((item) => [
      item.label,
      ...(item.submenu ? collect(item.submenu.items) : []),
    ]);
  return collect(Menu.getApplicationMenu().items);
});
expect(
  menuLabels.some((label) => label.includes("⌘Z")) &&
    menuLabels.some((label) => label.includes("⌘V")),
  "系统菜单编辑项带 ⌘ 提示",
  menuLabels.filter((label) => label.includes("⌘")),
);
await app.evaluate(({ Menu }) => {
  const find = (items) => {
    for (const item of items) {
      if (/^(快捷键|Keyboard Shortcuts)$/.test(item.label)) return item;
      const hit = item.submenu ? find(item.submenu.items) : null;
      if (hit) return hit;
    }
    return null;
  };
  find(Menu.getApplicationMenu().items)?.click();
});
const shortcutList = page.locator(".shortcut-list");
await shortcutList.waitFor({ timeout: 10_000 });
const shortcutText = await shortcutList.innerText();
expect(
  shortcutText.includes("⌘Enter") && !shortcutText.includes("Ctrl+Enter"),
  "快捷键对话框按 OS 显示 ⌘",
  shortcutText.split("\n").slice(0, 4),
);

}

try {
  await page.waitForSelector(".app", { timeout: 45_000 });
  step("窗口就绪");
  await page.bringToFront();
  const invoke = (command, args) =>
    page.evaluate(([cmd, payload]) => window.tessera.invoke(cmd, payload), [command, args]);
  const clipboard = () => page.evaluate(() => navigator.clipboard.readText());
  const setClipboard = (text) =>
    page.evaluate((value) => navigator.clipboard.writeText(value), text);

  // 一次性 SQLite：两张行足够验证网格复制 / 粘贴。
  const profile = await invoke("save_profile", {
    input: {
      name: "keys-sqlite",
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
    "INSERT INTO users VALUES (1, '张三'), (2, '李四')",
  ]) {
    await invoke("query_once", { connId: seedConn, sql });
  }
  await invoke("disconnect", { connId: seedConn });
  await page.reload();
  await page.waitForSelector(".app", { timeout: 45_000 });
  step("种子数据就绪");

  // ---- 输入框：⌘A / ⌘C / ⌘X / ⌘V / ⌘Z（连接对话框） ----
  await page
    .locator(".ribbon-btn", { hasText: /^(Connection|连接)$/ })
    .first()
    .click();
  step("打开连接对话框");
  const dialog = page.locator(".conn-dialog");
  await dialog.waitFor({ timeout: 15_000 });
  // 模态有入场动画：鼠标点击可能落在遮罩上把对话框关掉，
  // 直接 focus 后用键盘驱动，绕开命中检测。
  await page.waitForTimeout(600);
  const nameInput = dialog.locator("input").first();
  await nameInput.evaluate((el) => el.focus());
  await page.keyboard.type("abc");
  await page.keyboard.press("Meta+a");
  const selection = await nameInput.evaluate((el) => [el.selectionStart, el.selectionEnd]);
  expect(selection[0] === 0 && selection[1] === 3, "输入框 ⌘A 全选", selection);
  await page.keyboard.press("Meta+c");
  expect((await clipboard()) === "abc", "输入框 ⌘C 复制", await clipboard());
  await page.keyboard.press("Backspace");
  expect((await nameInput.inputValue()) === "", "退格删除选区");
  await page.keyboard.press("Meta+z");
  expect((await nameInput.inputValue()) === "abc", "输入框 ⌘Z 撤销删除", await nameInput.inputValue());
  await page.keyboard.press("Meta+a");
  await page.keyboard.press("Meta+x");
  expect((await nameInput.inputValue()) === "", "输入框 ⌘X 剪切");
  expect((await clipboard()) === "abc", "剪切写入剪贴板");
  await page.keyboard.press("Meta+v");
  await page.waitForTimeout(200);
  expect((await nameInput.inputValue()) === "abc", "输入框 ⌘V 粘贴", await nameInput.inputValue());
  await dialog.locator(".modal-head .icon-btn").evaluate((el) => el.click());
  await dialog.waitFor({ state: "detached", timeout: 10_000 });

  step("输入框键位通过");
  // ---- 连接并开查询页：Ctrl+Q 在 mac 仍是新建查询（⌘Q 留给系统退出） ----
  const connNode = page.locator(".tree-conn", { hasText: "keys-sqlite" }).first();
  await connNode.waitFor({ timeout: 15_000 });
  await connNode.dblclick();
  await page.locator(".tree-ns", { hasText: "main" }).first().waitFor({ timeout: 20_000 });
  step("已连接，开查询页");
  await page.keyboard.press("Control+q");
  await page.waitForSelector(".cm-content", { timeout: 20_000 });
  await page.locator(".cm-content").first().click();
  await page.keyboard.type("SELECT 1");
  await page.keyboard.press("Meta+Enter");
  await page.locator(".grid-wrap", { hasText: "1" }).first().waitFor({ timeout: 20_000 });
  ok("⌘Enter 执行查询不回归");

  step("查询执行通过");
  // ---- 编辑器 ⌘V：mac 无原生 paste 事件，走 Mod-v 键位 ----
  await setClipboard("SELECT 42");
  await page.locator(".cm-content").first().click();
  await page.keyboard.press("Meta+a");
  await page.keyboard.press("Meta+v");
  await page.waitForTimeout(300);
  const editorText = await page.locator(".cm-content").first().innerText();
  expect(editorText.includes("SELECT 42"), "编辑器 ⌘V 粘贴", editorText.slice(0, 60));

  step("编辑器粘贴通过");
  // ---- 网格：⌘C 复制不回归，⌘V 粘贴是新补的路径 ----
  await page.keyboard.press("Meta+a");
  await page.keyboard.type("SELECT * FROM users");
  await page.keyboard.press("Meta+Enter");
  const grid = page.locator(".grid-wrap", { hasText: "张三" }).first();
  await grid.waitFor({ timeout: 20_000 });
  await grid.locator(".grid-cell", { hasText: "张三" }).first().click();
  await page.keyboard.press("Meta+c");
  expect((await clipboard()).includes("张三"), "网格 ⌘C 复制不回归", await clipboard());

  step("网格复制通过");
  // 粘贴只对可编辑的表数据页生效（查询结果是只读的）：从树里打开 users 表。
  step("展开树");
  const ns = page.locator(".tree-ns", { hasText: "main" }).first();
  await ns.locator(".chevron").click();
  await ns.click();
  const tableCat = page.locator(".tree-cat", { hasText: /^(Table|表)\s*\d*$/ }).first();
  await tableCat.waitFor({ timeout: 10_000 });
  await tableCat.click();
  step("表分类已展开");
  await page.locator(".object-table").waitFor({ timeout: 20_000 });
  await page.locator(".object-table tr", { hasText: "users" }).first().dblclick();
  step("双击 users 表");
  const tablePane = page.locator(".result-pane");
  await tablePane.waitFor({ timeout: 20_000 });
  const editGrid = tablePane.locator(".grid-wrap");
  await editGrid.locator(".grid-cell", { hasText: "李四" }).first().waitFor({ timeout: 20_000 });
  step("表数据页就绪");
  await setClipboard("粘贴值");
  await editGrid.locator(".grid-cell", { hasText: "李四" }).first().click();
  await page.keyboard.press("Meta+v");
  await page.waitForTimeout(300);
  expect(
    (await editGrid.innerText()).includes("粘贴值"),
    "网格 ⌘V 粘贴单元格",
  );

  step("网格粘贴通过");
  if (app) {
    await checkNativeMenu(app, page, expect, step);
  } else {
    step("打包模式：跳过原生菜单检查（无主进程句柄）");
  }

  console.log(`\n${results.length} passed`);
} finally {
  if (child) {
    // 打包模式：与 packaged-smoke 一致，直接结束进程树。
    child.kill("SIGKILL");
  } else if (app) {
    // 查询页有未保存 SQL、表数据页有未保存改动：关窗会弹确认，
    // 点「放弃修改」放行，再 quit（mac 关完窗口应用常驻，必须显式退出）。
    const proc = app.process();
    const exited = new Promise((resolve) => proc.once("exit", resolve));
    await app
      .evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0]?.close())
      .catch(() => {});
    await page
      .getByRole("button", { name: /^(放弃修改|Discard Changes)$/ })
      .last()
      .click({ timeout: 5_000 })
      .catch(() => {});
    await app.evaluate(({ app }) => app.quit()).catch(() => {});
    await Promise.race([exited, new Promise((resolve) => setTimeout(resolve, 5_000))]);
    if (proc.exitCode === null) proc.kill("SIGKILL");
  }
}