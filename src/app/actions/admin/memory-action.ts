"use server";

import { revalidatePath } from "next/cache";
import prisma from "@/lib/prisma";
import { embedMemoryEntry } from "@/lib/vector/memory-service";

export async function reindexProjectMemories(formData: FormData) {
  const projectId = Number(formData.get("projectId"));
  if (!projectId) throw new Error("Project ID required");

  const memories = await prisma.memoryEntry.findMany({
    where: { projectId },
  });

  for (const memory of memories) {
    await embedMemoryEntry(memory);
  }

  revalidatePath("/admin/memories");
}

export async function deleteMemoryVectors(formData: FormData) {
  const projectId = Number(formData.get("projectId"));
  if (!projectId) throw new Error("Project ID required");

  const { deleteMemoryVector } = await import("@/lib/vector/memory-service");
  const memories = await prisma.memoryEntry.findMany({
    where: { projectId },
    select: { id: true },
  });

  for (const mem of memories) {
    await deleteMemoryVector(projectId, mem.id);
  }

  revalidatePath("/admin/memories");
}