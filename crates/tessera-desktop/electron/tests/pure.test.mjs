/**
 * 壳层的纯函数自测：打包目标映射，以及两处必须保持一致的命名规则。
 * 运行：node --test tests/pure.test.mjs
 */
import assert from "node:assert/strict";
import fs from "node:fs";
import test from "node:test";

import {
  cargoBuildPlan,
  daemonDirectory,
  hostPlatform,
  parseRustcHost,
  resolveTarget,
} from "../scripts/dist-targets.mjs";

const winHost = { platform: "win32", arch: "x64" };
const macHost = { platform: "darwin", arch: "arm64" };
const linuxHost = { platform: "linux", arch: "x64" };

test("不传参数时按宿主机探测产物与 Rust target", () => {
  assert.deepEqual(resolveTarget([], winHost), {
    platform: "win",
    arch: "x64",
    targets: ["nsis", "zip"],
    rustTarget: "x86_64-pc-windows-msvc",
    daemonDirectory: "bin/win-x64",
  });
  assert.deepEqual(resolveTarget([], macHost), {
    platform: "mac",
    arch: "arm64",
    targets: ["dmg", "zip"],
    rustTarget: "aarch64-apple-darwin",
    daemonDirectory: "bin/mac-arm64",
  });
  assert.deepEqual(resolveTarget([], linuxHost), {
    platform: "linux",
    arch: "x64",
    targets: ["appimage", "deb"],
    rustTarget: "x86_64-unknown-linux-gnu",
    daemonDirectory: "bin/linux-x64",
  });
});

test("--arch 可以换成同系统的另一个架构", () => {
  const target = resolveTarget(["--arch", "arm64"], winHost);
  assert.equal(target.arch, "arm64");
  assert.equal(target.rustTarget, "aarch64-pc-windows-msvc");
  assert.equal(target.daemonDirectory, "bin/win-arm64");

  const intel = resolveTarget(["--arch", "x64"], macHost);
  assert.equal(intel.rustTarget, "x86_64-apple-darwin");
});

test("--msi 是 Windows 的显式可选目标", () => {
  assert.deepEqual(resolveTarget(["--msi"], winHost).targets, ["nsis", "zip", "msi"]);
  assert.throws(() => resolveTarget(["--msi"], macHost), /只适用于 Windows/);
});

test("与宿主不一致的平台参数被拒绝，并说明原因", () => {
  assert.throws(() => resolveTarget(["--mac"], winHost), /同一系统上原生编译/);
  assert.throws(() => resolveTarget(["--linux"], macHost), /同一系统上原生编译/);
  assert.throws(() => resolveTarget(["--win"], linuxHost), /同一系统上原生编译/);
});

test("互相冲突或非法的参数被拒绝", () => {
  assert.throws(() => resolveTarget(["--win", "--linux"], winHost), /只能选一个/);
  assert.throws(() => resolveTarget(["--arch", "ia32"], winHost), /只支持 x64 或 arm64/);
  assert.throws(() => resolveTarget(["--arch"], winHost), /只支持 x64 或 arm64/);
  assert.throws(() => hostPlatform("freebsd"), /不支持的宿主系统/);
});

test("目标等于宿主三元组时不传 --target，否则传并换产物目录", () => {
  const native = cargoBuildPlan(resolveTarget([], winHost), "x86_64-pc-windows-msvc");
  assert.equal(native.cross, false);
  assert.deepEqual(native.args, ["build", "--release", "-p", "tessera-daemon"]);
  assert.equal(native.binary, "target/release/tessera-daemon.exe");

  const cross = cargoBuildPlan(
    resolveTarget(["--arch", "arm64"], winHost),
    "x86_64-pc-windows-msvc"
  );
  assert.equal(cross.cross, true);
  assert.deepEqual(cross.args, [
    "build",
    "--release",
    "-p",
    "tessera-daemon",
    "--target",
    "aarch64-pc-windows-msvc",
  ]);
  assert.equal(cross.binary, "target/aarch64-pc-windows-msvc/release/tessera-daemon.exe");

  assert.equal(daemonDirectory("mac", "x64"), "bin/mac-x64");
});

test("从 rustc -vV 里读出 host 三元组", () => {
  const lines = ["rustc 1.90.0 (…)", "binary: rustc", "commit-hash: abc", "host: x86_64-pc-windows-msvc", "release: 1.90.0"];
  assert.equal(parseRustcHost(lines.join("\n")), "x86_64-pc-windows-msvc");
  assert.equal(parseRustcHost("rustc 1.90.0"), null);
});

test("main.ts 定位 daemon 的目录规则与打包脚本一致", () => {
  const main = fs.readFileSync(new URL("../src/main.ts", import.meta.url), "utf8");
  assert.match(main, /process\.resourcesPath, "bin", `\$\{os\}-\$\{arch\}`/);
  // 平台名必须是 win / mac / linux，与 daemonDirectory 的拼接一致。
  const platformRule = main.match(/const os = ([^;]+);/);
  assert.ok(platformRule, "main.ts 里应有 os 的映射");
  for (const name of ["win", "mac", "linux"]) {
    assert.ok(platformRule[1].includes(`"${name}"`), `os 映射缺少 ${name}`);
  }
});
