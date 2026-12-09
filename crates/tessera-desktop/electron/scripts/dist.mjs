import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

import { Arch, Platform, build } from "electron-builder";

import { cargoBuildPlan, parseRustcHost, resolveTarget } from "./dist-targets.mjs";

/** 本脚本的平台名（win/mac/linux）→ electron-builder 的 Platform。 */
const PLATFORMS = {
  win: Platform.WINDOWS,
  mac: Platform.MAC,
  linux: Platform.LINUX,
};

const electronDir = path.resolve(import.meta.dirname, "..");
const repo = path.resolve(electronDir, "../../..");
const ui = path.resolve(electronDir, "../ui");
const npm = process.platform === "win32" ? "npm.cmd" : "npm";

// electron-builder 从 process.env 读这些设置。镜像在国内网络下决定能不能下完；
// 用户显式设置的值优先。
process.env.ELECTRON_MIRROR ||= "https://npmmirror.com/mirrors/electron/";
process.env.ELECTRON_BUILDER_BINARIES_MIRROR ||=
  "https://npmmirror.com/mirrors/electron-builder-binaries/";
// 没有签名证书时不要尝试自动发现（Windows 打包也会去问一次钥匙串）。
process.env.CSC_IDENTITY_AUTO_DISCOVERY ||= "false";

function run(command, args, cwd, env = process.env) {
  console.log(`\n$ ${command} ${args.join(" ")}  (cwd=${cwd})`);
  execFileSync(command, args, { cwd, stdio: "inherit", env, shell: process.platform === "win32" });
}

// 不传参数即按宿主机探测；显式参数与不可能的组合都在这里校验。
const target = resolveTarget(process.argv.slice(2));
console.log(
  `打包目标：${target.platform}-${target.arch}（${target.targets.join(" + ")}），` +
    `Rust target：${target.rustTarget}`
);

run(npm, ["run", "build"], ui);
run(npm, ["run", "build:main"], electronDir);

const rustHost = parseRustcHost(execFileSync("rustc", ["-vV"], { encoding: "utf8" }));
if (!rustHost) throw new Error("无法从 rustc -vV 里读出 host 三元组");
const plan = cargoBuildPlan(target, rustHost);
run("cargo", plan.args, repo);

const daemon = path.join(repo, plan.binary);
if (!fs.existsSync(daemon)) throw new Error(`cargo 没有产出 daemon：${daemon}`);

const notarize = Boolean(
  process.env.APPLE_ID ||
    (process.env.APPLE_API_KEY && process.env.APPLE_API_KEY_ID && process.env.APPLE_API_ISSUER)
);

// 输出目录默认走 electron-builder.yml 里的 dist/electron；构建机上有扫描器
// 长时间占用 app.asar 时，可以用 TESSERA_DIST_OUTPUT 指到别的目录再拷回来。
const outputOverride = process.env.TESSERA_DIST_OUTPUT?.trim();

await build({
  projectDir: electronDir,
  targets: PLATFORMS[target.platform].createTarget(target.targets, Arch[target.arch]),
  publish: "never",
  config: {
    ...(outputOverride ? { directories: { output: path.resolve(repo, outputOverride) } } : {}),
    // daemon 按 <os>-<arch> 分目录，运行时由 main.ts 按同一规则定位。
    extraResources: [
      {
        from: daemon,
        to: `${target.daemonDirectory}/${path.basename(daemon)}`,
      },
    ],
    // 没有公证凭据时保持未签名构建，不因缺少凭据而失败。
    ...(target.platform === "mac" ? { mac: { notarize } } : {}),
  },
});

console.log(`\n${target.platform}-${target.arch} 包已生成：${path.join(repo, "dist/electron")}`);
