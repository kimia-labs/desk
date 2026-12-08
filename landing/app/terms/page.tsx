import type { Metadata } from "next";
import { LegalPage } from "@/components/legal/LegalPage";
import { TERMS } from "@/content/legal/terms";

export const metadata: Metadata = {
  title: "Terms of Use · Kimia Desk",
  description: TERMS.lede,
};

export default function TermsPage() {
  return <LegalPage doc={TERMS} />;
}
