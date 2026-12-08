import { NAV_LINKS } from "@/content/links";
import shared from "@/styles/shared.module.css";
import { Brand } from "../ui/Brand";
import s from "./Navbar.module.css";

export function Navbar() {
  return (
    <header className={s.nav} id="top">
      <Brand />
      <nav className={s.links}>
        {NAV_LINKS.map(({ label, href }) => (
          <a key={href} className={s.link} href={href}>
            {label}
          </a>
        ))}
      </nav>
      <div className={s.right}>
        <a className={shared.pillLight} href="#">Download for Mac</a>
      </div>
    </header>
  );
}
