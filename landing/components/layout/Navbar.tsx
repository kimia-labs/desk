import { NAV_LINKS } from "@/content/links";
import shared from "@/styles/shared.module.css";
import { Brand } from "../ui/Brand";
import { DownloadButton } from "../ui/DownloadButton";
import s from "./Navbar.module.css";

export function Navbar() {
  return (
    <header className={s.nav} id="top">
      {/* a full reload on purpose: <Link> to the page you're on does nothing visible */}
      {/* eslint-disable-next-line @next/next/no-html-link-for-pages */}
      <a className={s.home} href="/" aria-label="Kimia Desk home">
        <Brand />
      </a>
      <nav className={s.links}>
        {NAV_LINKS.map(({ label, href }) => (
          <a key={href} className={s.link} href={href}>
            {label}
          </a>
        ))}
      </nav>
      <div className={s.right}>
        <DownloadButton className={shared.pillLight} />
      </div>
    </header>
  );
}
