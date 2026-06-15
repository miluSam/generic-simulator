"use server";

import { revalidatePath } from "next/cache";
import prisma from "@/lib/prisma";
import { slugify, toOptionalString } from "@/lib/utils";

export async function createProjectAction(formData: FormData) {
  const name = String(formData.get("name") ?? "").trim();
  const genre = String(formData.get("genre") ?? "").trim();
  const description = toOptionalString(formData.get("description"));
  const defaultMode = String(formData.get("defaultMode") ?? "MIXED");

  if (!name) {
    throw new Error("项目名称不能为空");
  }

  if (!genre) {
    throw new Error("题材类型不能为空");
  }

  const baseSlug = slugify(name) || "simulation-project";
  let slug = baseSlug;
  let counter = 1;

  while (await prisma.simulationProject.findUnique({ where: { slug } })) {
    counter += 1;
    slug = `${baseSlug}-${counter}`;
  }

  await prisma.simulationProject.create({
    data: {
      name,
      slug,
      genre,
      description,
      defaultMode: defaultMode as "CHOICE" | "DIALOGUE" | "MIXED",
      status: "DRAFT",
    },
  });

  revalidatePath("/");
}

export async function archiveProjectAction(formData: FormData) {
  const id = Number(formData.get("id"));
  if (!Number.isFinite(id)) {
    throw new Error("项目 ID 无效");
  }

  await prisma.simulationProject.update({
    where: { id },
    data: { status: "ARCHIVED" },
  });

  revalidatePath("/");
}
