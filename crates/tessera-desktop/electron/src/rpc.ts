import { spawn, type ChildProcessWithoutNullStreams } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { createInterface, type Interface } from "node:readline";

import { dataDir } from "./paths";

type Pending = {
  resolve: (value: unknown) => void;
  reject: (error: Error) => void;
};

export type EventHandler = (channel: string, payload: unknown) => void;

/** daemon 意外退出（崩溃或无响应）时触发；正常关闭不会触发。 */
export type ExitHandler = (reason: string) => void;

/** daemon 声明的协议版本；`ready` 之前是 `null`。 */
export const PROTOCOL = 1;
const READY_TIMEOUT_MS = 20_000;
const HEALTH_INTERVAL_MS = 30_000;
const HEALTH_TIMEOUT_MS = 10_000;
/** 连续这么多次健康检查无应答，就按卡死处理。 */
const HEALTH_MAX_FAILURES = 2;

export class DaemonClient {
  private child: ChildProcessWithoutNullStreams;
  private reader: Interface;
  private pending = new Map<number, Pending>();
  private nextId = 1;
  private closing = false;
  private log: fs.WriteStream;
  private healthTimer: NodeJS.Timeout | null = null;
  private healthFailures = 0;
  readonly ready: Promise<void>;
  protocol: number | null = null;

  constructor(binary: string, onEvent: EventHandler, onExit: ExitHandler) {
    // 与 Rust 侧的日志放在同一个目录，「打开日志目录」时能一起看到。
    const logPath = path.join(dataDir(), "logs", "daemon.log");
    fs.mkdirSync(path.dirname(logPath), { recursive: true });
    this.log = fs.createWriteStream(logPath, { flags: "a" });
    this.log.write(`\n=== daemon start ${new Date().toISOString()} ===\n`);

    this.child = spawn(binary, [], {
      stdio: ["pipe", "pipe", "pipe"],
      windowsHide: true,
      env: { ...process.env },
    });

    this.child.stderr.on("data", (chunk: Buffer) => {
      this.log.write(chunk);
    });

    this.reader = createInterface({ input: this.child.stdout });
    this.reader.on("line", (line) => {
      let message: Record<string, unknown>;
      try {
        message = JSON.parse(line) as Record<string, unknown>;
      } catch {
        this.log.write(`[bad json] ${line}\n`);
        return;
      }
      if (message.method === "event") {
        const params = message.params as { channel?: string; payload?: unknown } | undefined;
        onEvent(params?.channel ?? "", params?.payload);
        return;
      }
      if (typeof message.id === "number") {
        const pending = this.pending.get(message.id);
        if (!pending) return;
        this.pending.delete(message.id);
        const error = message.error as { message?: unknown } | undefined;
        if (error) {
          const text =
            typeof error.message === "string" ? error.message : JSON.stringify(error.message);
          pending.reject(new Error(text || "daemon 调用失败"));
        } else {
          pending.resolve(message.result);
        }
      }
    });

    this.child.on("exit", (code) => {
      this.reader.close();
      const error = new Error(`tessera-daemon 已退出（code=${code}）`);
      for (const pending of this.pending.values()) pending.reject(error);
      this.pending.clear();
      this.stopHealthCheck();
      this.log.end();
      if (!this.closing) onExit(`tessera-daemon 已退出（code=${code}）`);
    });

    this.child.on("error", (error) => {
      this.log.write(`[spawn error] ${error.message}\n`);
    });

    this.ready = new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error("tessera-daemon 启动超时")), READY_TIMEOUT_MS);
      this.reader.on("line", (line) => {
        let message: Record<string, unknown>;
        try {
          message = JSON.parse(line) as Record<string, unknown>;
        } catch {
          // ready 之外的坏行交给主循环处理
          return;
        }
        if (message.method === "ready") {
          clearTimeout(timer);
          const params = message.params as { protocol?: unknown } | undefined;
          this.protocol = typeof params?.protocol === "number" ? params.protocol : null;
          this.startHealthCheck();
          resolve();
        }
      });
    });
  }

  request<T>(method: string, params: unknown): Promise<T> {
    if (this.child.killed || this.pending.size > 1000) {
      return Promise.reject(new Error("tessera-daemon 不可用"));
    }
    const id = this.nextId++;
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, { resolve: resolve as (value: unknown) => void, reject });
      try {
        this.child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id, method, params })}\n`);
      } catch (error) {
        this.pending.delete(id);
        reject(error instanceof Error ? error : new Error(String(error)));
      }
    });
  }

  /**
   * 每 30 秒 ping 一次。请求线程卡死时进程还在、端口也开着，只有应答超时
   * 能发现；连续两次无应答就结束进程，交给上层重启。
   */
  private startHealthCheck(): void {
    this.healthTimer = setInterval(() => {
      void (async () => {
        const answer = await Promise.race([
          this.request<string>("ping", {}).then(
            () => "ok",
            () => "error"
          ),
          new Promise<string>((resolve) => setTimeout(() => resolve("timeout"), HEALTH_TIMEOUT_MS)),
        ]);
        if (answer === "ok") {
          this.healthFailures = 0;
          return;
        }
        if (this.closing) return;
        this.healthFailures += 1;
        this.log.write(`[health] ping ${answer} (${this.healthFailures}/${HEALTH_MAX_FAILURES})\n`);
        if (this.healthFailures >= HEALTH_MAX_FAILURES) {
          this.log.write("[health] daemon 无应答，结束进程\n");
          this.child.kill();
        }
      })();
    }, HEALTH_INTERVAL_MS);
  }

  private stopHealthCheck(): void {
    if (this.healthTimer) clearInterval(this.healthTimer);
    this.healthTimer = null;
  }

  async dispose(): Promise<void> {
    if (this.closing) return;
    this.closing = true;
    this.stopHealthCheck();
    try {
      this.child.stdin.end();
    } catch {
      // 已经关闭
    }
    await new Promise<void>((resolve) => {
      const timer = setTimeout(() => {
        this.child.kill();
        resolve();
      }, 3_000);
      this.child.once("exit", () => {
        clearTimeout(timer);
        resolve();
      });
    });
  }
}

/** 协议版本与壳层不一致时只告警：方法名两边都是同一份源码生成的。 */
export function protocolWarning(actual: number | null): string | null {
  if (actual === PROTOCOL) return null;
  return `tessera-daemon 协议版本 ${actual ?? "未知"}，壳层期望 ${PROTOCOL}`;
}
