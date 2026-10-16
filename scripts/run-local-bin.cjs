const fs = require("node:fs");
const path = require("node:path");
const { spawn, spawnSync } = require("node:child_process");

const [, , binName, ...args] = process.argv;

if (!binName) {
  console.error("缺少要执行的本地命令，例如：tauri dev 或 vite build。");
  process.exit(1);
}

const projectRoot = process.cwd();
const homeDir = path.join(projectRoot, ".codex-home");
const tmpDir = path.join(projectRoot, ".codex-tmp");
const documentsDir = path.join(homeDir, "My Documents");
const originalUserProfile = process.env.USERPROFILE || process.env.HOME || "";
const cargoHome = process.env.CARGO_HOME || (originalUserProfile ? path.join(originalUserProfile, ".cargo") : undefined);
const rustupHome = process.env.RUSTUP_HOME || (originalUserProfile ? path.join(originalUserProfile, ".rustup") : undefined);

fs.mkdirSync(documentsDir, { recursive: true });
fs.mkdirSync(tmpDir, { recursive: true });

// tauri dev 会直接运行桌面应用：Windows 按 USERPROFILE 解析日志与应用数据目录，
// 重定向后路径不存在，日志插件启动即崩溃，也读不到用户真实存档。构建与测试仍保持隔离。
const runsDesktopApp = binName === "tauri" && args[0] === "dev";

const env = {
  ...process.env,
  ...(runsDesktopApp ? {} : { HOME: homeDir, USERPROFILE: homeDir }),
  TEMP: tmpDir,
  TMP: tmpDir,
};

if (cargoHome) {
  env.CARGO_HOME = cargoHome;
}

if (rustupHome) {
  env.RUSTUP_HOME = rustupHome;
}

if (process.platform === "win32" && ["tauri", "cargo"].includes(binName)) {
  const pathKeys = Object.keys(env).filter((key) => key.toLowerCase() === "path").sort();
  // Node uses the first lexicographic key on Windows. Keep its value and remove
  // differently cased duplicates before preparing the child's search path.
  const pathKey = pathKeys[0] || "PATH";
  for (const duplicateKey of pathKeys.slice(1)) delete env[duplicateKey];
  const prependPath = (directory) => {
    const entries = (env[pathKey] || "").split(path.delimiter).filter(Boolean);
    env[pathKey] = [directory, ...entries.filter((entry) => entry.toLowerCase() !== directory.toLowerCase())].join(path.delimiter);
  };
  const cargoBin = cargoHome && path.join(cargoHome, "bin");
  if (cargoBin && fs.existsSync(path.join(cargoBin, "cargo.exe"))) {
    prependPath(cargoBin);
  }

  const requestedTargets = args.flatMap((arg, index) => {
    if (arg === "--target") return [args[index + 1]];
    return arg.startsWith("--target=") ? [arg.slice("--target=".length)] : [];
  });
  if (requestedTargets.length === 0 && env.CARGO_BUILD_TARGET) {
    requestedTargets.push(env.CARGO_BUILD_TARGET);
  }
  const gnuTarget = "x86_64-pc-windows-gnu";
  const rustc = cargoBin && fs.existsSync(path.join(cargoBin, "rustc.exe"))
    ? path.join(cargoBin, "rustc.exe") : "rustc";
  const compilerRoot = env.YIDIAN_GNU_TOOLCHAIN_DIR || env.W64DEVKIT_HOME
    || path.resolve(projectRoot, "..", "..", "yidian-toolchain", "w64devkit-2.10.0");
  const compilerBin = path.join(compilerRoot, "bin");
  const usesGnuTarget = requestedTargets.every((target) => target === gnuTarget);
  if (usesGnuTarget && fs.existsSync(path.join(compilerBin, "gcc.exe"))) {
    const version = spawnSync(rustc, ["-vV"], { cwd: projectRoot, env, encoding: "utf8", windowsHide: true });
    if (version.status === 0 && version.stdout.split(/\r?\n/).includes(`host: ${gnuTarget}`)) {
      // These variables belong only to this project command. Keep explicit
      // compiler choices, and leave MSVC or other target toolchains untouched.
      env.CC ||= path.join(compilerBin, "gcc.exe");
      env.AR ||= path.join(compilerBin, "ar.exe");
      env.RC ||= path.join(compilerBin, "windres.exe");
      env.WINDRES ||= path.join(compilerBin, "windres.exe");
      prependPath(compilerBin);

      const sysroot = spawnSync(rustc, ["--print", "sysroot"], { cwd: projectRoot, env, encoding: "utf8", windowsHide: true });
      if (sysroot.status === 0) {
        const runtimeLibraries = path.join(sysroot.stdout.trim(), "lib", "rustlib", gnuTarget, "lib", "self-contained");
        // Rust supplies libgcc_eh, which this portable GCC distribution omits.
        if (fs.existsSync(path.join(runtimeLibraries, "libgcc_eh.a"))) {
          env.LIBRARY_PATH = [runtimeLibraries, env.LIBRARY_PATH].filter(Boolean).join(path.delimiter);
        }
      }
    }
  }
}

function resolveBin(name) {
  if (name === "vite") {
    const vitePackageJson = require.resolve("vite/package.json", { paths: [projectRoot] });
    return [process.execPath, [path.join(path.dirname(vitePackageJson), "bin", "vite.js")]];
  }

  if (name === "tauri") {
    const tauriPackageJson = require.resolve("@tauri-apps/cli/package.json", { paths: [projectRoot] });
    return [process.execPath, [path.join(path.dirname(tauriPackageJson), "tauri.js")]];
  }

  if (name === "cargo" && cargoHome) {
    const cargoExecutable = path.join(cargoHome, "bin", process.platform === "win32" ? "cargo.exe" : "cargo");
    if (fs.existsSync(cargoExecutable)) return [cargoExecutable, []];
  }

  return [name, []];
}

const [command, baseArgs] = resolveBin(binName);

const child = spawn(command, [...baseArgs, ...args], {
  cwd: projectRoot,
  env,
  stdio: "inherit",
  shell: false,
});

child.on("exit", (code, signal) => {
  if (signal) {
    process.kill(process.pid, signal);
    return;
  }

  process.exit(code ?? 0);
});

child.on("error", (error) => {
  console.error(error);
  process.exit(1);
});
