import { useEffect, useState, type RefObject } from "react";

export type Fullscreen = { isFullscreen: boolean; toggle: () => void };

/** Native fullscreen on `ref`'s element; Esc exits through the browser. */
export function useFullscreen(ref: RefObject<HTMLElement | null>): Fullscreen {
  const [isFullscreen, setFullscreen] = useState(false);
  useEffect(() => {
    const sync = () => setFullscreen(document.fullscreenElement !== null && document.fullscreenElement === ref.current);
    document.addEventListener("fullscreenchange", sync);
    return () => document.removeEventListener("fullscreenchange", sync);
  }, [ref]);
  const toggle = () => {
    if (document.fullscreenElement) void document.exitFullscreen();
    else void ref.current?.requestFullscreen();
  };
  return { isFullscreen, toggle };
}
