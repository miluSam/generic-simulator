const { contextBridge, ipcRenderer } = require("electron");

contextBridge.exposeInMainWorld("simulator", {
  // 文件系统操作（仅在主进程可用）
  openFile: (options) => ipcRenderer.invoke("dialog:openFile", options),
  saveFile: (filePath, content) => ipcRenderer.invoke("fs:saveFile", filePath, content),
  readFile: (filePath) => ipcRenderer.invoke("fs:readFile", filePath),

  // 数据路径
  getDataPath: () => ipcRenderer.invoke("app:getDataPath"),

  // 平台信息
  platform: process.platform,
  isElectron: true,
});