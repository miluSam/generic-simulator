import { redirect } from "next/navigation";

export const dynamic = "force-dynamic";

export default function LegacyAdminWorldSkillsRedirectPage() {
  redirect("/admin/world-skills");
}
