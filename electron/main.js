const { app, BrowserWindow } = require("electron");
const { spawn } = require("child_process");
const path = require("path");
const fs = require("fs");

// 延迟初始化——app.getPath() 必须在 ready 事件后才能调用
let DATA_DIR, DOT_ENV;

function ensureDataDir() {
  if (!fs.existsSync(DATA_DIR)) {
    fs.mkdirSync(DATA_DIR, { recursive: true });
  }
}

function ensureEnvFile() {
  if (!fs.existsSync(DOT_ENV)) {
    const defaultEnv = [
      `DATABASE_URL="file:${DATA_DIR.replace(/\\/g, "/")}/generic-simulator.db"`,
      `ENCRYPTION_KEY="${require("crypto").randomBytes(32).toString("hex")}"`,
      `EMBEDDING_DIR="${DATA_DIR.replace(/\\/g, "/")}/embeddings"`,
      "",
    ].join("\n");
    fs.writeFileSync(DOT_ENV, defaultEnv, "utf-8");
  }
}

let mainWindow = null;
let nextServer = null;

async function startNextServer() {
  return new Promise((resolve, reject) => {
    // 开发模式：用已有的 dev server；生产模式：启动 standalone server
    const isDev = !app.isPackaged;

    if (isDev) {
      // 开发模式：假设用户已手动启动 pnpm dev
      resolve(3017);
      return;
    }

    // 生产模式：启动 standalone Next.js server
    const serverPath = path.join(process.resourcesPath, ".next", "standalone");
    const server = spawn(
      process.execPath,
      [path.join(serverPath, "server.js")],
      {
        cwd: serverPath,
        env: {
          ...process.env,
          PORT: "3017",
          NODE_ENV: "production",
        },
        stdio: ["ignore", "pipe", "pipe"],
      }
    );

    server.stderr.on("data", (data) => {
      const msg = data.toString();
      if (msg.includes("Ready in") || msg.includes("started")) {
        resolve(3017);
      }
    });

    server.on("error", reject);
    server.on("exit", (code) => {
      if (code !== 0 && !nextServer) {
        reject(new Error(`Next.js server exited with code ${code}`));
      }
    });

    // 超时兜底
    setTimeout(() => resolve(3017), 8000);
    nextServer = server;
  });
}

function createWindow(port) {
  mainWindow = new BrowserWindow({
    width: 1400,
    height: 900,
    minWidth: 1024,
    minHeight: 700,
    title: "通用模拟器",
    webPreferences: {
      preload: path.join(__dirname, "preload.js"),
      contextIsolation: true,
      nodeIntegration: false,
    },
  });

  const url = app.isPackaged
    ? `http://localhost:${port}`
    : `http://localhost:${port}`;

  mainWindow.loadURL(url);

  // 开发模式打开 DevTools
  if (!app.isPackaged) {
    mainWindow.webContents.openDevTools({ mode: "detach" });
  }

  mainWindow.on("closed", () => {
    mainWindow = null;
  });
}

app.whenReady().then(async () => {
  DATA_DIR = path.join(app.getPath("userData"), "data");
  DOT_ENV = path.join(app.getPath("userData"), ".env");

  ensureDataDir();
  ensureEnvFile();

  const port = await startNextServer();
  createWindow(port);

  app.on("activate", () => {
    if (BrowserWindow.getAllWindows().length === 0) {
      createWindow(port);
    }
  });
});

app.on("window-all-closed", () => {
  if (nextServer) {
    nextServer.kill();
  }
  if (process.platform !== "darwin") {
    app.quit();
  }
});