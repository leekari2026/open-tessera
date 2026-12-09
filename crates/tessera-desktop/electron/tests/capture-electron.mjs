import { _electron as electron } from "playwright";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const electronDir = path.resolve(import.meta.dirname, "..");
const repo = path.resolve(electronDir, "../../..");
const outDir = path.join(repo, "target/compare");
fs.mkdirSync(outDir, { recursive: true });

const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "tessera-electron-shot-"));
const app = await electron.launch({
  args: [electronDir],
  cwd: electronDir,
  env: { ...process.env, TESSERA_DATA_DIR: dataDir },
  timeout: 45_000,
});

try {
  const page = await app.firstWindow({ timeout: 45_000 });
  await page.waitForSelector(".app", { timeout: 45_000 });
  await page.waitForTimeout(1500);
  const drivers = await page.evaluate(() => window.tessera.invoke("list_drivers"));
  const version = await page.evaluate(() => window.tessera.getVersion());
  await page.screenshot({ path: path.join(outDir, "tessera-electron.png") });
  console.log(JSON.stringify({ ok: true, version, drivers: drivers.length }));
} finally {
  await app.close();
  fs.rmSync(dataDir, { recursive: true, force: true });
}
