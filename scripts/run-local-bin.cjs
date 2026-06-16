const fs = require("node:fs");
const path = require("node:path");
const { spawn } = require("node:child_process");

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

const env = {
  ...process.env,
  HOME: homeDir,
  USERPROFILE: homeDir,
  TEMP: tmpDir,
  TMP: tmpDir,
};

if (cargoHome) {
  env.CARGO_HOME = cargoHome;
}

if (rustupHome) {
  env.RUSTUP_HOME = rustupHome;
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
