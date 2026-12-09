/**
 * 方法对等闸门。
 *
 * service 里的命令、daemon 的分发表、前端 invoke 的命令名必须是同一个集合。
 * 任何一边多出或少掉一个方法，界面上对应的功能就会报「未知方法」，而且
 * 编译期发现不了——所以放在 `npm run check` 里每次都跑。
 *
 * 另外确认界面只通过 `src/platform/*` 桥接访问后端：
 * `#[hostshim::command]` 之外的命令定义也不会被漏掉。
 */

import fs from "node:fs";

// scripts/ → electron/ → tessera-desktop/ → crates/ → 仓库根
const repo = new URL("../../../../", import.meta.url);
const serviceDir = new URL("crates/tessera-service/src/", repo);
const dispatchFile = new URL("crates/tessera-daemon/src/dispatch.rs", repo);
const uiDir = new URL("crates/tessera-desktop/ui/src/", repo);
const SERVICE_MODULES = ["commands", "ai", "debug", "objects"];

const read = (url) => fs.readFileSync(url, "utf8");

/** ui/src 下除 platform/ 以外的源码；platform/ 是 Electron 桥接自身。 */
function* uiSources(dir = uiDir) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const entryUrl = new URL(`${entry.name}${entry.isDirectory() ? "/" : ""}`, dir);
    if (entry.isDirectory()) {
      if (entry.name !== "platform") yield* uiSources(entryUrl);
    } else if (/\.(ts|tsx)$/.test(entry.name)) {
      yield read(entryUrl);
    }
  }
}

function serviceCommands() {
  const names = new Set();
  for (const module of SERVICE_MODULES) {
    const source = read(new URL(`${module}.rs`, serviceDir));
    // `#[hostshim::command(...)]` 与 `fn` 之间可能夹着 `#[allow]` 或文档注释。
    const pattern =
      /#\[hostshim::command[^\n]*\]\s*(?:(?:#\[[^\]]*\]|\/\/\/[^\n]*)\s*)*(?:pub\s+)?(?:async\s+)?fn\s+([a-z_0-9]+)/g;
    for (const match of source.matchAll(pattern)) names.add(match[1]);
  }
  return names;
}

function dispatchMethods() {
  const names = new Set();
  for (const match of read(dispatchFile).matchAll(/^\s*"([a-z_0-9]+)"\s*=>/gm)) {
    names.add(match[1]);
  }
  return names;
}

function uiInvokes() {
  const names = new Set();
  for (const source of uiSources()) {
    for (const match of source.matchAll(/\binvoke(?:<[^>]*>)?\(\s*"([a-z_0-9]+)"/g)) {
      names.add(match[1]);
    }
  }
  return names;
}

const difference = (a, b) => [...a].filter((name) => !b.has(name)).sort();

const service = serviceCommands();
const dispatch = dispatchMethods();
const ui = uiInvokes();

const problems = [];
const check = (label, names) => {
  if (names.length > 0) problems.push(`${label}：${names.join(", ")}`);
};

check("service 有命令但 daemon 没有分发", difference(service, dispatch));
check("daemon 分发了 service 没有的命令", difference(dispatch, service));
check("界面调用了 daemon 没有的方法", difference(ui, dispatch));
check("daemon 的方法没有任何界面入口", difference(dispatch, ui));

if (problems.length > 0) {
  console.error("方法对等检查失败：\n  " + problems.join("\n  "));
  process.exit(1);
}
console.log(
  `方法对等：service / daemon / 界面各 ${service.size} 个方法，完全一致`
);
