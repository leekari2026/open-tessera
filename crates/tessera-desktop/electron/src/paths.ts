import { app } from "electron";
import os from "node:os";
import path from "node:path";

/**
 * 应用数据目录，与 Rust 侧 `dirs::data_dir()` 下的 `tessera` 保持一致：
 * Windows 是 `%APPDATA%\tessera`，macOS 是 `~/Library/Application Support/tessera`，
 * Linux 是 `$XDG_DATA_HOME/tessera`（默认 `~/.local/share/tessera`）。
 * 设置了 `TESSERA_DATA_DIR` 时以它为准。
 *
 * 连接、设置、日志都由 Rust 侧按同一规则落盘，两边必须指向同一个目录。
 */
export function dataDir(): string {
  const override = process.env.TESSERA_DATA_DIR?.trim();
  if (override) return override;
  if (process.platform === "linux") {
    const base = process.env.XDG_DATA_HOME || path.join(os.homedir(), ".local", "share");
    return path.join(base, "tessera");
  }
  return path.join(app.getPath("appData"), "tessera");
}
