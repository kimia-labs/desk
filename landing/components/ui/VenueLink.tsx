import Image from "next/image";
import type { Venue } from "@/content/venues";
import { external } from "@/lib/external";
import s from "./VenueLink.module.css";

/** Venue logo and name; links out when the venue has a site. */
export function VenueLink({ venue, size = 26 }: { venue: Venue; size?: number }) {
  const inner = (
    <>
      <Image src={venue.logo} alt="" width={size} height={size} />
      {venue.name}
    </>
  );
  return venue.url ? (
    <a className={s.venue} href={venue.url} {...external}>
      {inner}
    </a>
  ) : (
    <span className={s.venue}>{inner}</span>
  );
}
