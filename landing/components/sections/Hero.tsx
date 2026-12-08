import Image from "next/image";
import { VENUES } from "@/content/venues";
import shared from "@/styles/shared.module.css";
import { VenueLink } from "../ui/VenueLink";
import { DownloadButton } from "../ui/DownloadButton";
import s from "./Hero.module.css";

export function Hero() {
  return (
    <>
      <section className={s.hero}>
        <div className={s.text}>
          <h1 className={`${s.h1} ${shared.center}`}>
            The fastest, all-venue
            <br />
            Solana trading desk
          </h1>
          <p className={`${shared.sub} ${shared.center}`}>
            Perps and prediction markets on one board.
            <br />
            Keys encrypted on your Mac, unlocked with Touch ID.
          </p>
          <div className={shared.buttons}>
            <DownloadButton className={shared.pillLight} />
            <a className={shared.pillDark} href="#">Read the docs</a>
          </div>
        </div>
        <div className={s.console}>
          <Image
            src="/desk-app.webp"
            alt="Kimia Desk board: SOL chart with orderbook, order ticket, news feed, prediction market event card and DOM ladder"
            width={2576}
            height={1619}
            sizes="(max-width: 1320px) 80vw, 1050px"
            loading="eager"
            className={s.consoleImg}
          />
        </div>
      </section>
      <div className={s.logos} id="venues">
        {Object.values(VENUES).map((venue) => (
          <div key={venue.name}>
            <VenueLink venue={venue} />
          </div>
        ))}
      </div>
    </>
  );
}
