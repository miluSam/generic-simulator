"use server";

/**
 * 文件文本提取 Action
 *
 * 支持 .txt（直接读取）和 .docx（通过 mammoth 提取）。
 */

export async function extractFileTextAction(
  formData: FormData,
): Promise<{ text: string; fileName: string } | { error: string }> {
  const file = formData.get("file") as File | null;

  if (!file) {
    return { error: "未选择文件" };
  }

  const fileName = file.name.toLowerCase();
  const buffer = Buffer.from(await file.arrayBuffer());

  try {
    if (fileName.endsWith(".txt")) {
      const text = buffer.toString("utf-8");
      return { text, fileName: file.name };
    }

    if (fileName.endsWith(".docx")) {
      // 动态导入 mammoth（仅在需要时）
      const mammoth = await import("mammoth");
      const result = await mammoth.extractRawText({ buffer });
      return { text: result.value, fileName: file.name };
    }

    return { error: `不支持的文件格式：${file.name}。请上传 .txt 或 .docx 文件。` };
  } catch (error) {
    return {
      error: `文件解析失败：${error instanceof Error ? error.message : "未知错误"}`,
    };
  }
}