import { Footer } from "@/components/layout/Footer";
import { Navbar } from "@/components/layout/Navbar";
import type { LegalBlock, LegalDoc } from "@/content/legal/types";
import { SUPPORT_EMAIL } from "@/content/links";
import shared from "@/styles/shared.module.css";
import s from "./LegalPage.module.css";

function Block({ block }: { block: LegalBlock }) {
  if (block.kind === "text") return <p>{block.text}</p>;
  if (block.kind === "subhead") return <h3 className={s.subhead}>{block.text}</h3>;
  return (
    <dl className={s.rows}>
      {block.rows.map((row) => (
        <div key={row[0]} className={s.row}>
          {row.map((cell, i) =>
            i === 0 ? (
              <dt key={i}>{cell}</dt>
            ) : (
              <dd key={i}>
                <span className={s.cellHead}>{block.head[i]}</span>
                {cell}
              </dd>
            ),
          )}
        </div>
      ))}
    </dl>
  );
}

/** Terms or privacy page: the site's nav and footer around one numbered document. */
export function LegalPage({ doc }: { doc: LegalDoc }) {
  const contactNo = String(doc.sections.length + 1).padStart(2, "0");
  return (
    <div className={shared.page}>
      <Navbar />
      <main className={shared.frame}>
        <article className={s.doc}>
          <header className={s.head}>
            <h1 className={shared.h2}>{doc.title}</h1>
            <p className={s.lede}>{doc.lede}</p>
            {doc.intro.map((p) => (
              <p key={p}>{p}</p>
            ))}
            <p className={s.meta}>Effective from {doc.updatedAt}</p>
          </header>
          <ol className={s.sections}>
            {doc.sections.map((section, i) => (
              <li key={section.id} id={section.id} className={s.section}>
                <span className={s.number}>{String(i + 1).padStart(2, "0")}</span>
                <h2 className={s.title}>{section.title}</h2>
                {section.blocks.map((block, j) => (
                  <Block key={j} block={block} />
                ))}
              </li>
            ))}
            <li id="contact" className={s.section}>
              <span className={s.number}>{contactNo}</span>
              <h2 className={s.title}>Contact</h2>
              <p>
                <a href={`mailto:${SUPPORT_EMAIL}`}>{SUPPORT_EMAIL}</a>
              </p>
            </li>
          </ol>
        </article>
      </main>
      <Footer />
    </div>
  );
}
