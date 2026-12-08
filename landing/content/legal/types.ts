/** A legal document as data: numbered sections of paragraphs, subheads and small tables. */
export type LegalBlock =
  | { kind: "text"; text: string }
  | { kind: "subhead"; text: string }
  /** Rendered as labelled rows, not a <table>, so it reads on a phone. */
  | { kind: "rows"; head: string[]; rows: string[][] };

export type LegalSection = {
  /** Anchor for deep links, e.g. /terms#risk. */
  id: string;
  title: string;
  blocks: LegalBlock[];
};

export type LegalDoc = {
  title: string;
  lede: string;
  updatedAt: string;
  intro: string[];
  sections: LegalSection[];
};

/** Shorthand for a section made only of paragraphs. */
export const text = (...paragraphs: string[]): LegalBlock[] => paragraphs.map((t) => ({ kind: "text", text: t }));
