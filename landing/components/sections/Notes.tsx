import { NOTE_BANDS, NOTES } from "@/content/notes";
import shared from "@/styles/shared.module.css";
import { Bricks } from "../art/Bricks";
import { Grain } from "../art/Grain";
import s from "./Notes.module.css";

export function Notes() {
  return (
    <>
      <section className={s.head} id="notes">
        <h2 className={shared.h2}>
          Engineering for the moment
          <br />
          an order can&apos;t go wrong.
        </h2>
      </section>
      <div className={s.notes}>
        {NOTES.map(({ date, title }) => (
          <div key={title} className={s.note}>
            <div className={s.date}>{date}</div>
            <div className={s.title}>{title}</div>
          </div>
        ))}
      </div>
      <div className={s.bands}>
        {NOTE_BANDS.map(([a, b], i) => (
          <div key={a + b} className={s.band}>
            <Bricks a={a} b={b} seed={11 + i * 4} />
            <Grain id={`g-n${a.slice(1)}${b.slice(1)}`} />
          </div>
        ))}
      </div>
    </>
  );
}
