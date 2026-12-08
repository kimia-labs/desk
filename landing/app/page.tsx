import type { Metadata } from "next";
import { Footer } from "@/components/layout/Footer";
import { Navbar } from "@/components/layout/Navbar";
import { SmoothScroll } from "@/components/layout/SmoothScroll";
import { Features } from "@/components/sections/Features";
import { Hero } from "@/components/sections/Hero";
import { Markets } from "@/components/sections/Markets";
import { Mission } from "@/components/sections/Mission";
import { Notes } from "@/components/sections/Notes";
import { Products } from "@/components/sections/Products";
import { Security } from "@/components/sections/Security";
import { SecurityKeys } from "@/components/sections/SecurityKeys";
import { Statement } from "@/components/sections/Statement";
import { Stories } from "@/components/sections/Stories";
import { Venues } from "@/components/sections/Venues";
import { Hatch } from "@/components/ui/Hatch";
import shared from "@/styles/shared.module.css";

export const metadata: Metadata = {
  title: "Kimia Desk · Trade every Solana venue from one desk",
  description: "Perps and prediction markets on one board. Keys encrypted on your Mac, unlocked with Touch ID.",
};

export default function Home() {
  return (
    <div className={shared.page}>
      <SmoothScroll />
      <Navbar />
      <main className={shared.frame}>
        <Hero />
        <Statement />
        <Hatch />
        <Features />
        <Hatch />
        <SecurityKeys />
        <Hatch />
        <Venues />
        <Hatch />
        <Markets />
        <Hatch />
        <Products />
        <Hatch />
        <Stories />
        <Hatch />
        <Notes />
        <Hatch />
        <Security />
        <Hatch />
        <Mission />
      </main>
      <Footer />
    </div>
  );
}
