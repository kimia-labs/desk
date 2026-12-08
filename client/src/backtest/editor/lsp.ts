import { useEffect, useState } from "react";
import { LSPClient, languageServerExtensions, type Transport } from "@codemirror/lsp-client";
import { source } from "@/data/source";

// The editor's link to jedi-language-server (Rust spawns it sandboxed; messages cross IPC as JSON
// strings). One client per window; files are `<root>/<name>.py` in the strategies folder.

/** First requests import PyneCore (slow on a cold cache): longer than the 3 s default. */
const TIMEOUT_MS = 15_000;

export type Lsp = { client: LSPClient; root: string };

/** Starts the server once for the window; null while starting or when unavailable (browser mock). */
export function useLsp(): Lsp | null {
  const [lsp, setLsp] = useState<Lsp | null>(null);
  useEffect(() => {
    let alive = true;
    let client: LSPClient | undefined;
    const handlers = new Set<(m: string) => void>();
    source.lspStart((m) => handlers.forEach((h) => h(m))).then(
      (root) => {
        if (!alive) return;
        const transport: Transport = {
          send: (m) => void source.lspSend(m).catch((e) => console.warn("lsp send failed", e)),
          subscribe: (h) => handlers.add(h),
          unsubscribe: (h) => handlers.delete(h),
        };
        client = new LSPClient({ rootUri: root, timeout: TIMEOUT_MS, sanitizeHTML, extensions: languageServerExtensions() }).connect(transport);
        setLsp({ client, root });
      },
      (e) => console.info("language server off:", e?.message ?? e),
    );
    return () => {
      alive = false;
      client?.disconnect();
    };
  }, []);
  return lsp;
}

const ALLOWED = new Set(
  "P PRE CODE SPAN DIV EM STRONG B I U S DEL UL OL LI H1 H2 H3 H4 H5 H6 BR HR BLOCKQUOTE TABLE THEAD TBODY TR TH TD".split(" "),
);

/**
 * Hover/completion docs are Markdown rendered as HTML, from docstrings anyone could write. This
 * window can call the app's commands, so nothing active gets through: allow-listed tags only (others
 * become their text), and no attributes but `class` (code highlighting).
 */
export function sanitizeHTML(html: string): string {
  const doc = new DOMParser().parseFromString(`<body>${html}</body>`, "text/html");
  const clean = (el: Element) => {
    for (const child of [...el.children]) {
      if (!ALLOWED.has(child.tagName)) {
        child.replaceWith(doc.createTextNode(child.textContent ?? ""));
        continue;
      }
      for (const { name } of [...child.attributes]) if (name !== "class") child.removeAttribute(name);
      clean(child);
    }
  };
  clean(doc.body);
  return doc.body.innerHTML;
}
