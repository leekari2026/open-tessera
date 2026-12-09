import { chromium } from "playwright";
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const electronDir = path.resolve(import.meta.dirname, "..");
const repo = path.resolve(electronDir, "../../..");
// 可指定任意已解包的产物（便携 ZIP 解压出的目录、安装目录），默认 win-unpacked。
const exe = process.argv[2]
  ? path.resolve(process.argv[2])
  : path.join(repo, "dist/electron/win-unpacked/Tessera.exe");
const label = process.argv[2] ? path.basename(path.dirname(exe)) : "win-unpacked";
const outDir = path.join(repo, "target/compare");
const screenshot = path.join(outDir, `tessera-${label}.png`);
fs.mkdirSync(outDir, { recursive: true });

if (!fs.existsSync(exe)) throw new Error(`找不到打包产物：${exe}`);

const dataDir = path.join(outDir, "packaged-data", String(Date.now()));
fs.mkdirSync(dataDir, { recursive: true });
const port = 9224;
const child = spawn(exe, [`--remote-debugging-port=${port}`], {
  env: { ...process.env, TESSERA_DATA_DIR: dataDir },
  stdio: "ignore",
});

async function waitForCdp() {
  const deadline = Date.now() + 45_000;
  while (Date.now() < deadline) {
    try {
      const response = await fetch(`http://127.0.0.1:${port}/json/version`);
      if (response.ok) return;
    } catch {
      // 还没起来
    }
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
  throw new Error("打包后的 Tessera CDP 端口没有就绪");
}

try {
  await waitForCdp();
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
  const pages = browser.contexts().flatMap((context) => context.pages());
  const page = pages[0];
  if (!page) throw new Error("没有找到打包后的页面");
  await page.waitForSelector(".app", { timeout: 45_000 });
  await page.waitForTimeout(1200);
  const version = await page.evaluate(() => window.tessera.getVersion());
  const drivers = await page.evaluate(() => window.tessera.invoke("list_drivers"));
  const demo = await page.evaluate(() => window.tessera.invoke("create_demo_connection"));
  const connId = await page.evaluate(
    (profileId) => window.tessera.invoke("connect", { profileId }),
    demo.id
  );
  await page.evaluate((id) => window.tessera.invoke("disconnect", { connId: id }), connId);
  await page.screenshot({ path: screenshot });
  console.log(
    JSON.stringify({
      ok: true,
      exe: path.relative(repo, exe),
      version,
      drivers: drivers.length,
      demo: demo.name,
      screenshot: path.relative(repo, screenshot),
    })
  );
  await browser.close();
} finally {
  if (process.platform === "win32") {
    spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { stdio: "ignore" });
  } else {
    child.kill("SIGKILL");
  }
  // 隔离数据留在 target/ 下，不和 Chromium 的文件锁较劲（target 本身就是产物目录）。
  console.error(`隔离数据留在 ${dataDir}`);
}
