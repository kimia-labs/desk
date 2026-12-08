import { STORIES } from "@/content/stories";
import shared from "@/styles/shared.module.css";
import { PixelField } from "../art/PixelField";
import s from "./Stories.module.css";

export function Stories() {
  return (
    <>
      <section className={s.head}>
        <h2 className={shared.h2}>
          Meet the traders we
          <br />
          build for
        </h2>
        <div className={shared.buttons} style={{ marginTop: 22 }}>
          <a className={shared.pillLight} href="#">Discover how they trade</a>
        </div>
      </section>
      <div className={s.stories}>
        {STORIES.map((st) => (
          <div key={st.who} className={s.story} style={{ background: st.bg }}>
            <PixelField band={st.band} seed={st.stat.length * 7 + st.who.length} />
            <div className={s.storyHead}>
              <span>{st.who}</span>
              <span className={s.role}>{st.role}</span>
            </div>
            <div className={s.stat}>{st.stat}</div>
            <p className={s.quote}>{st.quote}</p>
          </div>
        ))}
      </div>
    </>
  );
}
