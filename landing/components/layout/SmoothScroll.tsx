"use client";

import { ReactLenis } from "lenis/react";
import "lenis/dist/lenis.css";

/** Lenis smooth scrolling for the whole page; in-page links (#notes, #security) glide too. Reduced motion is honoured by default. */
export function SmoothScroll() {
  return <ReactLenis root options={{ lerp: 0.1, anchors: true }} />;
}
