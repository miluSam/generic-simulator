import type { NextConfig } from "next";

const nextConfig: NextConfig = {
  eslint: {
    ignoreDuringBuilds: true,
  },
  devIndicators: false,
  outputFileTracingRoot: process.cwd(),
};

export default nextConfig;
