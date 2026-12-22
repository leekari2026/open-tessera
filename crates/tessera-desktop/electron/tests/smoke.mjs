/**
 * Electron 壳的开发态冒烟：真实启动应用，核对壳层的关键行为。
 *
 * 运行前先在 ui 目录执行 `npm run build:electron`、在本目录执行 `npm run build:main`。
 * 整个过程只用临时数据目录，不会碰到用户正在运行的 Tessera。
 */
import { _electron as electron } from "playwright";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const appDir = path.resolve(import.meta.dirname, "..");
const repo = path.resolve(appDir, "../../..");
// 隔离数据放在 target/ 下：不碰用户的真实目录，也不用和 Chromium 的文件锁
// 较劲去删临时目录（Windows 上 Node 的递归删除会卡住）。target 本就是一次性产物。
const dataDir = path.join(repo, "target/compare/smoke-data", String(Date.now()));
fs.mkdirSync(dataDir, { recursive: true });
const screenshot = path.resolve(repo, "target/e2e-main.png");

const stderr = [];
const app = await electron.launch({
  args: [appDir],
  cwd: appDir,
  env: { ...process.env, TESSERA_DATA_DIR: dataDir },
  timeout: 45_000,
});
app.process().stderr?.on("data", (chunk) => stderr.push(String(chunk)));

const results = [];
const check = (name, detail) => {
  results.push({ name, ok: true, detail });
  console.log(`ok   ${name}${detail === undefined ? "" : `  ${JSON.stringify(detail)}`}`);
};
const expect = (condition, name, detail) => {
  if (!condition) throw new Error(`断言失败：${name}${detail === undefined ? "" : ` (${JSON.stringify(detail)})`}`);
  check(name, detail);
};

/** 让 Promise 不管成功失败都给出 `{ value }` 或 `{ error }`。 */
const settle = (promise) => promise.then((value) => ({ value }), (error) => ({ error }));

