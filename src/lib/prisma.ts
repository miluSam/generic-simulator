import { PrismaClient } from "@/generated/prisma";

declare global {
  // eslint-disable-next-line no-var
  var __genericSimulatorPrisma: PrismaClient | undefined;
}

export const prisma =
  globalThis.__genericSimulatorPrisma ??
  new PrismaClient({
    log: process.env.NODE_ENV === "development" ? ["warn", "error"] : ["error"],
  });

if (process.env.NODE_ENV === "development") {
  globalThis.__genericSimulatorPrisma = prisma;
}

export default prisma;
