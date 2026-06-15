const fs = require("node:fs");
const path = require("node:path");
const { spawn } = require("node:child_process");

const [, , binName, ...args] = process.argv;

if (!binName) {
  console.error("缺少要执行的本地命令，例如：next build 或 prisma generate。");
  process.exit(1);
}

const projectRoot = process.cwd();
const homeDir = path.join(projectRoot, ".codex-home");
const tmpDir = path.join(projectRoot, ".codex-tmp");
const documentsDir = path.join(homeDir, "My Documents");

fs.mkdirSync(documentsDir, { recursive: true });
fs.mkdirSync(tmpDir, { recursive: true });

const env = {
  ...process.env,
  HOME: homeDir,
  USERPROFILE: homeDir,
  TEMP: tmpDir,
  TMP: tmpDir,
};

function resolveBin(name) {
  if (name === "next") {
    return [process.execPath, [require.resolve("next/dist/bin/next", { paths: [projectRoot] })]];
  }

  if (name === "prisma") {
    return [process.execPath, [require.resolve("prisma/build/index.js", { paths: [projectRoot] })]];
  }

  if (name === "electron") {
    return [require.resolve("electron/dist/electron.exe", { paths: [projectRoot] }), []];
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