try {
  const page = await app.firstWindow({ timeout: 45_000 });
  await page.waitForSelector(".app", { timeout: 45_000 });

  const title = await page.title();
  const version = await page.evaluate(() => window.tessera.getVersion());
  const drivers = await page.evaluate(() => window.tessera.invoke("list_drivers"));
  if (!Array.isArray(drivers) || drivers.length !== 6) {
    throw new Error(`驱动数量不对: ${JSON.stringify(drivers)}`);
  }
  check("启动与驱动列表", { title, version, drivers: drivers.length });

  // userData 必须落在临时数据目录里：单实例锁和 Chromium 缓存都挂在它上面。
  const userData = await app.evaluate(({ app }) => app.getPath("userData"));
  expect(
    path.resolve(userData) === path.join(path.resolve(dataDir), "electron"),
    "userData 跟随 TESSERA_DATA_DIR 隔离",
    userData
  );

  // 后端对 `Result<_, String>` 的拒绝值是裸字符串。preload 不能把
  // ipcRenderer 的 "Error invoking remote method" 前缀带出来；界面拿到的
  // 裸字符串由 ui 自检（bridge: Error 还原为裸消息）覆盖。
  const rejected = await page.evaluate(async () => {
    try {
      await window.tessera.invoke("create_namespace", { connId: "no-such-conn", name: "   " });
      return { resolved: true };
    } catch (error) {
      return {
        resolved: false,
        isError: error instanceof Error,
        message: error instanceof Error ? error.message : String(error),
        text: String(error),
      };
    }
  });
  expect(
    !rejected.resolved && rejected.isError && rejected.message === "数据库名不能为空",
    "报错消息不带 IPC 前缀",
    rejected
  );

  // 编辑器右键菜单的「粘贴」依赖剪贴板读取权限。
  const clipboard = await page.evaluate(async () => {
    await navigator.clipboard.writeText("tessera-剪贴板 ✓");
    return navigator.clipboard.readText();
  });
  expect(clipboard === "tessera-剪贴板 ✓", "剪贴板读取已放行", clipboard);

  // 页面缩放被禁用：Ctrl + 滚轮与 Ctrl + 加号都不该改变缩放。
  // 页面缩放看 devicePixelRatio，双指捏合看 visualViewport.scale。
  const zoomMetric = () => page.evaluate(() => [window.devicePixelRatio, window.visualViewport.scale]);
  const before = await zoomMetric();
  await page.mouse.move(400, 300);
  await page.keyboard.down("Control");
  await page.mouse.wheel(0, -400);
  await page.keyboard.press("Equal");
  await page.keyboard.up("Control");
  await page.waitForTimeout(400);
  const after = await zoomMetric();
  expect(
    before[0] === after[0] && before[1] === after[1],
    "页面缩放已禁用",
    { before, after }
  );

  const demo = await page.evaluate(() => window.tessera.invoke("create_demo_connection"));
  if (!demo?.id) throw new Error(`create_demo_connection 失败: ${JSON.stringify(demo)}`);
  const connId = await page.evaluate(
    (profileId) => window.tessera.invoke("connect", { profileId }),
    demo.id
  );
  if (!connId) throw new Error("connect 没有返回会话 id");
  await page.evaluate((id) => window.tessera.invoke("disconnect", { connId: id }), connId);
  check("示例连接与连接/断开", { demo: demo.name });

  const text = await page.locator("body").innerText();
  if (!text.includes("Tessera")) throw new Error("界面没有渲染出 Tessera 文本");

  await page.screenshot({ path: screenshot, fullPage: false });

  // daemon 的 stderr 与启动记录与 Rust 日志放在同一个目录。
  const daemonLog = path.join(dataDir, "logs", "daemon.log");
  expect(fs.existsSync(daemonLog), "daemon 日志在数据目录的 logs 下", daemonLog);
  const rustLog = fs.readdirSync(path.join(dataDir, "logs")).some((name) => name.startsWith("tessera."));
  expect(rustLog, "Rust 日志与 daemon 日志同目录");

  // 窗口大小要能记住：改尺寸后关闭，window.json 记的是内容区大小。
  await app.evaluate(({ BrowserWindow }) => {
    BrowserWindow.getAllWindows()[0].setContentSize(1100, 700);
  });
  await page.waitForTimeout(300);

  // 关闭窗口前的确认：先连上示例库、开一个查询页并输入未保存的 SQL。
  // 页面重载一次，让连接树读到刚创建的示例连接。
  await page.reload();
  await page.waitForSelector(".app", { timeout: 45_000 });
  const connection = page.getByText("示例数据库", { exact: true }).first();
  await connection.waitFor({ timeout: 15_000 });
  await connection.dblclick();
  // 连库是异步的：等连接建立后再开查询页，否则 Ctrl+Q 找不到活动连接。
  await page.waitForTimeout(3_000);
  await page.keyboard.press("Control+q");
  await page.waitForSelector(".cm-content", { timeout: 20_000 });
  await page.locator(".cm-content").first().click();
  await page.keyboard.type("select 1");
  await page.waitForTimeout(200);
  const windowCount = () => app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows().length);
  await app.evaluate(({ BrowserWindow }) => {
    BrowserWindow.getAllWindows()[0].close();
  });
  await page.waitForSelector(".choice-body", { timeout: 10_000 });
  await page.waitForTimeout(500);
  expect((await windowCount()) === 1, "有未保存的 SQL 时关闭被拦下", await page.locator(".choice-body").innerText());
  await page.getByRole("button", { name: /^(取消|Cancel)$/ }).last().click();
  await page.waitForSelector(".choice-body", { state: "detached", timeout: 5_000 });
  expect((await windowCount()) === 1, "取消后窗口仍然打开");

  // 选择「放弃修改」后才真正关闭窗口。
  const exited = new Promise((resolve) => app.process().once("exit", resolve));
  await app.evaluate(({ BrowserWindow }) => {
    BrowserWindow.getAllWindows()[0].close();
  });
  await page.waitForSelector(".choice-body", { timeout: 5_000 });
  await page.getByRole("button", { name: /^(放弃修改|Discard Changes)$/ }).click();
  if (process.platform === "darwin") {
    // macOS 关完窗口应用常驻（dock 里还在），不会自己退出；
    // 退出走 app.quit()，同样经过 before-quit 的 daemon 收尾。
    await app.evaluate(({ app }) => app.quit());
  }
  await exited;

  const state = JSON.parse(fs.readFileSync(path.join(dataDir, "window.json"), "utf8"));
  expect(
    state.width === 1100 && state.height === 700,
    "关闭时记住窗口内容区大小",
    state
  );

  console.log(
    JSON.stringify(
      { ok: true, checks: results.length, version, drivers: drivers.length, screenshot },
      null,
      2
    )
  );
} catch (error) {
  // 先把真正的失败原因打出来，再做清理；清理本身的问题不能盖住它。
  console.error(`\nFAILED  ${error instanceof Error ? error.message : String(error)}`);
  process.exitCode = 1;
} finally {
  // 正常路径下应用已经自己退出；失败路径下关掉 Playwright 的连接即可，
  // 应用进程会随着窗口关闭自己结束。
  try {
    await app.close();
  } catch {
    // 应用已经退出
  }
  if (stderr.length) console.error("--- electron stderr ---\n" + stderr.join(""));
  console.error(`隔离数据留在 ${dataDir}`);
  process.exit(process.exitCode ?? 0);
}
