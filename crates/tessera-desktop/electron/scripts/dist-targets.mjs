/**
 * 打包目标的纯映射：宿主机 → 产物、Rust target、daemon 资源目录。
 *
 * 只做计算、不碰文件，`tests/pure.test.mjs` 用 `node --test` 逐条核对。
 */

/** 各平台默认产物；`--msi` 时 Windows 额外加 msi。 */
export const TARGETS = {
  win: ["nsis", "zip"],
  mac: ["dmg", "zip"],
  linux: ["appimage", "deb"],
};

const PLATFORM_FLAGS = ["--win", "--mac", "--linux"];
const ARCHES = ["x64", "arm64"];

/**
 * Rust 目标三元组。daemon 与安装包必须在同一台机器上原生构建：
 * native-tls / rusqlite 的 C 依赖让跨操作系统交叉编译得不偿失。
 */
const RUST_TARGETS = {
  "win-x64": "x86_64-pc-windows-msvc",
  "win-arm64": "aarch64-pc-windows-msvc",
  "mac-x64": "x86_64-apple-darwin",
  "mac-arm64": "aarch64-apple-darwin",
  "linux-x64": "x86_64-unknown-linux-gnu",
  "linux-arm64": "aarch64-unknown-linux-gnu",
};

export function hostPlatform(platform = process.platform) {
  if (platform === "win32") return "win";
  if (platform === "darwin") return "mac";
  if (platform === "linux") return "linux";
  throw new Error(`不支持的宿主系统：${platform}`);
}

export function hostArch(arch = process.arch) {
  if (!ARCHES.includes(arch)) throw new Error(`不支持的宿主架构：${arch}`);
  return arch;
}

/** 安装包里 daemon 的目录：`bin/<os>-<arch>/`，与 main.ts 的 daemonBinary() 一致。 */
export function daemonDirectory(platform, arch) {
  return `bin/${platform}-${arch}`;
}

export function daemonFileName(platform) {
  return platform === "win" ? "tessera-daemon.exe" : "tessera-daemon";
}

/**
 * 解析 `npm run dist -- <args>`。
 *
 * 不传参数时按宿主机探测。显式参数只能选当前宿主能原生构建的目标：
 * `--win / --mac / --linux` 必须与宿主一致，`--arch` 可以换成同系统的另一个架构
 * （需要先 `rustup target add` 对应的 target）。
 */
export function resolveTarget(argv, env = { platform: process.platform, arch: process.arch }) {
  const platforms = argv.filter((arg) => PLATFORM_FLAGS.includes(arg));
  if (platforms.length > 1) throw new Error(`--win / --mac / --linux 只能选一个：${platforms.join(" ")}`);

  const platform = platforms.length === 0 ? hostPlatform(env.platform) : platforms[0].slice(2);
  if (platform !== hostPlatform(env.platform)) {
    throw new Error(
      `不能在 ${env.platform} 上构建 ${platform} 包：tessera-daemon 需要与安装包在同一系统上原生编译，` +
        "请在对应的系统上运行 npm run dist。"
    );
  }

  let arch = hostArch(env.arch);
  const archIndex = argv.indexOf("--arch");
  if (archIndex !== -1) {
    arch = argv[archIndex + 1];
    if (!ARCHES.includes(arch)) throw new Error(`--arch 只支持 x64 或 arm64，收到：${argv[archIndex + 1]}`);
  }

  const msi = argv.includes("--msi");
  if (msi && platform !== "win") throw new Error("--msi 只适用于 Windows 包");

  const key = `${platform}-${arch}`;
  return {
    platform,
    arch,
    targets: [...TARGETS[platform], ...(msi ? ["msi"] : [])],
    rustTarget: RUST_TARGETS[key],
    daemonDirectory: daemonDirectory(platform, arch),
  };
}

/** `rustc -vV` 里的 `host:` 行；解析不了时返回 `null`。 */
export function parseRustcHost(stdout) {
  return stdout.match(/^host:\s*(\S+)/m)?.[1] ?? null;
}

/**
 * cargo 产物路径与是否需要 `--target`。
 * 目标等于宿主默认三元组时不传 `--target`，产物在 `target/release`；
 * 否则在 `target/<triple>/release`。
 */
export function cargoBuildPlan(target, rustHost) {
  const cross = target.rustTarget !== rustHost;
  const releaseDir = cross ? pathJoin("target", target.rustTarget, "release") : pathJoin("target", "release");
  return {
    cross,
    args: ["build", "--release", "-p", "tessera-daemon", ...(cross ? ["--target", target.rustTarget] : [])],
    binary: pathJoin(releaseDir, daemonFileName(target.platform)),
  };
}

function pathJoin(...parts) {
  return parts.join("/");
}
