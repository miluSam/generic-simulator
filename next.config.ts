import type { NextConfig } from "next";

const nextConfig: NextConfig = {
  eslint: {
    ignoreDuringBuilds: true,
  },
  devIndicators: false,
  output: "standalone",
  outputFileTracingRoot: process.cwd(),
  serverExternalPackages: ["@lancedb/lancedb"],
};

export default nextConfig;
