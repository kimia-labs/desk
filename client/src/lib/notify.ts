import { toast, type ExternalToast } from "sonner";
import { source, toErrorDto } from "@/data/source";

let hasFailed = false;

/** Toast, macOS notification and (when connected) Telegram. A broken Telegram is reported once, not per alert. */
export function notifyUser(text: string, toastOptions?: ExternalToast) {
  toast.warning(text, toastOptions);
  // async: no source yet (first moments of a launch) is a rejection too, not a crash
  (async () => source.alertSend(text))().then(
    () => (hasFailed = false),
    (e: unknown) => {
      if (!hasFailed) toast.error(`Telegram alert not sent: ${toErrorDto(e).message}`, { duration: Infinity });
      hasFailed = true;
    },
  );
}
