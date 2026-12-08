import { SolanaMark } from "../art/SolanaMark";
import s from "./Statement.module.css";

export function Statement() {
  return (
    <section className={s.statement}>
      <div className={s.text}>
        <p>
          Traders love how easy Kimia Desk makes it to put perps
          <svg className={s.inlineIcon} width="18" height="12" aria-hidden><path d="M1 11V6M5 11V2M9 11V7M13 11V4M17 11V8" stroke="#4ade80" strokeWidth="2" /></svg>, prediction
          markets
          <svg className={s.inlineIcon} width="16" height="16" aria-hidden><rect x="1.5" y="1.5" width="9" height="9" fill="none" stroke="#facc15" /><rect x="5.5" y="5.5" width="9" height="9" fill="none" stroke="#facc15" /></svg>, merged
          books
          <svg className={s.inlineIcon} width="18" height="18" aria-hidden><circle cx="9" cy="9" r="7.5" fill="none" stroke="#f87171" /><circle cx="9" cy="9" r="3" fill="#f87171" /></svg> and more on one board.
        </p>
        <p>Teams trust <span className={s.bracket}>Kimia Desk</span> to keep keys on their Mac and never send an order twice.</p>
      </div>
      <SolanaMark />
    </section>
  );
}
