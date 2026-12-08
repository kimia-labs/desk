import type { Metadata } from "next";
import { LegalPage } from "@/components/legal/LegalPage";
import { PRIVACY } from "@/content/legal/privacy";

export const metadata: Metadata = {
  title: "Privacy Policy · Kimia Desk",
  description: PRIVACY.lede,
};

export default function PrivacyPage() {
  return <LegalPage doc={PRIVACY} />;
}
