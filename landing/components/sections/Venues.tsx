import { VENUES } from "@/content/venues";
import shared from "@/styles/shared.module.css";
import { VenueLink } from "../ui/VenueLink";
import s from "./Venues.module.css";

const CELLS = [VENUES.pacifica, VENUES.phoenix, VENUES.jupiter, VENUES.solana];

export function Venues() {
  return (
    <section className={s.venues}>
      <div className={s.text}>
        <h2 className={shared.h2}>Every venue, one ticket</h2>
        <p className={shared.sub}>
          Trade Pacifica, Phoenix and Jupiter Predict
          <br />
          from the same order ticket with ease.
        </p>
        <div className={shared.buttons} style={{ marginTop: 20 }}>
          <a className={shared.pillLight} href="#">Find out how</a>
        </div>
      </div>
      {CELLS.map((venue, i) => (
        <div key={venue.name} className={i < 2 ? `${s.cell} ${s.cellTop}` : s.cell}>
          <VenueLink venue={venue} size={30} />
        </div>
      ))}
    </section>
  );
}
