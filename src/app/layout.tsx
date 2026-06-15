import type { Metadata } from "next";
import "./globals.css";

export const metadata: Metadata = {
  title: "通用模拟器",
  description: "一个面向多题材、多模型、多记忆策略的通用文本模拟器平台。",
};

export default function RootLayout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="zh-CN">
      <body>{children}</body>
    </html>
  );
}
