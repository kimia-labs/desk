import Image from "next/image";
import { MARKETS } from "@/content/markets";
import shared from "@/styles/shared.module.css";
import { SolanaMark } from "../art/SolanaMark";
import s from "./Markets.module.css";

export function Markets() {
  return (
    <section className={s.markets}>
      <div className={s.text}>
        <h2 className={shared.h2}>Trade every market</h2>
        <p className={shared.sub}>
          Perps on every major coin, plus the top prediction events.
          <br />
          Link widgets by colour and the whole board follows.
        </p>
        <div className={shared.buttons} style={{ marginTop: 20 }}>
          <a className={shared.pillLight} href="#">See all markets</a>
        </div>
      </div>
      <div className={s.list}>
        {MARKETS.map((m) => (
          <div key={m.name}>
            {"logo" in m ? (
              <Image className={s.token} src={m.logo} alt={`${m.name} logo`} width={18} height={18} />
            ) : (
              <svg className={s.token} viewBox="0 0 24 24" aria-hidden style={{ background: m.color }}>
                <path d={m.glyph} fill="none" stroke="#fff" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
              </svg>
            )}
            <span>{m.name}</span>
            {m.tag ? <span className={s.tag}>{m.tag} ⌃</span> : <span className={s.spacer} />}
          </div>
        ))}
        <div className={s.soon}>
          <span className={s.flag} /> Coming soon…
        </div>
      </div>
      <div className={s.mark}>
        <SolanaMark width={600} />
      </div>
    </section>
  );
}
