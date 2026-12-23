import { useEffect, useMemo, useState } from "react";
import { useSonner } from "sonner";
import { Toaster } from "@/components/ui/sonner";
import { keepClear, toastPlace } from "@/lib/toastPlace";

const DURATION_MS = 4000;

/** Toasts, on a part of the window where they hide no position and no submit button. */
export function DeskToaster() {
  const isShown = useSonner().toasts.length > 0;
  // dialogs are portals: direct children of the body
  const [dialogs, setDialogs] = useState(0);
  useEffect(() => {
    if (!isShown) return;
    const count = () => setDialogs(document.querySelectorAll('[data-slot="dialog-content"]').length);
    count();
    const observer = new MutationObserver(count);
    observer.observe(document.body, { childList: true });
    return () => observer.disconnect();
  }, [isShown]);
  // picked when the first toast shows; it stays put until they are all gone or a dialog opens
  const position = useMemo(() => {
    const boxes = isShown ? keepClear(document).map((el) => el.getBoundingClientRect()) : [];
    return toastPlace({ width: window.innerWidth, height: window.innerHeight }, boxes);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isShown, dialogs]);
  return <Toaster position={position} duration={DURATION_MS} offset={{ top: 56 }} />;
}
