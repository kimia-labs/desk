import type { Metadata } from "next";
import { Inter, JetBrains_Mono, Urbanist } from "next/font/google";
import { SITE_URL } from "@/content/links";
import "./globals.css";

const inter = Inter({ variable: "--font-inter", subsets: ["latin"] });
// closest match to the Kimia wordmark (single-storey a, round e, same k), used for "Desk" beside the logo
const wordmark = Urbanist({ variable: "--font-wordmark", subsets: ["latin"] }); // variable font, so in-between weights work
const mono = JetBrains_Mono({ variable: "--font-mono", subsets: ["latin"], weight: "400" });

export const metadata: Metadata = {
  metadataBase: new URL(SITE_URL),
};

export default function RootLayout({ children }: LayoutProps<"/">) {
  return (
    <html lang="en" className={`${inter.variable} ${mono.variable} ${wordmark.variable} antialiased`}>
      <body>{children}</body>
    </html>
  );
}
